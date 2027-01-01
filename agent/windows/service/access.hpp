#pragma once

#include "config.hpp"
#include "fleet.hpp"
#include "may.hpp"

#include <cstdint>
#include <expected>
#include <filesystem>
#include <functional>
#include <map>
#include <memory>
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
//
// This machine may be told to wait with what's new, or to have someone here
// accept it ([[remote]] in config.hpp). Then a change that gives somebody more
// here leaves behind what they had before it, for as long as it waits, and
// what someone may do is what they have by all of those and by the list as it
// is. So what's taken away is gone at once, and given back it's new.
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
    // The accounts they signed in to with a password (sign_in.hpp), by name, each
    // with the token Windows gave for it.
    std::map<std::string, std::shared_ptr<void>, std::less<>> signed_in{};

    [[nodiscard]] bool may(std::string_view permission) const { return permissions.has(permission); }
    [[nodiscard]] bool may_as(std::string_view permission, const As& account) const {
        return may(may::as_account(permission, account)) ||
               (token_of(account) != nullptr && may(std::string(permission) + "@password"));
    }
    // Null for one they didn't sign in to.
    [[nodiscard]] std::shared_ptr<void> token_of(const As& account) const {
        const auto found = account.kind == As::Kind::named ? signed_in.find(account.name) : signed_in.end();
        return found == signed_in.end() ? nullptr : found->second;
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

    // The first change that's kept, of whichever machine this was; none if it
    // can't be read.
    [[nodiscard]] std::optional<SignedStatement> first() const;

    // Of the newest change that's here; 0 without a list.
    [[nodiscard]] std::int64_t number() const;

    // Goes by these from now on. What was waiting may count then.
    void go_by(const Terms& terms);

    // What this machine's fleets say of its settings.
    [[nodiscard]] Above above(std::int64_t now = unix_seconds()) const;

    // Takes in what the relay passed on, and keeps what's new of it. What
    // doesn't follow is passed over: some of it may have come already, and the
    // rest nobody was allowed to make. `each` has above() after every one
    // that's taken, as one may close something that the next one opens, and
    // says what to go by from then on; it can't ask anything here.
    using Each = std::function<Terms(const Above&)>;
    void take(const std::vector<SignedStatement>& changes, const Each& each = {}, std::int64_t now = unix_seconds());
    // All there was is here. What the list said by the time this machine was
    // first in it is as whoever added it wanted it; only what comes later is
    // new.
    void caught_up();

    // A change that lets people do more here than before, and doesn't count yet.
    struct Waiting {
        std::int64_t number = 0;
        // Since when it's here, by this machine's clock (unix seconds).
        std::int64_t seen = 0;
        // The address of who made it.
        std::string by;
        // What's new for whom, by address, and the settings as the list has
        // them.
        std::map<std::string, std::string> people;
        std::string                        settings;
        // All of it was taken back since, so it's nothing to show. It holds
        // back what it did until its time all the same: given again, it waits
        // by its own change, and whatever else there is to get around this
        // doesn't.
        bool                               gone = false;
    };
    // The same as the relay is told it.
    struct Told {
        std::int64_t                number = 0;
        std::optional<std::int64_t> until;  // none if that's for someone here to say
        std::string                 by;
        std::vector<std::string>    people;  // some of them, if they're many
        std::string                 settings;

        bool operator==(const Told&) const = default;
    };
    [[nodiscard]] std::vector<Told> waiting() const;
    // Lets go of what has waited for long enough, and of what someone here
    // accepted: up to the change whose number they left in the file `accepted`
    // (hawk-setup). Whether there was any.
    bool settle(std::int64_t now = unix_seconds());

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
    // The same for what's as one of this PC's accounts.
    [[nodiscard]] std::optional<std::string> ended_as(const Admission& who, std::string_view permission, const As& account,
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
        // It has been in its fleet: see caught_up().
        bool joined = false;
        // The changes that wait, oldest first.
        std::vector<Waiting> waiting{};
    };

private:
    // What someone has by one state of the fleet.
    struct By {
        Permissions                   permissions;
        std::vector<Admission::Visit> visits;  // the shares among it that end with this visit
        std::size_t                   ways = 0;
    };

    [[nodiscard]] Above fleets_above(std::int64_t now) const;
    [[nodiscard]] bool  is_new(Takes takes, std::int64_t seen, std::int64_t now) const;
    [[nodiscard]] bool  waits(const Waiting& waiting, std::int64_t now) const;
    // What there was before each change that's still too new.
    [[nodiscard]] std::vector<const Fleet*> still(Takes takes, std::int64_t now) const;
    // The change up to which someone at this machine accepted what waits, said
    // once.
    [[nodiscard]] std::int64_t accepted() const;
    [[nodiscard]] By           by(const Fleet& fleet, const std::string& person,
                                  const std::vector<Admission::Visit>& here_by, std::int64_t now) const;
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
    Terms                 terms_;
    // What the fleet was, to this machine, before each change that waits.
    std::vector<Fleet>    before_;
};

}  // namespace hawk::service
