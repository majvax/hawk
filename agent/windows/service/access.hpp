#pragma once

#include "fleet.hpp"
#include "may.hpp"

#include <cstdint>
#include <expected>
#include <filesystem>
#include <functional>
#include <map>
#include <mutex>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

// Who may come in, and what they may do: what the list of changes of this
// machine's fleet says (fleet.hpp). The relay only passes the list on. Every
// rule here is agent/linux/src/access.rs's too: change them together.
//
// The first change was vouched for by the enrollment code, and those after it
// follow from there, so what's kept never goes back. A relay could still hold
// some back: the owner says, with each join, how many there are, and nobody is
// let in until they're all here.
namespace hawk::service {

[[nodiscard]] std::int64_t unix_seconds();

// Someone let in, and what they could do when they were.
struct Admission {
    // A share for one visit, and the change that made it so.
    using Visit = Fleet::Visit;

    std::string        key;            // their identity key, base64
    bool               owner = false;  // the fleet's
    Permissions        permissions;
    std::vector<Visit> visits;         // the shares they're here by that end with this visit
    bool               once = false;   // nothing is left when they do

    [[nodiscard]] bool may(std::string_view permission) const { return permissions.has(permission); }
    [[nodiscard]] bool may_as(std::string_view permission, const As& account) const {
        return may(may::as_account(permission, account));
    }
};

// One for as long as the service runs: shells and scripts outlive the
// connection, and end with the share they came by also when there's none.
//
// Thread-safety: everything may be called from any thread. It asks nothing of
// anything else, so it can be asked under any lock.
class Access {
public:
    // Admitted, or why not.
    using Verdict = std::expected<Admission, std::string>;

    // Where the list is kept. Only SYSTEM and the administrators may write to
    // it. With none, nothing is kept. `as_self` is for the tests, which aren't
    // a service: files of whoever runs them will do.
    explicit Access(std::filesystem::path folder = {}, bool as_self = false)
        : folder_(std::move(folder)), as_self_(as_self) {}

    // What was kept for this machine: its id and its public key, base64.
    // Nobody is let in if that can't be read.
    [[nodiscard]] std::expected<void, std::string> open(const std::string& machine, const std::string& key);
    // Starts over, with the fleet it was just enrolled into. Whoever calls
    // this has checked that `first` is the right one.
    [[nodiscard]] std::expected<void, std::string> enroll(const std::string& machine, const std::string& key,
                                                          const SignedStatement& first);

    // Of the newest change that's here; 0 without a list.
    [[nodiscard]] std::int64_t number() const;

    // The fleet this machine is in, and those that's in, for their settings.
    using Above = std::vector<Fleet::Inner>;
    [[nodiscard]] Above above() const;

    // Takes in what the relay passed on, and keeps what's new of it. What
    // doesn't follow is passed over: some of it may have come already, and the
    // rest nobody was allowed to make. `each` has above() after every one
    // that's taken, as one may close something that the next one opens; it
    // can't ask anything here.
    void take(const std::vector<SignedStatement>& changes, const std::function<void(const Above&)>& each = {});

    // Whether whoever holds this key may come in, and to do what. `newest` is
    // the last change they know of.
    [[nodiscard]] Verdict admit(const std::string& person, std::int64_t newest, std::int64_t now = unix_seconds());
    // What someone may do here right now, whether they're here or not.
    [[nodiscard]] Verdict who(const std::string& person, std::int64_t now = unix_seconds()) const;
    // The same for someone who is: this visit isn't over.
    [[nodiscard]] Verdict again(const Admission& who, std::int64_t now = unix_seconds()) const;
    // Why someone let in earlier may not do this any more, if so.
    [[nodiscard]] std::optional<std::string> ended(const Admission& who, std::string_view permission,
                                                   std::int64_t now = unix_seconds()) const;

    // A viewer left: their shares for one visit are used from now.
    void left(const Admission& who, std::int64_t now = unix_seconds());

    // What the list doesn't say, kept beside it.
    struct Notes {
        // Shares for one visit, as `ID NUMBER` with the change that made them
        // so: when they were used (unix seconds).
        std::map<std::string, std::int64_t> visits;
        // The newest change the owner said there is.
        std::int64_t newest = 0;
    };

private:
    [[nodiscard]] Above   fleets_above() const;
    [[nodiscard]] Verdict standing(const std::string& person, const std::vector<Admission::Visit>& here_by,
                                   std::int64_t now) const;
    void                  save_notes() const;

    [[nodiscard]] std::expected<std::optional<std::string>, std::string> read(const wchar_t* name) const;

    std::filesystem::path folder_;
    bool                  as_self_ = false;
    mutable std::mutex    mutex_;
    std::string           machine_;
    std::string           key_;
    std::optional<Fleet>  fleet_;
    Notes                 notes_;
};

}  // namespace hawk::service
