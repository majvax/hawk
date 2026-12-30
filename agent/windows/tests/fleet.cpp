// The examples every reader of a fleet's list is held to (see
// client/tests/make-fleet.ts).

#include "service/fleet.hpp"

#include <glaze/glaze.hpp>

#include <cstdint>
#include <cstdio>
#include <fstream>
#include <iterator>
#include <map>
#include <optional>
#include <set>
#include <sstream>
#include <string>
#include <vector>

namespace {

struct May {
    std::string              who;
    std::string              place;
    std::int64_t             time = 0;
    std::vector<std::string> has;
    std::vector<std::string> lacks;
};

// What a fleet's machines go by.
struct Holds {
    std::string fleet;
    std::string are;
};

// What's new on a machine since the first `after` changes.
struct New {
    std::string                        machine;
    std::size_t                        after = 0;
    std::map<std::string, std::string> people;
    std::string                        settings;
};

struct Both {
    std::string one;
    std::string two;
    std::string are;
};

struct Example {
    std::string                                 name;
    bool                                        fresh = false;
    std::vector<hawk::service::SignedStatement> changes;
    std::optional<std::string>                  refused;
    std::vector<May>                            may;
    std::vector<Holds>                          settings;
    std::vector<New>                            gains;
    std::vector<Both>                           both;
    std::optional<std::vector<std::int64_t>>    proposals;  // those that wait, by number
    std::optional<std::string>                  owner;      // whose it is
    std::optional<std::string>                  offered;    // to whom it's held out
    std::optional<std::map<std::string, std::int64_t>> keys;  // how many machines each key added
};

struct Examples {
    std::vector<hawk::service::SignedStatement> base;
    std::vector<Example>                        cases;
};

using hawk::service::Fleet;
using hawk::service::Permissions;

std::string text(const Fleet::Gains& gains) {
    std::string all = to_string(gains.settings);
    for (const auto& [address, permissions] : gains.people) {
        all += " " + address + ":" + permissions.to_string();
    }
    return all;
}

std::string text(const New& expected) {
    std::string all = expected.settings;
    for (const auto& [address, permissions] : expected.people) {
        all += " " + address + ":" + permissions;
    }
    return all;
}

// The list's names are plain enough to take apart here.
Permissions permissions(const std::string& list) {
    std::set<std::string, std::less<>> all;
    std::istringstream                 stream(list);
    for (std::string one; std::getline(stream, one, ',');) {
        all.insert(one);
    }
    return Permissions(std::move(all));
}

const char* why(Fleet::Refused refused) {
    switch (refused) {
        case Fleet::Refused::malformed: return "malformed";
        case Fleet::Refused::signature: return "signature";
        case Fleet::Refused::order: return "order";
        case Fleet::Refused::unknown: return "unknown";
        case Fleet::Refused::unfit: return "unfit";
        case Fleet::Refused::not_allowed: return "not allowed";
        case Fleet::Refused::second_person: return "second person";
    }
    return "?";
}

// What's wrong with how this one is read, or nothing.
std::string problem(const std::vector<hawk::service::SignedStatement>& base, const Example& example) {
    auto list = example.fresh ? std::vector<hawk::service::SignedStatement>{} : base;
    list.insert(list.end(), example.changes.begin(), example.changes.end());

    std::optional<Fleet>       fleet;
    std::optional<std::string> refused;
    std::vector<Fleet>         states;  // as it was after each change
    for (const auto& change : list) {
        if (fleet.has_value() && !example.gains.empty()) {
            states.push_back(*fleet);
        }
        if (!fleet.has_value()) {
            auto started = Fleet::start(change);
            if (!started.has_value()) {
                refused = why(started.error());
                break;
            }
            fleet = std::move(*started);
        } else if (const auto taken = fleet->add(change); !taken.has_value()) {
            refused = why(taken.error());
            break;
        }
    }
    if (refused != example.refused) {
        return "it was " + refused.value_or("taken");
    }
    const auto expected = static_cast<std::int64_t>(list.size()) - (refused.has_value() ? 1 : 0);
    if ((fleet.has_value() ? fleet->number : 0) != expected) {
        return "it stopped too early";
    }
    for (const auto& may : example.may) {
        const auto held = fleet->permissions(may.who, may.place, may.time);
        for (const auto& permission : may.has) {
            if (!held.has(permission)) {
                return "missing " + permission + " at " + may.place;
            }
        }
        for (const auto& permission : may.lacks) {
            if (held.has(permission)) {
                return "has " + permission + " at " + may.place;
            }
        }
    }
    for (const auto& [id, are] : example.settings) {
        if (const auto held = to_string(fleet->settings(id)); held != are) {
            return "the settings of " + id + " are " + held;
        }
    }
    for (const auto& expected : example.gains) {
        const auto before = states.at(expected.after - 1).about(expected.machine);
        const auto gains = text(fleet->gains(before, expected.machine));
        if (gains != text(expected) || text(fleet->about(expected.machine).gains(before, expected.machine)) != gains) {
            return "new on " + expected.machine + " is " + gains;
        }
    }
    if (example.proposals.has_value() &&
        !std::ranges::equal(fleet->proposals, *example.proposals, {}, [](const auto& entry) { return entry.first; })) {
        return "other proposals wait: " + std::to_string(fleet->proposals.size());
    }
    const auto offered = fleet->offer.has_value() ? std::optional(fleet->offer->to) : std::nullopt;
    if (example.owner.has_value() && (fleet->owner != *example.owner || offered != example.offered)) {
        return "it's somebody else's";
    }
    if (example.keys.has_value()) {
        std::map<std::string, std::int64_t> used;
        for (const auto& [id, key] : fleet->keys) {
            used.emplace(id, key.used);
        }
        if (used != *example.keys) {
            return "the keys added other numbers of machines";
        }
    }
    for (const auto& [one, two, are] : example.both) {
        const auto both = permissions(one).both(permissions(two)).to_string();
        if (both != are || permissions(two).both(permissions(one)).to_string() != are) {
            return "in both " + one + " and " + two + " is " + both;
        }
    }
    return {};
}

}  // namespace

template <>
struct glz::meta<Example> {
    using T = Example;
    static constexpr auto value =
        object("name", &T::name, "new", &T::fresh, "changes", &T::changes, "refused", &T::refused, "may", &T::may, "settings",
               &T::settings, "gains", &T::gains, "both", &T::both, "proposals",
               &T::proposals, "owner", &T::owner, "offered", &T::offered, "keys", &T::keys, "says", glz::skip{});
};

int main() {
    std::ifstream     file(HAWK_FLEETS, std::ios::binary);
    const std::string json{std::istreambuf_iterator<char>(file), std::istreambuf_iterator<char>()};
    Examples          examples;
    if (const auto error = glz::read_json(examples, json)) {
        std::printf("FAILED to read %s: %s\n", HAWK_FLEETS, glz::format_error(error, json).c_str());
        return 1;
    }
    int failures = 0;
    for (const auto& example : examples.cases) {
        if (const auto wrong = problem(examples.base, example); !wrong.empty()) {
            std::printf("FAILED %s: %s\n", example.name.c_str(), wrong.c_str());
            ++failures;
        }
    }
    std::printf("%zu examples, %d failed\n", examples.cases.size(), failures);
    return failures == 0 && !examples.cases.empty() ? 0 : 1;
}
