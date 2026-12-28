#include "alerts.hpp"

#include <algorithm>
#include <format>
#include <glaze/glaze.hpp>
#include <utility>

namespace hawk::service {

namespace {

constexpr std::size_t   kLogged = 100;
constexpr std::size_t   kWaiting = 20;  // kept while the relay can't be reached; the oldest go first
constexpr std::size_t   kMostWays = 8;
constexpr std::uint64_t kClearAfterMs = 10'000;

struct RuleKind {
    std::string_view        name;
    AlertRule AlertRules::* rule;
    double                  least;
    double                  most;
};

constexpr std::array<RuleKind, 4> kKinds{{
    {.name = "cpu", .rule = &AlertRules::cpu, .least = 1, .most = 100},
    {.name = "memory", .rule = &AlertRules::memory, .least = 1, .most = 100},
    {.name = "disk", .rule = &AlertRules::disk, .least = 1, .most = 99},
    {.name = "temperature", .rule = &AlertRules::temperature, .least = 20, .most = 130},
}};

struct Wanted {
    AlertRules rules;
};

constexpr glz::opts kLenient{.error_on_unknown_keys = false};

bool could_be_ways(const std::vector<std::string>& ways) {
    return ways.size() <= kMostWays && std::ranges::all_of(ways, [](const std::string& way) {
               return !way.empty() && way.size() <= 64 &&
                      std::ranges::all_of(way, [](char letter) { return letter > ' ' && letter < 0x7f; });
           });
}

bool make_sense(const AlertRules& rules) {
    return could_be_ways(rules.discreet) && std::ranges::all_of(kKinds, [&](const RuleKind& kind) {
               const auto& rule = rules.*kind.rule;
               return rule.limit >= kind.least && rule.limit <= kind.most && rule.seconds <= 3600 &&
                      could_be_ways(rule.tell);
           });
}

struct Judged {
    bool        beyond = false;
    bool        back = false;  // well back from the limit: just under it isn't over yet
    std::string fired;
    std::string cleared;
};

// Empty if there's no such reading.
std::optional<Judged> judge(std::string_view kind, double limit, const AlertReading& reading) {
    // A limit near either end would have it end where no reading can go.
    const auto within = [](double percent) { return std::clamp(percent, 0.0, 100.0); };
    if (kind == "cpu") {
        return Judged{.beyond = reading.cpu > limit,
                      .back = reading.cpu <= within(limit - 10),
                      .fired = std::format("CPU over {}% (now {:.0f}%)", limit, reading.cpu),
                      .cleared = std::format("CPU back under {}%", limit)};
    }
    if (kind == "memory") {
        return Judged{.beyond = reading.memory > limit,
                      .back = reading.memory <= within(limit - 5),
                      .fired = std::format("Memory over {}% (now {:.0f}%)", limit, reading.memory),
                      .cleared = std::format("Memory back under {}%", limit)};
    }
    if (kind == "disk" && reading.disk.has_value()) {
        const auto& [name, free] = *reading.disk;
        return Judged{.beyond = free < limit,
                      .back = free >= within(limit + 2),
                      .fired = std::format("{} has {:.0f}% free (under {}%)", name, free, limit),
                      .cleared = std::format("Every drive has {}% free again", limit)};
    }
    if (kind == "temperature" && reading.temperature.has_value()) {
        return Judged{.beyond = *reading.temperature > limit,
                      .back = *reading.temperature <= limit - 5,
                      .fired = std::format("{:.0f} °C, over {} °C", *reading.temperature, limit),
                      .cleared = std::format("Temperature back under {} °C", limit)};
    }
    return std::nullopt;
}

}  // namespace

Alerts::Alerts(const std::string& kept, std::function<void(const std::string&)> save) : save_(std::move(save)) {
    if (!kept.empty() && (glz::read<kLenient>(kept_, kept) || !make_sense(kept_.rules))) {
        kept_ = {};
    }
}

std::optional<std::string> Alerts::set(const std::string& json) {
    Wanted wanted;
    if (glz::read<kLenient>(wanted, json)) {
        return "unreadable alerts";
    }
    if (!make_sense(wanted.rules)) {
        return "these alerts make no sense to this machine";
    }
    for (const auto& kind : kKinds) {
        if (!(wanted.rules.*kind.rule).enabled) {
            std::erase(kept_.active, kind.name);
        }
    }
    kept_.rules = std::move(wanted.rules);
    save();
    return std::nullopt;
}

std::string Alerts::shown() const {
    return glz::write_json(glz::obj{"rules", kept_.rules, "log", kept_.log, "active", kept_.active}).value_or("{}");
}

void Alerts::look(const AlertReading& reading, std::uint64_t clock, std::int64_t now) {
    bool news = false;
    for (std::size_t at = 0; at < kKinds.size(); ++at) {
        const auto& kind = kKinds[at];
        const auto& rule = kept_.rules.*kind.rule;
        auto        judged = rule.enabled ? judge(kind.name, rule.limit, reading) : std::nullopt;
        const bool  active = std::ranges::find(kept_.active, kind.name) != kept_.active.end();
        if (!judged.has_value() || !(active ? judged->back : judged->beyond)) {
            since_[at].reset();
            continue;
        }
        if (!since_[at].has_value()) {
            since_[at] = clock;
        }
        if (clock - *since_[at] < (active ? kClearAfterMs : std::uint64_t{rule.seconds} * 1000)) {
            continue;
        }
        since_[at].reset();
        turned(kind.name, rule, !active, std::move(active ? judged->cleared : judged->fired), now);
        news = true;
    }
    if (news) {
        save();
    }
}

void Alerts::turned(std::string_view kind, const AlertRule& rule, bool fired, std::string message, std::int64_t now) {
    std::erase(kept_.active, kind);
    if (fired) {
        kept_.active.emplace_back(kind);
    }
    if (!rule.tell.empty() && (fired || kept_.rules.over)) {
        AlertNotice notice{.t = now, .over = !fired};
        for (const auto& way : rule.tell) {
            const bool discreet = std::ranges::find(kept_.rules.discreet, way) != kept_.rules.discreet.end();
            notice.ways.push_back({.id = way, .text = discreet ? std::nullopt : std::optional(message)});
        }
        kept_.waiting.push_back(std::move(notice));
        while (kept_.waiting.size() > kWaiting) {
            kept_.waiting.pop_front();
        }
    }
    kept_.log.push_front({.t = now, .kind = std::string(kind), .fired = fired, .message = std::move(message)});
    if (kept_.log.size() > kLogged) {
        kept_.log.resize(kLogged);
    }
}

std::optional<std::string> Alerts::waiting() const {
    if (kept_.waiting.empty()) {
        return std::nullopt;
    }
    auto json = glz::write_json(kept_.waiting.front());
    return json.has_value() ? std::optional(std::move(*json)) : std::nullopt;
}

void Alerts::told() {
    if (!kept_.waiting.empty()) {
        kept_.waiting.pop_front();
        save();
    }
}

void Alerts::forget() {
    kept_ = {};
    since_ = {};
    save();
}

void Alerts::save() const {
    if (auto json = glz::write_json(kept_); json.has_value()) {
        save_(*json);
    }
}

}  // namespace hawk::service
