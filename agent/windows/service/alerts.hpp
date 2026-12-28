#pragma once

#include <array>
#include <cstdint>
#include <deque>
#include <functional>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

// What's worth telling the owner about while nobody looks: the machine holds
// its own numbers against its owner's rules, writes down what happens, and
// has the relay tell those it should. The same as agent/linux/src/alerts.rs, word
// for word in what's sent and shown: change them together.
//
// What's told says what happened, so the relay reads it, and whoever carries
// it on; the owner can have any of their ways say no more than that there's
// something. The log is only read end-to-end encrypted.
//
// Nothing here is Windows' own, so it's tried anywhere: tests/alerts.cpp.
namespace hawk::service {

// When to say something, and by which of the owner's ways, which the relay
// keeps: here they're only names.
struct AlertRule {
    bool                     enabled = false;
    double                   limit = 90;  // percent in use, percent free for a disk, or °C
    std::uint32_t            seconds = 0;
    std::vector<std::string> tell;
};

struct AlertRules {
    AlertRule                cpu{.limit = 90, .seconds = 60};
    AlertRule                memory{.limit = 90, .seconds = 10};
    AlertRule                disk{.limit = 10};
    AlertRule                temperature{.limit = 90, .seconds = 10};
    std::vector<std::string> discreet;     // the ways that aren't told what happened
    bool                     over = true;  // whether they're told when it's over too
};

struct AlertEntry {
    std::int64_t t = 0;  // unix milliseconds
    std::string  kind;
    bool         fired = false;  // or it's over
    std::string  message;
};

struct AlertWay {
    std::string                id;
    std::optional<std::string> text;  // what happened, unless this way isn't told
};

// What the relay is asked to pass on, as it's sent.
struct AlertNotice {
    std::string           type = "alert";
    std::int64_t          t = 0;  // unix milliseconds: it may have waited
    bool                  over = false;
    std::vector<AlertWay> ways;
};

// What the rules look at. Empty where the machine can't tell.
struct AlertReading {
    double                                       cpu = 0;
    double                                       memory = 0;
    std::optional<std::pair<std::string, double>> disk;  // the fullest drive, and how much of it is free
    std::optional<double>                        temperature;
};

// Not thread-safe.
class Alerts {
public:
    // `kept` is what `save` was last given, or empty. `save` gets all of it
    // each time something changes.
    Alerts(const std::string& kept, std::function<void(const std::string&)> save);

    // The owner's rules, as {"rules": {...}}. Says why if they're refused.
    [[nodiscard]] std::optional<std::string> set(const std::string& json);

    // What a viewer is shown, as JSON: {rules, log, active}.
    [[nodiscard]] std::string shown() const;

    // Holds a reading against the rules. `clock` only goes forward, in
    // milliseconds; `now` is the time to write down.
    void look(const AlertReading& reading, std::uint64_t clock, std::int64_t now);

    // The oldest notice the relay hasn't had, as JSON; told() once it has.
    [[nodiscard]] std::optional<std::string> waiting() const;
    void told();

    // For a new owner.
    void forget();

    // All of it, as it's saved.
    struct Kept {
        AlertRules               rules;
        std::deque<AlertEntry>   log;     // newest first
        std::vector<std::string> active;  // a full disk isn't news again after every restart
        std::deque<AlertNotice>  waiting;
    };

private:
    void turned(std::string_view kind, const AlertRule& rule, bool fired, std::string message, std::int64_t now);
    void save() const;

    Kept                                       kept_;
    std::function<void(const std::string&)>    save_;
    std::array<std::optional<std::uint64_t>, 4> since_;  // how long each rule has been on its way in or out
};

}  // namespace hawk::service
