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

// How long a share for one visit still works after its viewer left, for a
// dashboard that lost its connection.
constexpr std::int64_t kVisitGrace = 60;

constexpr const char* kCatchingUp = "this machine is waiting for the newest changes to its fleet";
constexpr const char* kNotInFleet = "this machine isn't in its fleet yet, or not any more";
constexpr const char* kNoList = "this machine doesn't know its fleet; its owner has to enroll it again";
constexpr const char* kNoAccess = "you don't have access to this machine, or not any more";
constexpr const char* kTakenAway = "you may not do this here any more";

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

std::expected<void, std::string> Access::open(const std::string& machine, const std::string& key) {
    const std::lock_guard lock(mutex_);
    if (fleet_.has_value() && machine_ == machine && key_ == key) {
        return {};
    }
    machine_ = machine;
    key_ = key;
    fleet_.reset();
    notes_ = {};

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
        } else if (!fleet->add(change).has_value()) {
            break;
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
        // Neither counts before the machine's new id is saved too.
        if (!replace(folder_ / kFleet, lines({first})) || !replace(folder_ / kNotes, "{}")) {
            return unexpected(std::format("couldn't keep the fleet's list (error {})", GetLastError()));
        }
    }
    machine_ = machine;
    key_ = key;
    fleet_ = std::move(*fleet);
    notes_ = {};
    return {};
}

std::int64_t Access::number() const {
    const std::lock_guard lock(mutex_);
    return fleet_.has_value() ? fleet_->number : 0;
}

Access::Above Access::above() const {
    const std::lock_guard lock(mutex_);
    return fleets_above();
}

Access::Above Access::fleets_above() const {
    Above above;
    if (!fleet_.has_value()) {
        return above;
    }
    const auto listed = fleet_->machines.find(machine_);
    if (listed != fleet_->machines.end() && listed->second.key == key_) {
        for (const auto* fleet : fleet_->upwards(listed->second.fleet)) {
            above.push_back(fleet->second);
        }
    }
    return above;
}

void Access::take(const std::vector<SignedStatement>& changes, const std::function<void(const Above&)>& each) {
    const std::lock_guard lock(mutex_);
    if (!fleet_.has_value()) {
        return;
    }
    std::vector<SignedStatement> fresh;
    for (const auto& change : changes) {
        if (const auto taken = fleet_->add(change); taken.has_value()) {
            fresh.push_back(change);
            if (each) {
                each(fleets_above());
            }
        } else {
            spdlog::warn("access: passing over a change to this machine's fleet: {}", why(taken.error()));
        }
    }
    // They count all the same: some may take something away. What isn't kept
    // comes again once the service has started anew.
    if (!fresh.empty() && !folder_.empty() && !write(folder_ / kFleet, lines(fresh), true)) {
        spdlog::error("access: couldn't keep what's new in this machine's fleet (error {})", GetLastError());
    }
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
    return standing(who.key, who.visits, now);
}

std::optional<std::string> Access::ended(const Admission& who, std::string_view permission, std::int64_t now) const {
    const auto still = again(who, now);
    if (!still.has_value()) {
        return still.error();
    }
    return still->may(permission) ? std::nullopt : std::optional<std::string>(kTakenAway);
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
    if (person == fleet_->owner) {
        return Admission{
            .key = person, .owner = true, .permissions = Permissions::everything(), .visits = {}, .once = false};
    }
    const auto used = [&](const Admission::Visit& visit) {
        const auto left = notes_.visits.find(note(visit));
        return left != notes_.visits.end() && now - left->second > kVisitGrace &&
               std::ranges::find(here_by, visit) == here_by.end();
    };
    Admission   admission{.key = person};
    std::size_t ways = 0;
    for (const auto* entry : fleet_->through(person, std::format("machine:{}", machine_), now)) {
        const auto& [id, group] = *entry;
        if (group.once.has_value()) {
            Admission::Visit visit{id, *group.once};
            if (used(visit)) {
                continue;
            }
            admission.visits.push_back(std::move(visit));
        }
        admission.permissions.add(group.permissions);
        ++ways;
    }
    if (ways == 0) {
        return unexpected(kNoAccess);
    }
    admission.once = admission.visits.size() == ways;
    return admission;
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
