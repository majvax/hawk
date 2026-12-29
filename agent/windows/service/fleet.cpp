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

bool lasts_as_long_as(const Fleet::Member& one, const Fleet::Member& other) {
    return (!one.from.has_value() || (other.from.has_value() && *one.from <= *other.from)) &&
           (!one.until.has_value() || (other.until.has_value() && *one.until >= *other.until));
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
        return fields.size() == kCommon + names.size() &&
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
    if (const auto taken = apply(*change); !taken.has_value()) {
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
        if (lasts && (!from.has_value() || *from <= when) && reaches(group.covers, place)) {
            found.push_back(&entry);
        }
    }
    return found;
}

bool Fleet::reaches(const Places& covers, std::string_view place) const {
    std::optional<std::string> inside;
    if (place.starts_with("machine:")) {
        const auto machine = machines.find(place.substr(8));
        if (machine == machines.end()) {
            return false;
        }
        if (covers.contains(place)) {
            return true;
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
        inside = fleet->second.parent;
    }
    return false;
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
                         [&, place = at_machine(machine)](const auto& entry) { return reaches(entry.second.covers, place); });
    return about;
}

Fleet::Gains Fleet::gains(const Fleet& before, std::string_view machine) const {
    const auto place = at_machine(machine);
    Gains      gains;
    for (const auto& [group_id, group] : groups) {
        if (!reaches(group.covers, place)) {
            continue;
        }
        for (const auto& [person, member] : group.people) {
            if (person == owner) {
                continue;
            }
            Permissions had;
            for (const auto& [old_id, old] : before.groups) {
                // Another visit is one more.
                const bool same = !old.once.has_value() || (old_id == group_id && old.once == group.once);
                const auto then = old.people.find(person);
                if (same && then != old.people.end() && lasts_as_long_as(then->second, member) &&
                    before.reaches(old.covers, place)) {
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

bool Fleet::may(const FleetChange& change, std::string_view permission, std::string_view place) const {
    return permissions(change.get("by"), place, change.time).has(permission);
}

// Whoever gives access, or takes it, has all that it is, everywhere it
// reaches. Given, it doesn't outlast theirs.
bool Fleet::may_give(const FleetChange& change, std::string_view permission, std::initializer_list<const Group*> given,
                     std::optional<std::int64_t> until) const {
    for (const auto* group : given) {
        for (const auto& place : group != nullptr ? group->covers : Places{}) {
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
    std::erase_if(groups, [&](auto& entry) { return entry.second.covers.erase(place) > 0 && entry.second.covers.empty(); });
}

Fleet::Taken Fleet::apply(const FleetChange& change) {
    constexpr auto malformed = unexpected(Refused::malformed);
    constexpr auto unfit = unexpected(Refused::unfit);
    constexpr auto not_allowed = unexpected(Refused::not_allowed);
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
        if (!may(change, "config.change", place) ||
            (loosens(*settings, fleet->second.settings) && !may(change, "config.loosen", place))) {
            return not_allowed;
        }
        fleet->second.settings = std::move(*settings);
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
            return not_allowed;
        }
        machines.emplace(change.get("id"), Machine{.key = change.get("key"), .fleet = into});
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
            !std::ranges::all_of(groups | std::views::values, [&](const Group& group) {
                const bool is_new = reaches(group.covers, there) && !reaches(group.covers, here);
                return !is_new || has.includes(group.permissions);
            })) {
            return not_allowed;
        }
        if (loosens(settings(into), settings(machine->second.fleet)) && !may(change, "config.loosen", here)) {
            return not_allowed;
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
        if (!may_give(change, "access.groups", {before, &after}, std::nullopt)) {
            return not_allowed;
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
        if (!may_give(change, needed, {&group->second}, change.time)) {
            return not_allowed;
        }
        groups.erase(group);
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
        if (!may_give(change, "access.people", {&group->second}, member->until)) {
            return not_allowed;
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
        if (!may_give(change, "access.people", {&group->second}, change.time)) {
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
        if (!may_give(change, "access.share", {before, &after}, until)) {
            return not_allowed;
        }
        groups.insert_or_assign(change.get("id"), std::move(after));
        return {};
    }
    return unexpected(kind == "create" ? Refused::unfit : Refused::unknown);
}

}  // namespace hawk::service
