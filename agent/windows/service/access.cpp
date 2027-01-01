#include "access.hpp"

#include "win_util.hpp"

#include <glaze/glaze.hpp>
#include <spdlog/spdlog.h>

#include <algorithm>
#include <chrono>
#include <format>
#include <fstream>
#include <iterator>
#include <set>
#include <system_error>
#include <utility>

namespace hawk::service {

namespace {

namespace fs = std::filesystem;
using std::unexpected;

// One change a line, as the relay sends them.
constexpr const wchar_t* kFleet = L"fleet.jsonl";
constexpr const wchar_t* kNotes = L"access.json";
constexpr const wchar_t* kAccepted = L"accepted";

// How long a share for one visit still works after its viewer left, for a
// dashboard that lost its connection.
constexpr std::int64_t kVisitGrace = 60;

constexpr const char* kCatchingUp = "this machine is waiting for the newest changes to its fleet";
constexpr const char* kNotInFleet = "this machine isn't in its fleet yet, or not any more";
constexpr const char* kNoList = "this machine doesn't know its fleet; its owner has to enroll it again";
constexpr const char* kNoAccess = "you don't have access to this machine, or not any more";
constexpr const char* kTakenAway = "you may not do this here any more";
constexpr const char* kTooNew = "you've been given access, and this machine waits a while before that counts";
constexpr const char* kNotAccepted = "you've been given access, and someone at this machine has to accept it first";

// Of those a change is about, how many are named to the relay: whoever made it
// knows them.
constexpr std::size_t kMostPeople = 20;

[[nodiscard]] std::string_view why(Fleet::Refused refused) {
    switch (refused) {
        case Fleet::Refused::malformed:
            return "it's malformed";
        case Fleet::Refused::signature:
            return "it isn't signed by who it says made it";
        case Fleet::Refused::order:
            return "it doesn't follow the newest";
        case Fleet::Refused::unknown:
            return "a newer Hawk made it";
        case Fleet::Refused::unfit:
            return "it's about something that isn't there, or is already";
        case Fleet::Refused::not_allowed:
            return "who made it wasn't allowed to";
        case Fleet::Refused::second_person:
            return "it takes a second person";
    }
    return "?";
}

[[nodiscard]] std::string note(const Admission::Visit& visit) {
    return std::format("{} {}", visit.first, visit.second);
}

[[nodiscard]] std::string lines(const std::vector<SignedStatement>& changes) {
    std::string all;
    for (const auto& change : changes) {
        all += glz::write_json(change).value_or("") + "\n";
    }
    return all;
}

// Returns once it's on the disk.
[[nodiscard]] bool write(const fs::path& path, std::string_view contents, bool append) {
    const win::UniqueHandle file(CreateFileW(path.c_str(), append ? FILE_APPEND_DATA : GENERIC_WRITE, FILE_SHARE_READ,
                                             nullptr, append ? OPEN_ALWAYS : CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL,
                                             nullptr));
    DWORD written = 0;
    return file && WriteFile(file.get(), contents.data(), static_cast<DWORD>(contents.size()), &written, nullptr) != FALSE &&
           written == contents.size() && FlushFileBuffers(file.get()) != FALSE;
}

// All of it or none, should the PC stop halfway.
[[nodiscard]] bool replace(const fs::path& path, std::string_view contents) {
    std::error_code ignored;
    fs::create_directories(path.parent_path(), ignored);
    const auto temporary = fs::path(path).concat(L".tmp");
    return write(temporary, contents, false) &&
           MoveFileExW(temporary.c_str(), path.c_str(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) != FALSE;
}

}  // namespace

std::int64_t unix_seconds() {
    return std::chrono::duration_cast<std::chrono::seconds>(std::chrono::system_clock::now().time_since_epoch())
        .count();
}

std::expected<std::optional<std::string>, std::string> Access::read(const wchar_t* name) const {
    if (!as_self_) {
        return win::read_protected_file(folder_ / name);
    }
    std::ifstream file(folder_ / name, std::ios::binary);
    return file ? std::optional(std::string{std::istreambuf_iterator<char>(file), std::istreambuf_iterator<char>()})
                : std::nullopt;
}

std::optional<SignedStatement> Access::first() const {
    const auto      kept = read(kFleet);
    SignedStatement change;
    if (!kept.has_value() || !kept->has_value() || !(*kept)->contains('\n') ||
        glz::read_json(change, std::string_view(**kept).substr(0, (*kept)->find('\n')))) {
        return std::nullopt;
    }
    return change;
}

std::expected<void, std::string> Access::open(const std::string& machine, const std::string& key) {
    const std::lock_guard lock(mutex_);
    if (fleet_.has_value() && machine_ == machine && key_ == key) {
        return {};
    }
    machine_ = machine;
    key_ = key;
    fleet_.reset();
    notes_ = {};
    before_.clear();

    // Something unreadable isn't nothing yet: it could be hiding that a share
    // was used up.
    const auto noted = read(kNotes);
    Notes      notes;
    if (!noted.has_value()) {
        return unexpected(std::format("access.json: {}", noted.error()));
    }
    if (noted->has_value() && glz::read_json(notes, **noted)) {
        return unexpected("access.json is damaged");
    }
    const auto kept = read(kFleet);
    if (!kept.has_value()) {
        return unexpected(std::format("fleet.jsonl: {}", kept.error()));
    }
    if (!kept->has_value()) {
        return unexpected("there's none");
    }

    std::optional<Fleet> fleet;
    std::vector<Fleet>   before;
    std::string_view     rest = **kept;
    std::size_t          whole = 0;  // how much of the file holds up
    while (!rest.empty()) {
        const auto      end = rest.find('\n');
        SignedStatement change;
        if (end == std::string_view::npos || glz::read_json(change, rest.substr(0, end))) {
            break;
        }
        if (!fleet.has_value()) {
            auto first = Fleet::start(change);
            if (!first.has_value()) {
                return unexpected(std::format("its first change doesn't hold up: {}", why(first.error())));
            }
            fleet = std::move(*first);
        } else {
            const bool waited = std::ranges::contains(notes.waiting, fleet->number + 1, &Waiting::number);
            auto       was = waited ? std::optional(fleet->about(machine)) : std::nullopt;
            if (!fleet->add(change).has_value()) {
                break;
            }
            if (was.has_value()) {
                before.push_back(std::move(*was));
            }
        }
        rest.remove_prefix(end + 1);
        whole += end + 1;
    }
    if (!fleet.has_value()) {
        return unexpected("fleet.jsonl is damaged");
    }
    if (!rest.empty()) {
        // The PC stopped while it was written, or the disk was full. The relay
        // has the rest.
        spdlog::warn("access: what's kept of this machine's fleet is only good up to change {}", fleet->number);
        if (!replace(folder_ / kFleet, std::string_view(**kept).substr(0, whole))) {
            return unexpected(std::format("fleet.jsonl can't be written (error {})", GetLastError()));
        }
    }
    fleet_ = std::move(fleet);
    notes_ = std::move(notes);
    before_ = std::move(before);
    // One that's to come again is new then.
    notes_.waiting.resize(std::min(notes_.waiting.size(), before_.size()));
    return {};
}

std::expected<void, std::string> Access::enroll(const std::string& machine, const std::string& key,
                                                const SignedStatement& first) {
    auto fleet = Fleet::start(first);
    if (!fleet.has_value()) {
        return unexpected(std::format("the fleet's first change doesn't hold up: {}", why(fleet.error())));
    }
    const std::lock_guard lock(mutex_);
    if (!folder_.empty()) {
        std::error_code ignored;
        fs::remove(folder_ / kAccepted, ignored);  // it was about the last one
        // Neither counts before the machine's new id is saved too.
        if (!replace(folder_ / kFleet, lines({first})) || !replace(folder_ / kNotes, "{}")) {
            return unexpected(std::format("couldn't keep the fleet's list (error {})", GetLastError()));
        }
    }
    machine_ = machine;
    key_ = key;
    fleet_ = std::move(*fleet);
    notes_ = {};
    before_.clear();
    return {};
}

std::int64_t Access::number() const {
    const std::lock_guard lock(mutex_);
    return fleet_.has_value() ? fleet_->number : 0;
}

void Access::go_by(const Terms& terms) {
    const std::lock_guard lock(mutex_);
    terms_ = terms;
}

Above Access::above(std::int64_t now) const {
    const std::lock_guard lock(mutex_);
    return fleets_above(now);
}

Above Access::fleets_above(std::int64_t now) const {
    Above above;
    if (!fleet_.has_value()) {
        return above;
    }
    const auto listed = fleet_->machines.find(machine_);
    if (listed == fleet_->machines.end() || listed->second.key != key_) {
        return above;
    }
    for (const auto* fleet : fleet_->upwards(listed->second.fleet)) {
        above.fleets.push_back(fleet->second);
    }
    const auto settings = fleet_->settings_of(machine_);
    for (const auto* before : still(Takes::later, now)) {
        const auto had = before->settings_of(machine_);
        for (const auto& [key, setting] : settings) {
            const auto old = had.find(key);
            if (setting.looser && (old == had.end() || old->second != setting)) {
                above.fresh.insert(key);
            }
        }
    }
    return above;
}

void Access::take(const std::vector<SignedStatement>& changes, const Each& each, std::int64_t now) {
    const std::lock_guard lock(mutex_);
    if (!fleet_.has_value()) {
        return;
    }
    std::vector<SignedStatement> fresh;
    const auto                   count = before_.size();
    const auto                   newest = notes_.newest;
    bool                         news = false;
    for (const auto& change : changes) {
        auto       before = notes_.joined ? std::optional(fleet_->about(machine_)) : std::nullopt;
        const auto owner = fleet_->owner;
        if (const auto taken = fleet_->add(change); !taken.has_value()) {
            spdlog::warn("access: passing over a change to this machine's fleet: {}", why(taken.error()));
            continue;
        }
        fresh.push_back(change);
        for (std::size_t i = 0; i < before_.size(); ++i) {
            auto& waiting = notes_.waiting[i];
            if (waiting.gone) {
                continue;
            }
            const auto left = fleet_->gains(before_[i], machine_);
            const auto settings = parse_fleet_settings(waiting.settings).value_or(FleetSettings{});
            const auto still_there = [](const auto& all) {
                return [&all](const auto& entry) { return all.contains(entry.first); };
            };
            waiting.gone = std::ranges::none_of(waiting.people, still_there(left.people)) &&
                           std::ranges::none_of(settings, still_there(left.settings));
            news |= waiting.gone;
        }
        if (fleet_->owner != owner) {
            // Whoever had it can't hold up everyone from here on.
            notes_.newest = std::min(notes_.newest, fleet_->number);
        }
        if (before.has_value()) {
            const auto gains = fleet_->gains(*before, machine_);
            const auto fields = parse_statement(change.statement, "hawk-fleet-v1");
            Waiting    waiting{.number = fleet_->number,
                               // A clock that's far behind would otherwise be
                               // done waiting once it's right.
                               .seen = std::max(now, fleet_->time),
                               .by = fleet_->address(fields.has_value() ? field(*fields, "by") : "")
                                         .value_or("someone who isn't in it any more"),
                               .people = {},
                               .settings = to_string(gains.settings),
                               .gone = false};
            for (const auto& [address, permissions] : gains.people) {
                waiting.people.emplace(address, permissions.to_string());
            }
            if (waits(waiting, now)) {
                notes_.waiting.push_back(std::move(waiting));
                before_.push_back(std::move(*before));
            }
        }
        if (each) {
            terms_ = each(fleets_above(now));
        }
    }
    if (fresh.empty()) {
        return;
    }
    // First that they wait, or they wouldn't after a restart.
    if (before_.size() != count || notes_.newest != newest || news) {
        save_notes();
    }
    // They count all the same: some may take something away. What isn't kept
    // comes again once the service has started anew.
    if (!folder_.empty() && !write(folder_ / kFleet, lines(fresh), true)) {
        spdlog::error("access: couldn't keep what's new in this machine's fleet (error {})", GetLastError());
    }
}

void Access::caught_up() {
    const std::lock_guard lock(mutex_);
    if (!fleet_.has_value() || notes_.joined) {
        return;
    }
    const auto listed = fleet_->machines.find(machine_);
    if (listed != fleet_->machines.end() && listed->second.key == key_) {
        notes_.joined = true;
        save_notes();
    }
}

bool Access::is_new(Takes takes, std::int64_t seen, std::int64_t now) const {
    return takes == Takes::here || (takes == Takes::later && now - seen < terms_.wait);
}

bool Access::waits(const Waiting& waiting, std::int64_t now) const {
    return (!waiting.people.empty() && is_new(terms_.access, waiting.seen, now)) ||
           (!waiting.settings.empty() && terms_.looser == Takes::later && is_new(Takes::later, waiting.seen, now));
}

std::vector<const Fleet*> Access::still(Takes takes, std::int64_t now) const {
    std::vector<const Fleet*> all;
    for (std::size_t i = 0; i < before_.size(); ++i) {
        if (is_new(takes, notes_.waiting[i].seen, now)) {
            all.push_back(&before_[i]);
        }
    }
    return all;
}

std::vector<Access::Told> Access::waiting() const {
    const std::lock_guard lock(mutex_);
    std::vector<Told>     all;
    for (const auto& waiting : notes_.waiting) {
        if (waiting.gone) {
            continue;
        }
        const bool accept = !waiting.people.empty() && terms_.access == Takes::here;
        Told       told{.number = waiting.number,
                        .until = accept ? std::nullopt : std::optional(waiting.seen + terms_.wait),
                        .by = waiting.by,
                        .people = {},
                        .settings = waiting.settings};
        for (const auto& [address, permissions] : waiting.people) {
            if (told.people.size() == kMostPeople) {
                break;
            }
            told.people.push_back(address);
        }
        all.push_back(std::move(told));
    }
    return all;
}

std::int64_t Access::accepted() const {
    std::error_code ignored;
    if (folder_.empty() || !fs::exists(folder_ / kAccepted, ignored)) {
        return 0;
    }
    const auto said = read(kAccepted);
    fs::remove(folder_ / kAccepted, ignored);
    if (!said.has_value()) {
        spdlog::warn("access: what was accepted here doesn't count: {}", said.error());
        return 0;
    }
    return parse_int(said->value_or("")).value_or(0);
}

bool Access::settle(std::int64_t now) {
    const std::lock_guard lock(mutex_);
    if (before_.empty()) {
        return false;
    }
    const auto           number = accepted();
    std::vector<Waiting> waiting;
    std::vector<Fleet>   before;
    for (std::size_t i = 0; i < before_.size(); ++i) {
        if (notes_.waiting[i].number > number && waits(notes_.waiting[i], now)) {
            waiting.push_back(std::move(notes_.waiting[i]));
            before.push_back(std::move(before_[i]));
        }
    }
    const bool any = before.size() < before_.size();
    notes_.waiting = std::move(waiting);
    before_ = std::move(before);
    if (any) {
        spdlog::info("access: what's new in this machine's fleet counts now{}", number > 0 ? ": it was accepted here" : "");
        save_notes();
    }
    return any;
}

Access::Verdict Access::admit(const std::string& person, std::int64_t newest, std::int64_t now) {
    const std::lock_guard lock(mutex_);
    if (!fleet_.has_value()) {
        return unexpected(kNoList);
    }
    // Only the owner's word holds up everyone: anybody else could keep them
    // all out with it.
    if (person == fleet_->owner && newest > notes_.newest) {
        notes_.newest = newest;
        save_notes();
    }
    return newest > fleet_->number ? unexpected(kCatchingUp) : standing(person, {}, now);
}

Access::Verdict Access::who(const std::string& person, std::int64_t now) const {
    const std::lock_guard lock(mutex_);
    return standing(person, {}, now);
}

Access::Verdict Access::again(const Admission& who, std::int64_t now) const {
    const std::lock_guard lock(mutex_);
    auto                  still = standing(who.key, who.visits, now);
    if (still.has_value()) {
        still->signed_in = who.signed_in;
    }
    return still;
}

std::optional<std::string> Access::ended(const Admission& who, std::string_view permission, std::int64_t now) const {
    const auto still = again(who, now);
    if (!still.has_value()) {
        return still.error();
    }
    return still->may(permission) ? std::nullopt : std::optional<std::string>(kTakenAway);
}

std::optional<std::string> Access::ended_as(const Admission& who, std::string_view permission, const As& account,
                                            std::int64_t now) const {
    const auto still = again(who, now);
    if (!still.has_value()) {
        return still.error();
    }
    return still->may_as(permission, account) ? std::nullopt : std::optional<std::string>(kTakenAway);
}

Access::Verdict Access::standing(const std::string& person, const std::vector<Admission::Visit>& here_by,
                                 std::int64_t now) const {
    if (!fleet_.has_value()) {
        return unexpected(kNoList);
    }
    if (notes_.newest > fleet_->number) {
        return unexpected(kCatchingUp);
    }
    const auto listed = fleet_->machines.find(machine_);
    if (listed == fleet_->machines.end() || listed->second.key != key_) {
        return unexpected(kNotInFleet);
    }
    auto now_has = by(*fleet_, person, here_by, now);
    if (now_has.ways == 0) {
        return unexpected(kNoAccess);
    }
    bool once = now_has.visits.size() == now_has.ways;
    for (const auto* before : still(terms_.access, now)) {
        const auto had = by(*before, person, here_by, now);
        now_has.permissions = now_has.permissions.both(had.permissions);
        // Without the visits, there would be nothing left by that either.
        once |= had.ways > 0 && had.visits.size() == had.ways;
        std::ranges::copy_if(had.visits, std::back_inserter(now_has.visits), [&](const Admission::Visit& visit) {
            return !std::ranges::contains(now_has.visits, visit);
        });
    }
    if (now_has.permissions.empty()) {
        return unexpected(terms_.access == Takes::here ? kNotAccepted : kTooNew);
    }
    // A new one is somebody new here, for as long as that waits.
    const bool owner = person == fleet_->owner && now_has.permissions == Permissions::everything();
    return Admission{.key = person,
                     .owner = owner,
                     .permissions = std::move(now_has.permissions),
                     .visits = std::move(now_has.visits),
                     .once = once};
}

Access::By Access::by(const Fleet& fleet, const std::string& person, const std::vector<Admission::Visit>& here_by,
                      std::int64_t now) const {
    const auto used = [&](const Admission::Visit& visit) {
        const auto left = notes_.visits.find(note(visit));
        return left != notes_.visits.end() && now - left->second > kVisitGrace &&
               !std::ranges::contains(here_by, visit);
    };
    By by;
    if (person == fleet.owner) {
        by.permissions = Permissions::everything();
        by.ways = 1;
        return by;
    }
    for (const auto* entry : fleet.through(person, std::format("machine:{}", machine_), now)) {
        const auto& [id, group] = *entry;
        if (group.once.has_value()) {
            Admission::Visit visit{id, *group.once};
            if (used(visit)) {
                continue;
            }
            by.visits.push_back(std::move(visit));
        }
        by.permissions.add(group.permissions);
        ++by.ways;
    }
    return by;
}

void Access::left(const Admission& who, std::int64_t now) {
    const std::lock_guard lock(mutex_);
    bool                  news = false;
    for (const auto& visit : who.visits) {
        news |= notes_.visits.try_emplace(note(visit), now).second;
    }
    if (news) {
        save_notes();
    }
}

void Access::save_notes() const {
    if (!folder_.empty() && !replace(folder_ / kNotes, glz::write_json(notes_).value_or("{}"))) {
        spdlog::error("access: couldn't keep who was here (error {})", GetLastError());
    }
}

}  // namespace hawk::service
