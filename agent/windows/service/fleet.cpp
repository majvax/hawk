#include "fleet.hpp"

#include "crypto.hpp"
#include "statement.hpp"

#include <algorithm>
#include <array>
#include <format>
#include <initializer_list>
#include <iterator>
#include <ranges>
#include <utility>
#include <vector>

namespace hawk::service {

namespace {

using Refused = Fleet::Refused;
using std::unexpected;

constexpr std::string_view kContext = "hawk-fleet-v1";
constexpr std::size_t      kCommon = 6;  // fields in every change
constexpr std::size_t      kMaxStatement = 64 * 1024;
constexpr std::int64_t     kHour = 3600;
constexpr std::int64_t     kLasts = 30 * 24 * kHour;  // how long a proposal can be agreed to
// What makes somebody a second person: giving it takes one, however few
// machines it's for.
constexpr std::array       kDecides = {"access.share", "access.people", "access.groups", "config.loosen"};

bool is_lower(char letter) {
    return letter >= 'a' && letter <= 'z';
}

bool is_digit(char letter) {
    return letter >= '0' && letter <= '9';
}

bool is_id(std::string_view text) {
    return !text.empty() && text.size() <= 64 && std::ranges::all_of(text, [](char letter) {
        return is_lower(letter) || is_digit(letter) || (letter >= 'A' && letter <= 'Z') || letter == '-' || letter == '_';
    });
}

// For people to read: a name or an address.
bool is_text(std::string_view text) {
    return !text.empty() && text.size() <= 200 && std::ranges::none_of(text, [](char letter) {
        const auto byte = static_cast<unsigned char>(letter);
        return byte < 0x20 || byte == 0x7f;
    });
}

bool is_word(std::string_view text) {
    return !text.empty() && std::ranges::all_of(text, [](char letter) { return is_lower(letter) || letter == '-'; });
}

bool is_permission(std::string_view text) {
    if (text.size() > 300) {
        return false;
    }
    const auto at = text.find('@');
    if (at != std::string_view::npos) {
        const auto account = text.substr(at + 1);
        const auto colon = account.find(':');
        if (!is_word(account.substr(0, colon)) ||
            (colon != std::string_view::npos && !is_text(account.substr(colon + 1)))) {
            return false;
        }
    }
    const auto name = text.substr(0, at);
    return name == "*" || std::ranges::all_of(std::views::split(name, '.'), [](auto word) {
        return is_word(std::string_view(word.begin(), word.end()));
    }) && !name.empty();
}

bool is_place(std::string_view text) {
    return (text.starts_with("fleet:") && is_id(text.substr(6))) ||
           (text.starts_with("machine:") && is_id(text.substr(8)));
}

// Written the one way there is.
std::optional<std::int64_t> whole(std::string_view text) {
    const bool plain = !text.empty() && text.size() <= 15 && std::ranges::all_of(text, is_digit) &&
                       (text == "0" || text.front() != '0');
    return plain ? parse_int(text) : std::nullopt;
}

// Only as it would be written here: two ways to write a key would be two
// people.
std::optional<crypto::Bytes> public_key(std::string_view text) {
    auto key = crypto::base64_decode(text);
    if (!key.has_value() || !crypto::is_public_key(*key) || crypto::base64_encode(*key) != text) {
        return std::nullopt;
    }
    return key;
}

std::optional<std::set<std::string, std::less<>>> list(std::string_view text, bool (*good)(std::string_view)) {
    std::set<std::string, std::less<>> items;
    while (!text.empty()) {
        const auto comma = text.find(',');
        const auto item = text.substr(0, comma);
        if (!good(item) || comma == text.size() - 1) {
            return std::nullopt;
        }
        items.emplace(item);
        text.remove_prefix(comma == std::string_view::npos ? text.size() : comma + 1);
    }
    return items;
}

std::string at_fleet(std::string_view id) {
    return std::format("fleet:{}", id);
}

std::string at_machine(std::string_view id) {
    return std::format("machine:{}", id);
}

// Of a table in a machine's config, or a setting in it.
bool is_name(std::string_view text) {
    return !text.empty() && std::ranges::all_of(text, [](char letter) { return is_lower(letter) || letter == '_'; });
}

// Those said to let people do more, that `before` didn't say.
FleetSettings looser_than(FleetSettings settings, const FleetSettings& before) {
    std::erase_if(settings, [&](const auto& entry) {
        const auto old = before.find(entry.first);
        return !entry.second.looser || (old != before.end() && old->second == entry.second);
    });
    return settings;
}

// Whether they may let people do more than `before` did: something says so, or
// something that didn't is gone, and may have held them back.
bool loosens(const FleetSettings& settings, const FleetSettings& before) {
    return !looser_than(settings, before).empty() || std::ranges::any_of(before, [&](const auto& entry) {
        return !entry.second.looser && !settings.contains(entry.first);
    });
}

// Whether `any` is this account too.
bool is_any(std::string_view account) {
    return account == "user" || account == "password" || account.starts_with("account:");
}

// The widest permission that's in both.
std::optional<std::string> in_both(std::string_view one, std::string_view two) {
    const auto parts = [](std::string_view permission) {
        const auto at = permission.find('@');
        return std::pair(permission.substr(0, at), at == std::string_view::npos
                                                       ? std::nullopt
                                                       : std::optional(permission.substr(at + 1)));
    };
    const auto [first, as_first] = parts(one);
    const auto [second, as_second] = parts(two);
    if ((first != second && first != "*" && second != "*") || as_first.has_value() != as_second.has_value()) {
        return std::nullopt;
    }
    const auto name = first == "*" ? second : first;
    if (!as_first.has_value()) {
        return std::string(name);
    }
    if (*as_first == *as_second || (*as_first == "any" && is_any(*as_second))) {
        return std::format("{}@{}", name, *as_second);
    }
    return *as_second == "any" && is_any(*as_first) ? std::optional(std::format("{}@{}", name, *as_first))
                                                    : std::nullopt;
}

bool keeps_out(const Fleet::Own& own, std::string_view group) {
    return own.has_value() && !own->contains(group);
}

bool lasts_as_long_as(const Fleet::Member& one, const Fleet::Member& other) {
    return (!one.from.has_value() || (other.from.has_value() && *one.from <= *other.from)) &&
           (!one.until.has_value() || (other.until.has_value() && *one.until >= *other.until));
}

// What a change makes different, and for a proposal also what else it was made
// for: being put in a group is about what the group is, too.
std::vector<std::string> subjects(std::string_view kind, const auto& get) {
    if (kind == "settings") {
        return {std::format("settings {}", get("id"))};
    }
    if (kind == "own") {
        return {std::format("own {}", get("place"))};
    }
    if (kind == "move-machine" || kind == "remove-machine") {
        return {std::format("machine {}", get("id"))};
    }
    if (kind == "group" || kind == "remove-group" || kind == "share") {
        return {std::format("group {}", get("id"))};
    }
    if (kind == "put" || kind == "take") {
        return {std::format("member {} {}", get("group"), get("person")), std::format("group {}", get("group"))};
    }
    if (kind == "offer" || kind == "end-offer" || kind == "take-over") {
        return {"owner"};
    }
    return kind == "second-person" ? std::vector{std::string(kind)} : std::vector<std::string>{};
}

}  // namespace

std::string to_string(const FleetSettings& settings) {
    std::string text;
    for (const auto& [key, setting] : settings) {
        text += std::format("{}{}{}={}", text.empty() ? "" : ",", setting.looser ? "+" : "", key, setting.value);
    }
    return text;
}

std::optional<FleetSettings> parse_fleet_settings(std::string_view text) {
    FleetSettings all;
    while (!text.empty()) {
        const auto comma = text.find(',');
        auto       item = text.substr(0, comma);
        const bool looser = item.starts_with('+');
        item.remove_prefix(looser ? 1 : 0);
        const auto equals = item.find('=');
        const auto key = item.substr(0, equals);
        const auto dot = key.find('.');
        if (comma == text.size() - 1 || equals == std::string_view::npos || dot == std::string_view::npos ||
            !is_name(key.substr(0, dot)) || !is_name(key.substr(dot + 1))) {
            return std::nullopt;
        }
        const auto value = item.substr(equals + 1);
        const bool good = !value.empty() && value.size() <= 40 && std::ranges::all_of(value, [](char letter) {
            return is_lower(letter) || is_digit(letter) || letter == '-';
        });
        // Twice would be two answers.
        if (!good || !all.emplace(key, FleetSetting{.value = std::string(value), .looser = looser}).second) {
            return std::nullopt;
        }
        text.remove_prefix(comma == std::string_view::npos ? text.size() : comma + 1);
    }
    return all;
}

// One whose author did sign it. Whether they may is another matter.
struct FleetChange {
    Fields       fields;
    std::string  hash;
    std::int64_t number = 0;
    std::int64_t time = 0;
    std::size_t  common = kCommon;

    // A proposed one, as if `by` made it.
    [[nodiscard]] static FleetChange of(const Fleet::Proposal& proposal, const std::string& by, std::int64_t time,
                                        std::int64_t number) {
        Fields fields(proposal.fields.begin(), proposal.fields.end());
        fields.insert_or_assign("by", by);
        fields.insert_or_assign("change", proposal.kind);
        return FleetChange{.fields = std::move(fields), .hash = {}, .number = number, .time = time, .common = 2};
    }

    [[nodiscard]] static std::expected<FleetChange, Refused> read(const SignedStatement& signed_change) {
        const std::string_view text = signed_change.statement;
        if (text.size() > kMaxStatement) {
            return unexpected(Refused::malformed);
        }
        auto fields = parse_statement(text, kContext);
        if (!fields.has_value() || !std::ranges::all_of(std::array{"fleet", "number", "previous", "by", "time", "change"},
                                                        [&](const char* name) { return fields->contains(name); })) {
            return unexpected(Refused::malformed);
        }
        const auto number = whole(field(*fields, "number"));
        const auto time = whole(field(*fields, "time"));
        const auto key = public_key(field(*fields, "by"));
        if (!number.has_value() || !time.has_value() || !key.has_value() || !is_id(field(*fields, "fleet"))) {
            return unexpected(Refused::malformed);
        }
        if (!verify(*key, signed_change)) {
            return unexpected(Refused::signature);
        }
        return FleetChange{.fields = std::move(*fields),
                           .hash = crypto::base64_encode(crypto::sha256(crypto::as_bytes(text))),
                           .number = *number,
                           .time = *time};
    }

    [[nodiscard]] std::string get(std::string_view name) const {
        return std::string(field(fields, name));
    }

    // Something more may matter, to a newer Hawk.
    [[nodiscard]] bool has_only(std::initializer_list<const char*> names) const {
        return fields.size() == common + names.size() &&
               std::ranges::all_of(names, [&](const char* name) { return fields.contains(name); });
    }

    [[nodiscard]] bool ids(std::initializer_list<const char*> names) const {
        return std::ranges::all_of(names, [&](const char* name) { return is_id(field(fields, name)); });
    }

    [[nodiscard]] bool text(std::string_view name) const {
        return is_text(field(fields, name));
    }

    [[nodiscard]] bool key(std::string_view name) const {
        return public_key(field(fields, name)).has_value();
    }

    // The number of the proposal it's about.
    [[nodiscard]] std::optional<std::int64_t> proposal() const {
        return has_only({"proposal"}) ? whole(get("proposal")) : std::nullopt;
    }

    [[nodiscard]] std::optional<Permissions> permissions() const {
        return list(field(fields, "permissions"), is_permission).transform([](auto&& all) {
            return Permissions(std::move(all));
        });
    }

    [[nodiscard]] std::optional<Fleet::Member> member() const {
        Fleet::Member member{.address = get("address"), .from = whole(get("from")), .until = whole(get("until"))};
        const bool    good = text("address") && (member.from.has_value() || get("from") == "-") &&
                          (member.until.has_value() || get("until") == "-");
        return good ? std::optional(std::move(member)) : std::nullopt;
    }
};

// --- Permissions --------------------------------------------------------------

Permissions Permissions::everything() {
    // `*@*` can't be given: accounts of kinds to come are in it.
    return Permissions({"*", "*@*"});
}

bool Permissions::has(std::string_view permission) const {
    const auto at = permission.find('@');
    if (at == std::string_view::npos) {
        return all_.contains(permission) || all_.contains("*");
    }
    if (all_.contains("*@*")) {
        return true;
    }
    const auto account = permission.substr(at + 1);
    const bool any = is_any(account);
    return std::ranges::any_of(std::array{permission.substr(0, at), std::string_view("*")}, [&](std::string_view name) {
        return all_.contains(std::format("{}@{}", name, account)) || (any && all_.contains(std::format("{}@any", name)));
    });
}

bool Permissions::includes(const Permissions& other) const {
    return std::ranges::all_of(other.all_, [&](const std::string& permission) { return has(permission); });
}

bool Permissions::has_as_any(std::string_view name) const {
    return std::ranges::any_of(all_, [&](std::string_view permission) {
        const auto at = permission.find('@');
        return at != std::string_view::npos && (permission.substr(0, at) == name || permission.substr(0, at) == "*");
    });
}

void Permissions::add(const Permissions& other) {
    all_.insert(other.all_.begin(), other.all_.end());
}

Permissions Permissions::both(const Permissions& other) const {
    // The owner's are all there are.
    if (*this == everything()) {
        return other;
    }
    if (other == everything()) {
        return *this;
    }
    std::set<std::string, std::less<>> both;
    for (const auto& one : all_) {
        for (const auto& two : other.all_) {
            if (auto shared = in_both(one, two); shared.has_value()) {
                both.insert(std::move(*shared));
            }
        }
    }
    return Permissions(std::move(both));
}

Permissions Permissions::beyond(const Permissions& other) const {
    auto left = all_;
    std::erase_if(left, [&](const std::string& permission) { return other.has(permission); });
    return Permissions(std::move(left));
}

std::set<std::string> Permissions::accounts() const {
    constexpr std::string_view kNamed = "@account:";
    std::set<std::string>      names;
    for (const auto& permission : all_) {
        if (const auto at = permission.find(kNamed); at != std::string::npos) {
            names.insert(permission.substr(at + kNamed.size()));
        }
    }
    return names;
}

std::string Permissions::to_string() const {
    std::string text;
    for (const auto& permission : all_) {
        text += (text.empty() ? "" : ",") + permission;
    }
    return text;
}

// --- The list -----------------------------------------------------------------

std::expected<Fleet, Refused> Fleet::start(const SignedStatement& first) {
    const auto change = FleetChange::read(first);
    if (!change.has_value()) {
        return unexpected(change.error());
    }
    if (change->number != 1 || change->get("previous") != "-") {
        return unexpected(Refused::order);
    }
    if (change->get("change") != "create") {
        return unexpected(Refused::unfit);
    }
    if (!change->has_only({"name", "address"}) || !change->text("name") || !change->text("address")) {
        return unexpected(Refused::malformed);
    }
    Fleet fleet;
    fleet.id = change->get("fleet");
    fleet.owner = change->get("by");
    fleet.owner_address = change->get("address");
    fleet.number = 1;
    fleet.head = change->hash;
    fleet.time = change->time;
    fleet.fleets.emplace(fleet.id, Inner{.name = change->get("name"), .parent = std::nullopt});
    return fleet;
}

Fleet::Taken Fleet::add(const SignedStatement& signed_change) {
    const auto change = FleetChange::read(signed_change);
    if (!change.has_value()) {
        return unexpected(change.error());
    }
    if (change->get("fleet") != id || change->number != number + 1 || change->get("previous") != head ||
        change->time < time) {
        return unexpected(Refused::order);
    }
    const auto kind = change->get("change");
    const auto taken = kind == "propose" ? propose(*change)
                       : kind == "agree" ? agree(*change)
                       : kind == "drop"  ? drop(*change)
                                         : apply(*change, false);
    if (!taken.has_value()) {
        return taken;
    }
    number = change->number;
    head = change->hash;
    time = change->time;
    return {};
}

Permissions Fleet::permissions(std::string_view person, std::string_view place, std::int64_t when) const {
    return held(person, place, when, when);
}

// Those they have at `when`, and keep until `until` at least.
Permissions Fleet::held(std::string_view person, std::string_view place, std::int64_t when,
                        std::optional<std::int64_t> until) const {
    if (person == owner) {
        return Permissions::everything();
    }
    Permissions held;
    for (const auto* entry : holding(person, place, when, until)) {
        held.add(entry->second.permissions);
    }
    return held;
}

std::vector<const std::pair<const std::string, Fleet::Group>*> Fleet::through(std::string_view person,
                                                                              std::string_view place,
                                                                              std::int64_t     when) const {
    return holding(person, place, when, when);
}

std::vector<const std::pair<const std::string, Fleet::Group>*> Fleet::holding(std::string_view person,
                                                                              std::string_view place, std::int64_t when,
                                                                              std::optional<std::int64_t> until) const {
    std::vector<const std::pair<const std::string, Group>*> found;
    for (const auto& entry : groups) {
        const auto& group = entry.second;
        const auto  member = group.people.find(person);
        if (member == group.people.end()) {
            continue;
        }
        const auto& [address, from, end] = member->second;
        const bool lasts = !end.has_value() || (when < *end && until.has_value() && *until <= *end);
        if (lasts && (!from.has_value() || *from <= when) && reaches(entry.first, group.covers, place)) {
            found.push_back(&entry);
        }
    }
    return found;
}

// Whether a group that covers this gets there.
bool Fleet::reaches(std::string_view group, const Places& covers, std::string_view place) const {
    std::optional<std::string> inside;
    if (place.starts_with("machine:")) {
        const auto machine = machines.find(place.substr(8));
        if (machine == machines.end()) {
            return false;
        }
        if (covers.contains(place)) {
            return true;
        }
        if (keeps_out(machine->second.own, group)) {
            return false;
        }
        inside = machine->second.fleet;
    } else if (place.starts_with("fleet:")) {
        inside = place.substr(6);
    }
    while (inside.has_value()) {
        const auto fleet = fleets.find(*inside);
        if (fleet == fleets.end()) {
            return false;
        }
        if (covers.contains(at_fleet(*inside))) {
            return true;
        }
        if (keeps_out(fleet->second.own, group)) {
            return false;
        }
        inside = fleet->second.parent;
    }
    return false;
}

// Where a group that covers this gives something that doesn't come from above:
// what it covers, and what lets it in though it has only permissions of its
// own. Whoever changes it needs a say in each: else those who are kept out
// would let themselves into it.
Fleet::Places Fleet::felt(std::string_view group, const Places& covers) const {
    Places     felt = covers;
    const auto look = [&](const Own& own, std::string place) {
        if (own.has_value() && own->contains(group) && reaches(group, covers, place)) {
            felt.insert(std::move(place));
        }
    };
    for (const auto& [inner, fleet] : fleets) {
        look(fleet.own, at_fleet(inner));
    }
    for (const auto& [machine, listed] : machines) {
        look(listed.own, at_machine(machine));
    }
    return felt;
}

std::optional<std::pair<Fleet::Own, std::string>> Fleet::own(std::string_view place) const {
    if (place.starts_with("machine:")) {
        const auto machine = machines.find(place.substr(8));
        return machine == machines.end() ? std::nullopt
                                         : std::optional(std::pair(machine->second.own, machine->second.fleet));
    }
    const auto fleet = fleets.find(place.substr(6));
    return fleet == fleets.end() || !fleet->second.parent.has_value()
               ? std::nullopt
               : std::optional(std::pair(fleet->second.own, *fleet->second.parent));
}

std::vector<const std::pair<const std::string, Fleet::Inner>*> Fleet::upwards(std::string_view fleet) const {
    std::vector<const std::pair<const std::string, Inner>*> all;
    for (auto found = fleets.find(fleet); found != fleets.end();) {
        all.push_back(&*found);
        const auto& parent = found->second.parent;
        found = parent.has_value() ? fleets.find(*parent) : fleets.end();
    }
    return all;
}

FleetSettings Fleet::settings(std::string_view fleet) const {
    FleetSettings all;
    for (const auto* entry : upwards(fleet)) {
        all.insert(entry->second.settings.begin(), entry->second.settings.end());
    }
    return all;
}

FleetSettings Fleet::settings_of(std::string_view machine) const {
    const auto listed = machines.find(machine);
    return listed == machines.end() ? FleetSettings{} : settings(listed->second.fleet);
}

Fleet Fleet::about(std::string_view machine) const {
    Fleet about;
    about.id = id;
    about.owner = owner;
    about.owner_address = owner_address;
    about.number = number;
    about.head = head;
    about.time = time;
    if (const auto listed = machines.find(machine); listed != machines.end()) {
        about.machines.insert(*listed);
        for (const auto* above : upwards(listed->second.fleet)) {
            about.fleets.insert(*above);
        }
    }
    std::ranges::copy_if(groups, std::inserter(about.groups, about.groups.end()),
                         [&, place = at_machine(machine)](const auto& entry) {
                             return reaches(entry.first, entry.second.covers, place);
                         });
    return about;
}

Fleet::Gains Fleet::gains(const Fleet& before, std::string_view machine) const {
    const auto place = at_machine(machine);
    Gains      gains;
    // A new owner has everything at once, and the one before had it all.
    if (owner != before.owner) {
        gains.people.emplace(owner_address, Permissions::everything().beyond(before.held(owner, place, time, std::nullopt)));
    }
    for (const auto& [group_id, group] : groups) {
        if (!reaches(group_id, group.covers, place)) {
            continue;
        }
        for (const auto& [person, member] : group.people) {
            if (person == owner || person == before.owner) {
                continue;
            }
            Permissions had;
            for (const auto& [old_id, old] : before.groups) {
                // Another visit is one more.
                const bool same = !old.once.has_value() || (old_id == group_id && old.once == group.once);
                const auto then = old.people.find(person);
                if (same && then != old.people.end() && lasts_as_long_as(then->second, member) &&
                    before.reaches(old_id, old.covers, place)) {
                    had.add(old.permissions);
                }
            }
            if (const auto fresh = group.permissions.beyond(had); !fresh.empty()) {
                gains.people[member.address].add(fresh);
            }
        }
    }
    gains.settings = looser_than(settings_of(machine), before.settings_of(machine));
    return gains;
}

std::optional<std::string> Fleet::address(std::string_view person) const {
    if (person == owner) {
        return owner_address;
    }
    for (const auto& entry : groups) {
        const auto& group = entry.second;
        if (const auto member = group.people.find(person); member != group.people.end()) {
            return member->second.address;
        }
    }
    return std::nullopt;
}

bool Fleet::exists(std::string_view place) const {
    return place.starts_with("machine:") ? machines.contains(place.substr(8)) : fleets.contains(place.substr(6));
}

const Fleet::Key* Fleet::working_key(std::string_view key, std::int64_t when) const {
    const auto found = std::ranges::find_if(keys | std::views::values, [&](const Key& one) { return one.key == key; });
    if (found.base() == keys.end()) {
        return nullptr;
    }
    const Key& one = *found;
    const bool works = when < one.until && one.used < one.machines &&
                       permissions(one.by, at_fleet(one.into), when).has("machines.add");
    return works ? &one : nullptr;
}

std::string Fleet::next(std::string_view by, std::int64_t now, std::string_view kind,
                        std::initializer_list<std::pair<std::string_view, std::string_view>> with) const {
    auto text = std::format("{}\nfleet={}\nnumber={}\nprevious={}\nby={}\ntime={}\nchange={}", kContext, id, number + 1,
                            head, by, std::max(now, time), kind);
    for (const auto& [name, value] : with) {
        text += std::format("\n{}={}", name, value);
    }
    return text;
}

bool Fleet::may(const FleetChange& change, std::string_view permission, std::string_view place) const {
    return permissions(change.get("by"), place, change.time).has(permission);
}

// Whoever gives access, or takes it, has all that it is, everywhere it
// reaches. Given, it doesn't outlast theirs.
bool Fleet::may_give(const FleetChange& change, std::string_view permission, std::string_view id,
                     std::initializer_list<const Group*> given, std::optional<std::int64_t> until) const {
    for (const auto* group : given) {
        for (const auto& place : group != nullptr ? felt(id, group->covers) : Places{}) {
            const auto has = held(change.get("by"), place, change.time, until);
            if (!has.has(permission) || !std::ranges::all_of(given, [&](const Group* other) {
                    return other == nullptr || has.includes(other->permissions);
                })) {
                return false;
            }
        }
    }
    return true;
}

// Before it's gone: groups let go of it, and end if that was all they had.
void Fleet::forget(const std::string& place) {
    std::vector<std::string> ended;
    for (auto& [group, given] : groups) {
        if (given.covers.erase(place) > 0 && given.covers.empty()) {
            ended.push_back(group);
        }
    }
    std::ranges::for_each(ended, [&](const auto& group) { end(group); });
}

// Nowhere lets it in any more either: another by that id isn't it.
void Fleet::end(const std::string& group) {
    groups.erase(group);
    const auto let_go = [&](Own& own) {
        if (own.has_value()) {
            own->erase(group);
        }
    };
    for (auto& inner : fleets | std::views::values) {
        let_go(inner.own);
    }
    for (auto& machine : machines | std::views::values) {
        let_go(machine.own);
    }
}

// They're in no group any more, and what was shared with them is over.
void Fleet::leave(const std::string& person) {
    std::vector<std::string> shares;
    for (auto& [share, group] : groups) {
        if (group.people.erase(person) > 0 && !group.name.has_value()) {
            shares.push_back(share);
        }
    }
    std::ranges::for_each(shares, [&](const auto& share) { end(share); });
}

// Whether giving these permissions there takes a second person, counting only
// machines that `known` doesn't reach, or that it didn't `before`.
bool Fleet::is_large(const Permissions& given, std::string_view group, const Places& covers, const Places* known,
                     const Fleet* before) const {
    if (!second.has_value()) {
        return false;
    }
    if (std::ranges::any_of(kDecides, [&](const char* one) { return given.has(one); })) {
        return true;
    }
    const auto count = std::ranges::count_if(machines | std::views::keys, [&](const std::string& machine) {
        const auto place = at_machine(machine);
        return reaches(group, covers, place) && (known == nullptr || !reaches(group, *known, place)) &&
               (before == nullptr || !before->reaches(group, covers, place));
    });
    return count >= second->machines;
}

// The same for a group that was `before`, for those in it.
bool Fleet::grows(std::string_view group, const Group& before, const Group& after) const {
    const auto more = after.permissions.beyond(before.permissions);
    const bool farther =
        std::ranges::any_of(after.covers, [&](const auto& place) { return !reaches(group, before.covers, place); });
    if (before.people.empty() || (more.empty() && !farther)) {
        return false;
    }
    return is_large(farther ? after.permissions : more, group, after.covers, more.empty() ? &before.covers : nullptr);
}

// Keeps a change that somebody else has to agree to. It's one that its author
// could make if it didn't take that.
Fleet::Taken Fleet::propose(const FleetChange& change) {
    Proposal proposal{.by = change.get("by"), .time = change.time, .kind = change.get("what"), .fields = {}};
    for (const auto& [name, value] : change.fields) {
        constexpr std::array kOthers = {"fleet", "number", "previous", "by", "time", "change", "what"};
        if (std::ranges::find(kOthers, std::string_view(name)) == kOthers.end()) {
            proposal.fields.emplace(name, value);
        }
    }
    const auto taken = Fleet(*this).apply(FleetChange::of(proposal, proposal.by, change.time, change.number), false);
    if (taken.has_value()) {
        return unexpected(Refused::unfit);
    }
    if (taken.error() != Refused::second_person) {
        return taken;
    }
    proposals.emplace(change.number, std::move(proposal));
    return {};
}

// Makes a proposed change, which both could have made by themselves.
Fleet::Taken Fleet::agree(const FleetChange& change) {
    const auto wanted = change.proposal();
    if (!wanted.has_value()) {
        return unexpected(Refused::malformed);
    }
    const auto found = proposals.find(*wanted);
    if (found == proposals.end() || change.time >= found->second.time + kLasts) {
        return unexpected(Refused::unfit);
    }
    const auto proposal = found->second;
    const auto by = change.get("by");
    // The owner may agree to their own, after a wait.
    const bool alone = by == owner && second.has_value() && change.time >= proposal.time + (second->hours * kHour);
    if (by == proposal.by && !alone) {
        return unexpected(Refused::not_allowed);
    }
    if (const auto taken = Fleet(*this).apply(FleetChange::of(proposal, by, change.time, change.number), true);
        !taken.has_value()) {
        return taken;
    }
    if (const auto taken = apply(FleetChange::of(proposal, proposal.by, change.time, change.number), true);
        !taken.has_value()) {
        return taken;
    }
    proposals.erase(*wanted);
    return {};
}

Fleet::Taken Fleet::drop(const FleetChange& change) {
    const auto wanted = change.proposal();
    if (!wanted.has_value()) {
        return unexpected(Refused::malformed);
    }
    const auto found = proposals.find(*wanted);
    if (found == proposals.end()) {
        return unexpected(Refused::unfit);
    }
    // Whoever could make it has a say in it.
    const auto by = change.get("by");
    if (by != found->second.by && by != owner &&
        !Fleet(*this).apply(FleetChange::of(found->second, by, change.time, change.number), true).has_value()) {
        return unexpected(Refused::not_allowed);
    }
    proposals.erase(found);
    return {};
}

Fleet::Taken Fleet::apply(const FleetChange& change, bool agreed) {
    if (const auto taken = make(change, agreed); !taken.has_value()) {
        return taken;
    }
    // A proposal about what is different now isn't what its author meant.
    const auto changed = subjects(change.get("change"), [&](const char* name) { return change.get(name); });
    std::erase_if(proposals, [&](const auto& entry) {
        const auto& proposal = entry.second;
        const auto  about = subjects(proposal.kind, [&](const char* name) {
            const auto value = proposal.fields.find(name);
            return value == proposal.fields.end() ? std::string() : value->second;
        });
        return !changed.empty() && std::ranges::find(about, changed.front()) != about.end();
    });
    return {};
}

// `agreed` when a second person did; otherwise a change that takes one is
// refused, if nothing else is wrong with it.
Fleet::Taken Fleet::make(const FleetChange& change, bool agreed) {
    constexpr auto malformed = unexpected(Refused::malformed);
    constexpr auto unfit = unexpected(Refused::unfit);
    constexpr auto not_allowed = unexpected(Refused::not_allowed);
    constexpr auto second_person = unexpected(Refused::second_person);
    const bool     asks = second.has_value() && !agreed;
    const auto     kind = change.get("change");
    const auto     by_id = [&](const char* name) { return groups.find(change.get(name)); };

    if (kind == "add-fleet") {
        if (!change.has_only({"id", "name", "parent"}) || !change.ids({"id", "parent"}) || !change.text("name")) {
            return malformed;
        }
        const auto inner = change.get("id");
        const auto parent = change.get("parent");
        if (fleets.contains(inner) || !fleets.contains(parent)) {
            return unfit;
        }
        if (!may(change, "fleets.create", at_fleet(parent))) {
            return not_allowed;
        }
        fleets.emplace(inner, Inner{.name = change.get("name"), .parent = parent});
        return {};
    }
    if (kind == "rename-fleet") {
        if (!change.has_only({"id", "name"}) || !change.ids({"id"}) || !change.text("name")) {
            return malformed;
        }
        const auto fleet = fleets.find(change.get("id"));
        if (fleet == fleets.end()) {
            return unfit;
        }
        if (!may(change, "fleets.create", at_fleet(fleet->second.parent.value_or(fleet->first)))) {
            return not_allowed;
        }
        fleet->second.name = change.get("name");
        return {};
    }
    if (kind == "remove-fleet") {
        if (!change.has_only({"id"}) || !change.ids({"id"})) {
            return malformed;
        }
        const auto inner = change.get("id");
        const bool used =
            std::ranges::any_of(fleets | std::views::values, [&](const Inner& fleet) { return fleet.parent == inner; }) ||
            std::ranges::any_of(machines | std::views::values, [&](const Machine& machine) { return machine.fleet == inner; });
        if (inner == id || used || !fleets.contains(inner)) {
            return unfit;
        }
        if (!may(change, "fleets.remove", at_fleet(inner))) {
            return not_allowed;
        }
        forget(at_fleet(inner));
        std::erase_if(keys, [&](const auto& entry) { return entry.second.into == inner; });
        fleets.erase(inner);
        return {};
    }
    if (kind == "settings") {
        auto settings = parse_fleet_settings(field(change.fields, "settings"));
        if (!change.has_only({"id", "settings"}) || !change.ids({"id"}) || !settings.has_value()) {
            return malformed;
        }
        const auto fleet = fleets.find(change.get("id"));
        if (fleet == fleets.end()) {
            return unfit;
        }
        const auto place = at_fleet(fleet->first);
        const bool looser = loosens(*settings, fleet->second.settings);
        if (!may(change, "config.change", place) || (looser && !may(change, "config.loosen", place))) {
            return not_allowed;
        }
        if (looser && asks) {
            return second_person;
        }
        fleet->second.settings = std::move(*settings);
        return {};
    }
    if (kind == "own") {
        const auto place = change.get("place");
        const auto on = change.get("on");
        auto       kept = list(field(change.fields, "kept"), is_id);
        if (!change.has_only({"place", "on", "kept"}) || !is_place(place) || !kept.has_value() ||
            !(on == "1" || (on == "0" && kept->empty()))) {
            return malformed;
        }
        const Own  now = on == "1" ? Own(std::move(*kept)) : std::nullopt;
        const auto then = own(place);
        if (!then.has_value() || then->first == now ||
            (now.has_value() && !std::ranges::all_of(*now, [&](const std::string& group) {
                 const auto found = groups.find(group);
                 return found != groups.end() && found->second.name.has_value();
             }))) {
            return unfit;
        }
        const auto& above = then->second;
        if (!may(change, "access.own", at_fleet(above))) {
            return not_allowed;
        }
        auto after = *this;
        if (place.starts_with("machine:")) {
            after.machines.find(place.substr(8))->second.own = now;
        } else {
            after.fleets.find(place.substr(6))->second.own = now;
        }
        // Whoever keeps a group out, or lets it in, could do so where it comes
        // from: a site can't keep out those over it.
        bool large = false;
        for (const auto& [group, given] : groups) {
            const bool in = after.reaches(group, given.covers, place);
            if (in == reaches(group, given.covers, place)) {
                continue;
            }
            const auto until = in ? std::nullopt : std::optional(change.time);
            for (const auto* from : upwards(above)) {
                if (!given.covers.contains(at_fleet(from->first))) {
                    continue;
                }
                const auto has = held(change.get("by"), at_fleet(from->first), change.time, until);
                if (!has.has("access.own") || !has.includes(given.permissions)) {
                    return not_allowed;
                }
            }
            large = large || (in && !given.people.empty() &&
                              after.is_large(given.permissions, group, given.covers, nullptr, this));
        }
        if (large && asks) {
            return second_person;
        }
        fleets = std::move(after.fleets);
        machines = std::move(after.machines);
        return {};
    }
    if (kind == "add-machine") {
        if (!change.has_only({"id", "key", "into"}) || !change.ids({"id", "into"}) || !change.key("key")) {
            return malformed;
        }
        const auto into = change.get("into");
        if (machines.contains(change.get("id")) || !fleets.contains(into)) {
            return unfit;
        }
        if (!may(change, "machines.add", at_fleet(into))) {
            const auto* with = working_key(change.get("by"), change.time);
            if (with == nullptr || with->into != into) {
                return not_allowed;
            }
            for (auto& key : keys | std::views::values) {
                key.used += key.key == with->key ? 1 : 0;
            }
        }
        machines.emplace(change.get("id"), Machine{.key = change.get("key"), .fleet = into});
        return {};
    }
    if (kind == "add-key") {
        const auto many = whole(change.get("machines"));
        const auto until = whole(change.get("until"));
        if (!change.has_only({"id", "name", "key", "into", "machines", "until"}) || !change.ids({"id", "into"}) ||
            !change.text("name") || !change.key("key") || many.value_or(0) == 0 || !until.has_value()) {
            return malformed;
        }
        const auto key = change.get("key");
        const auto into = change.get("into");
        if (*until <= change.time || !fleets.contains(into) || keys.contains(change.get("id")) ||
            std::ranges::any_of(keys | std::views::values, [&](const Key& other) { return other.key == key; })) {
            return unfit;
        }
        if (!may(change, "machines.add", at_fleet(into))) {
            return not_allowed;
        }
        keys.emplace(change.get("id"), Key{.name = change.get("name"),
                                           .key = key,
                                           .into = into,
                                           .by = change.get("by"),
                                           .machines = *many,
                                           .until = *until});
        return {};
    }
    if (kind == "remove-key") {
        if (!change.has_only({"id"}) || !change.ids({"id"})) {
            return malformed;
        }
        const auto key = keys.find(change.get("id"));
        if (key == keys.end()) {
            return unfit;
        }
        if (!may(change, "machines.add", at_fleet(key->second.into))) {
            return not_allowed;
        }
        keys.erase(key);
        return {};
    }
    if (kind == "move-machine") {
        if (!change.has_only({"id", "into"}) || !change.ids({"id", "into"})) {
            return malformed;
        }
        const auto machine = machines.find(change.get("id"));
        const auto into = change.get("into");
        if (machine == machines.end() || machine->second.fleet == into || !fleets.contains(into)) {
            return unfit;
        }
        const auto here = at_machine(machine->first);
        const auto there = at_fleet(into);
        // Those it's new to get no more from this than whoever moves it has
        // there.
        const auto has = permissions(change.get("by"), there, change.time);
        if (!may(change, "machines.move", here) || !has.has("machines.move") ||
            !std::ranges::all_of(groups, [&](const auto& entry) {
                const auto& [group, given] = entry;
                const bool is_new = !keeps_out(machine->second.own, group) && reaches(group, given.covers, there) &&
                                    !reaches(group, given.covers, here);
                return !is_new || has.includes(given.permissions);
            })) {
            return not_allowed;
        }
        if (loosens(settings(into), settings(machine->second.fleet))) {
            if (!may(change, "config.loosen", here)) {
                return not_allowed;
            }
            if (asks) {
                return second_person;
            }
        }
        machine->second.fleet = into;
        return {};
    }
    if (kind == "remove-machine") {
        if (!change.has_only({"id"}) || !change.ids({"id"})) {
            return malformed;
        }
        const auto machine = change.get("id");
        if (!machines.contains(machine)) {
            return unfit;
        }
        if (!may(change, "machines.remove", at_machine(machine))) {
            return not_allowed;
        }
        forget(at_machine(machine));
        machines.erase(machine);
        return {};
    }
    if (kind == "group") {
        auto permissions = change.permissions();
        auto covers = list(field(change.fields, "covers"), is_place);
        if (!change.has_only({"id", "name", "permissions", "covers"}) || !change.ids({"id"}) || !change.text("name") ||
            !permissions.has_value() || !covers.has_value()) {
            return malformed;
        }
        const auto   found = by_id("id");
        const Group* before = found == groups.end() ? nullptr : &found->second;
        if (covers->empty() || !std::ranges::all_of(*covers, [&](const auto& place) { return exists(place); }) ||
            (before != nullptr && !before->name.has_value())) {
            return unfit;
        }
        Group after{.name = change.get("name"),
                    .once = std::nullopt,
                    .permissions = std::move(*permissions),
                    .covers = std::move(*covers),
                    .people = before != nullptr ? before->people : decltype(before->people){}};
        if (!may_give(change, "access.groups", change.get("id"), {before, &after}, std::nullopt)) {
            return not_allowed;
        }
        if (asks && before != nullptr && grows(change.get("id"), *before, after)) {
            return second_person;
        }
        groups.insert_or_assign(change.get("id"), std::move(after));
        return {};
    }
    if (kind == "remove-group") {
        if (!change.has_only({"id"}) || !change.ids({"id"})) {
            return malformed;
        }
        const auto group = by_id("id");
        if (group == groups.end()) {
            return unfit;
        }
        const auto* needed = group->second.name.has_value() ? "access.groups" : "access.share";
        if (!may_give(change, needed, group->first, {&group->second}, change.time)) {
            return not_allowed;
        }
        end(change.get("id"));
        return {};
    }
    if (kind == "put") {
        auto member = change.member();
        if (!change.has_only({"group", "person", "address", "from", "until"}) || !change.ids({"group"}) ||
            !change.key("person") || !member.has_value()) {
            return malformed;
        }
        const auto group = by_id("group");
        if (group == groups.end() || !group->second.name.has_value()) {
            return unfit;
        }
        if (!may_give(change, "access.people", group->first, {&group->second}, member->until)) {
            return not_allowed;
        }
        const auto had = group->second.people.find(change.get("person"));
        const bool more = had == group->second.people.end() || !lasts_as_long_as(had->second, *member);
        if (asks && more && is_large(group->second.permissions, group->first, group->second.covers)) {
            return second_person;
        }
        group->second.people.insert_or_assign(change.get("person"), std::move(*member));
        return {};
    }
    if (kind == "take") {
        if (!change.has_only({"group", "person"}) || !change.ids({"group"}) || !change.key("person")) {
            return malformed;
        }
        const auto group = by_id("group");
        const auto person = change.get("person");
        if (group == groups.end() || !group->second.name.has_value() || !group->second.people.contains(person)) {
            return unfit;
        }
        if (!may_give(change, "access.people", group->first, {&group->second}, change.time)) {
            return not_allowed;
        }
        group->second.people.erase(person);
        return {};
    }
    if (kind == "share") {
        auto       member = change.member();
        auto       permissions = change.permissions();
        const auto once = change.get("once");
        if (!change.has_only({"id", "machine", "key", "person", "address", "permissions", "from", "until", "once"}) ||
            !change.ids({"id", "machine"}) || !change.key("key") || !change.key("person") || !member.has_value() || !permissions.has_value() ||
            (once != "0" && once != "1")) {
            return malformed;
        }
        const auto   found = by_id("id");
        const Group* before = found == groups.end() ? nullptr : &found->second;
        const auto machine = machines.find(change.get("machine"));
        if (machine == machines.end() || machine->second.key != change.get("key") || (before != nullptr && before->name.has_value())) {
            return unfit;
        }
        const auto until = member->until;
        Group      after{.name = std::nullopt,
                         .once = once == "1" ? std::optional(change.number) : std::nullopt,
                         .permissions = std::move(*permissions),
                         .covers = {at_machine(change.get("machine"))},
                         .people = {{change.get("person"), std::move(*member)}}};
        if (!may_give(change, "access.share", change.get("id"), {before, &after}, until)) {
            return not_allowed;
        }
        const auto had = [&] {
            const auto& [person, now] = *after.people.begin();
            const auto then = before->people.find(person);
            return !before->once.has_value() && before->covers == after.covers &&
                   before->permissions.includes(after.permissions) && then != before->people.end() &&
                   lasts_as_long_as(then->second, now);
        };
        if (asks && (before == nullptr || !had()) && is_large(after.permissions, change.get("id"), after.covers)) {
            return second_person;
        }
        groups.insert_or_assign(change.get("id"), std::move(after));
        return {};
    }
    if (kind == "second-person") {
        const auto many = whole(change.get("machines"));
        const auto wait = whole(change.get("hours"));
        const bool off = change.get("machines") == "-" && change.get("hours") == "-";
        if (!change.has_only({"machines", "hours"}) ||
            (!off && (!many.has_value() || *many < 1 || !wait.has_value() || *wait < 1 || *wait > 168))) {
            return malformed;
        }
        // For whoever may do everything there is, everywhere.
        if (!may(change, "*", at_fleet(id))) {
            return not_allowed;
        }
        if (asks && (off || *many > second->machines || *wait < second->hours)) {
            return second_person;
        }
        if (off) {
            second.reset();
            proposals.clear();
        } else {
            second = SecondPerson{.machines = *many, .hours = *wait};
        }
        return {};
    }
    if (kind == "offer") {
        const auto stays = change.get("stays");
        if (!change.has_only({"person", "address", "stays"}) || !change.key("person") || !change.text("address") ||
            (!stays.empty() && !is_id(stays))) {
            return malformed;
        }
        const auto to = change.get("person");
        if (to == owner || groups.contains(stays)) {
            return unfit;
        }
        // Nobody else holds it out, but whoever may do everything can be the
        // second person, or stop it.
        if (change.get("by") != owner && (!agreed || !may(change, "*", at_fleet(id)))) {
            return not_allowed;
        }
        if (asks) {
            return second_person;
        }
        offer = Offer{.to = to, .address = change.get("address"), .stays = stays, .time = change.time};
        return {};
    }
    if (kind == "end-offer") {
        if (!change.has_only({})) {
            return malformed;
        }
        if (!offer.has_value()) {
            return unfit;
        }
        if (change.get("by") != offer->to && !may(change, "*", at_fleet(id))) {
            return not_allowed;
        }
        offer.reset();
        return {};
    }
    if (kind == "take-over") {
        if (!change.has_only({})) {
            return malformed;
        }
        if (!offer.has_value() || change.time >= offer->time + kLasts) {
            return unfit;
        }
        if (change.get("by") != offer->to) {
            return not_allowed;
        }
        if (groups.contains(offer->stays)) {
            return unfit;
        }
        const auto   taken = *std::exchange(offer, std::nullopt);
        const auto   before = std::exchange(owner, taken.to);
        const Member was{.address = std::exchange(owner_address, taken.address), .from = {}, .until = {}};
        leave(owner);
        leave(before);
        std::erase_if(proposals, [&](const auto& entry) { return entry.second.by == before; });
        if (!taken.stays.empty()) {
            groups.emplace(taken.stays, Group{.name = "Administrators",
                                              .once = {},
                                              .permissions = Permissions({"*", "*@any", "*@system"}),
                                              .covers = {at_fleet(id)},
                                              .people = {{before, was}}});
        }
        return {};
    }
    const bool known = kind == "create" || kind == "propose" || kind == "agree" || kind == "drop";
    return unexpected(known ? Refused::unfit : Refused::unknown);
}

}  // namespace hawk::service
