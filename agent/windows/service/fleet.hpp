#pragma once

#include "statement.hpp"

#include <cstdint>
#include <expected>
#include <initializer_list>
#include <map>
#include <optional>
#include <set>
#include <span>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

// Who may do what on the machines of a top fleet: its list of changes, each
// signed by who made it, read from the start. The relay keeps the list but
// has no say in it. A change its author wasn't allowed to make ends it.
//
// The same rules are in client/src/fleet.rs, which says more, and in
// dashboard/src/security/fleet.ts. client/tests/fleet.json holds all three to
// them: change them together.
namespace hawk::service {

struct FleetChange;

// What someone may do: `screen.watch`, or with the account of the computer
// it's done as, `terminal.open@user` (see fleet.rs).
class Permissions {
public:
    Permissions() = default;
    explicit Permissions(std::set<std::string, std::less<>> all) : all_(std::move(all)) {}

    // The owner's.
    [[nodiscard]] static Permissions everything();

    [[nodiscard]] bool has(std::string_view permission) const;
    // Whether they may as some account or other: which, is checked once it's
    // asked.
    [[nodiscard]] bool has_as_any(std::string_view name) const;
    [[nodiscard]] bool includes(const Permissions& other) const;
    void               add(const Permissions& other);
    [[nodiscard]] bool empty() const { return all_.empty(); }
    bool               operator==(const Permissions&) const = default;
    // What both have.
    [[nodiscard]] Permissions both(const Permissions& other) const;
    // Those that `other` hasn't.
    [[nodiscard]] Permissions beyond(const Permissions& other) const;
    // The accounts any of them are as by name.
    [[nodiscard]] std::set<std::string> accounts() const;
    // With commas between them.
    [[nodiscard]] std::string to_string() const;

private:
    std::set<std::string, std::less<>> all_;
};

// What a fleet says of its machines' settings, by name: `shell.enabled`. In a
// change they're `shell.enabled=false`, with a `+` before those that let people
// do more than the other values would (see fleet.rs).
struct FleetSetting {
    std::string value;
    // Whoever signed it said that. A machine that finds one unsaid takes the
    // strictest value instead.
    bool        looser = false;

    bool operator==(const FleetSetting&) const = default;
};
using FleetSettings = std::map<std::string, FleetSetting, std::less<>>;

[[nodiscard]] std::optional<FleetSettings> parse_fleet_settings(std::string_view text);
// As in a change.
[[nodiscard]] std::string to_string(const FleetSettings& settings);

struct Fleet {
    // Why a change isn't taken: `order` when it doesn't follow the newest,
    // `unknown` when a newer Hawk made it, `unfit` when it's about something
    // that isn't there, or is already, and `second_person` when they may, but
    // only propose it, as somebody else has to agree.
    enum class Refused : std::uint8_t { malformed, signature, order, unknown, unfit, not_allowed, second_person };
    using Taken = std::expected<void, Refused>;

    // `fleet:ID`, with all that's in it, or `machine:ID`.
    using Places = std::set<std::string, std::less<>>;

    // Whether somewhere has only permissions of its own: then groups that cover
    // what's above it reach no further, but for these, by id. None while they
    // all do. The owner always does.
    using Own = std::optional<std::set<std::string, std::less<>>>;

    struct Inner {
        std::string                name;
        std::optional<std::string> parent;  // none for the top one
        // For the machines in it, and in the fleets inside that don't say
        // otherwise.
        FleetSettings              settings{};
        Own                        own{};
    };
    struct Machine {
        std::string key;  // its public key (base64), which whoever added it vouches for
        std::string fleet;
        Own         own{};
    };
    struct Member {
        std::string                 address;
        std::optional<std::int64_t> from;   // unix seconds; none for right away
        std::optional<std::int64_t> until;  // none until they're taken out
    };
    struct Group {
        std::optional<std::string>                 name;  // none for a share: one person, for one machine
        std::optional<std::int64_t>                once;  // a share that ends when they leave: the change that made it so
        Permissions                                permissions;
        Places                                     covers;
        std::map<std::string, Member, std::less<>> people;  // by public key (base64)
    };

    // Which changes take a second person: those that turn on what lets people
    // do more, and those that give somebody access to this many machines or
    // more.
    struct SecondPerson {
        std::int64_t machines = 0;
        std::int64_t hours = 0;  // after how many the owner may agree to their own
    };
    // A change that waits for one.
    struct Proposal {
        std::string                                     by;  // whose it is: their public key (base64)
        std::int64_t                                    time = 0;
        std::string                                     kind;
        std::map<std::string, std::string, std::less<>> fields;  // what that kind of change needs
    };

    // The whole fleet, held out to who may be its next owner.
    struct Offer {
        std::string  to;  // their public key (base64)
        std::string  address;
        std::string  stays;  // the group that's made for the owner then, with every permission; empty if there's none
        std::int64_t time = 0;
    };

    // An enrolment key: whoever has its private half, in a setup file, adds
    // machines with it, and can do nothing else. Each machine signs for itself.
    struct Key {
        std::string  name;
        std::string  key;   // its public half (base64)
        std::string  into;  // the fleet it adds them to: that one, and none inside
        std::string  by;    // who made it: it works for as long as they may add machines there themselves
        std::int64_t machines = 0;  // how many it's for
        std::int64_t used = 0;      // and how many it added
        std::int64_t until = 0;     // unix seconds
    };

    // A share that ends when they leave: its id, and the change that made it so.
    using Visit = std::pair<std::string, std::int64_t>;

    std::string  id;
    std::string  owner;  // public key (base64)
    std::string  owner_address;
    // Of the newest change, with its hash and its time (unix seconds).
    std::int64_t number = 0;
    std::string  head;
    std::int64_t time = 0;

    std::map<std::string, Inner, std::less<>>   fleets;  // the top one too
    std::map<std::string, Machine, std::less<>> machines;
    std::map<std::string, Group, std::less<>>   groups;
    std::optional<SecondPerson>                 second;     // none while nothing takes a second person
    std::map<std::int64_t, Proposal>            proposals;  // by the number of the change that proposed it
    std::optional<Offer>                        offer;      // it has the same owner until somebody takes it
    std::map<std::string, Key, std::less<>>     keys;       // by id

    // From its first change. That it's the right one is for the caller to know.
    [[nodiscard]] static std::expected<Fleet, Refused> start(const SignedStatement& first);

    // Takes in the next change; nothing is different if it's refused.
    [[nodiscard]] Taken add(const SignedStatement& signed_change);

    // What `person` (their key, base64) may do at a place, at `when`.
    [[nodiscard]] Permissions permissions(std::string_view person, std::string_view place, std::int64_t when) const;

    // The key with this public half (base64), if it still adds machines then.
    [[nodiscard]] const Key* working_key(std::string_view key, std::int64_t when) const;

    // The next change, to sign as `by`. `now` is in unix seconds.
    [[nodiscard]] std::string next(std::string_view by, std::int64_t now, std::string_view kind,
                                   std::initializer_list<std::pair<std::string_view, std::string_view>> with) const;

    // What gives it to them, for anyone but the owner, by id. Shares for one
    // visit are among them: nothing in the list says those are used up, so
    // whether a change is allowed can't depend on it, or not everyone would
    // read the list alike.
    [[nodiscard]] std::vector<const std::pair<const std::string, Group>*> through(std::string_view person,
                                                                                  std::string_view place,
                                                                                  std::int64_t     when) const;

    // `fleet` and those it's in, up to the top one.
    [[nodiscard]] std::vector<const std::pair<const std::string, Inner>*> upwards(std::string_view fleet) const;
    // What holds for machines in `fleet`: of each setting, what the nearest
    // says that says something.
    [[nodiscard]] FleetSettings settings(std::string_view fleet) const;
    // And for this machine.
    [[nodiscard]] FleetSettings settings_of(std::string_view machine) const;

    // Only what matters to one machine: the fleets it's in, and the groups
    // that reach it.
    [[nodiscard]] Fleet about(std::string_view machine) const;

    // What people can do on a machine by one state of its fleet that they
    // couldn't by another.
    struct Gains {
        std::map<std::string, Permissions> people;    // by address
        FleetSettings                      settings;  // those said to let people do more
    };
    // What this allows on a machine that `before` didn't, whenever it starts.
    // Taking away, or allowing the same in another way, is nothing.
    [[nodiscard]] Gains gains(const Fleet& before, std::string_view machine) const;

    // The address of someone in it.
    [[nodiscard]] std::optional<std::string> address(std::string_view person) const;

private:
    [[nodiscard]] std::vector<const std::pair<const std::string, Group>*> holding(
        std::string_view person, std::string_view place, std::int64_t when, std::optional<std::int64_t> until) const;
    [[nodiscard]] Permissions held(std::string_view person, std::string_view place, std::int64_t when,
                                   std::optional<std::int64_t> until) const;
    [[nodiscard]] bool        reaches(std::string_view group, const Places& covers, std::string_view place) const;
    [[nodiscard]] Places      felt(std::string_view group, const Places& covers) const;
    // None for the top fleet, or if it isn't there. And which fleet it's in.
    [[nodiscard]] std::optional<std::pair<Own, std::string>> own(std::string_view place) const;
    void                      end(const std::string& group);
    void                      leave(const std::string& person);
    [[nodiscard]] bool        exists(std::string_view place) const;
    [[nodiscard]] bool        may(const FleetChange& change, std::string_view permission, std::string_view place) const;
    [[nodiscard]] bool        may_give(const FleetChange& change, std::string_view permission, std::string_view group,
                                       std::initializer_list<const Group*> given, std::optional<std::int64_t> until) const;
    void                      forget(const std::string& place);
    [[nodiscard]] bool        is_large(const Permissions& given, std::string_view group, const Places& covers,
                                       const Places* known = nullptr, const Fleet* before = nullptr) const;
    [[nodiscard]] bool        grows(std::string_view group, const Group& before, const Group& after) const;
    [[nodiscard]] Taken       propose(const FleetChange& change);
    [[nodiscard]] Taken       agree(const FleetChange& change);
    [[nodiscard]] Taken       drop(const FleetChange& change);
    [[nodiscard]] Taken       apply(const FleetChange& change, bool agreed);
    [[nodiscard]] Taken       make(const FleetChange& change, bool agreed);
};

}  // namespace hawk::service
