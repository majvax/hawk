#pragma once

#include <windows.h>

#include <algorithm>
#include <chrono>
#include <cstdint>
#include <format>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

// When a scheduled script is due (docs/roadmap/023), by this PC's own clock
// and time zone.
//
// agent/linux/src/schedule.rs does the same, down to the examples in the tests:
// change them together.
//
// A turn is named by what a clock on the wall says then, and each is taken
// once: in the night the clocks go back, one within the repeated hour comes
// the first time only, and in the night they go forward, one within the
// missing hour comes an hour later.
namespace hawk::service::schedule {

// What a clock on the wall says, in minutes since 1970 began there.
using Wall = std::chrono::local_time<std::chrono::minutes>;

// Later than this, it was missed.
inline constexpr std::int64_t kFresh = 5LL * 60 * 1000;
// How far back a missed one is looked for: more than a month, for those that
// come once in one.
inline constexpr std::chrono::days kLookBack{40};

// Those of the fields that `every` needs; the others are left alone.
struct When {
    std::string               every;      // "hours", "days" or "month"
    std::uint32_t             hours = 1;  // "hours": how many apart, counted from midnight
    std::vector<std::uint32_t> days;      // "days": which of the week, Monday being 1
    // "month": which day, or the last in a month that doesn't have it.
    std::uint32_t day = 1;
    std::uint32_t hour = 0;
    std::uint32_t minute = 0;
};

[[nodiscard]] inline bool is_valid(const When& when) {
    if (when.hour >= 24 || when.minute >= 60) {
        return false;
    }
    if (when.every == "hours") {
        return when.hours >= 1 && when.hours <= 12 && 24 % when.hours == 0;
    }
    if (when.every == "days") {
        return !when.days.empty() && when.days.size() <= 7 &&
               std::ranges::all_of(when.days, [](std::uint32_t day) { return day >= 1 && day <= 7; });
    }
    return when.every == "month" && when.day >= 1 && when.day <= 31;
}

[[nodiscard]] inline bool is_on(const When& when, std::chrono::local_days date) {
    if (when.every == "days") {
        return std::ranges::contains(when.days, std::chrono::weekday(date).iso_encoding());
    }
    if (when.every == "month") {
        const std::chrono::year_month_day      day(date);
        const std::chrono::year_month_day_last last(day.year(), std::chrono::month_day_last(day.month()));
        return static_cast<unsigned>(day.day()) == std::min(when.day, static_cast<unsigned>(last.day()));
    }
    return true;
}

// The first turn after `then`, on the wall. For one that is_valid.
[[nodiscard]] inline std::optional<Wall> after(const When& when, Wall then) {
    const auto today = std::chrono::floor<std::chrono::days>(then);
    for (auto date = today; date <= today + kLookBack; date += std::chrono::days(1)) {
        if (!is_on(when, date)) {
            continue;
        }
        const bool by_hours = when.every == "hours";
        for (std::uint32_t hour = by_hours ? 0 : when.hour; hour < 24; hour += when.hours) {
            const Wall turn = date + std::chrono::hours(hour) + std::chrono::minutes(when.minute);
            if (turn > then) {
                return turn;
            }
            if (!by_hours) {
                break;
            }
        }
    }
    return std::nullopt;
}

// --- The time zone -----------------------------------------------------------

// None is the PC's own, as it is now.
using Zone = const DYNAMIC_TIME_ZONE_INFORMATION*;

// To the minute; `now` in unix milliseconds.
[[nodiscard]] inline Wall wall(std::int64_t now, Zone zone = nullptr) {
    using namespace std::chrono;
    const sys_time<minutes> utc = floor<minutes>(sys_time<milliseconds>(milliseconds(now)));
    const auto              date = floor<days>(utc);
    const year_month_day    day(date);
    const hh_mm_ss          time(utc - date);
    const SYSTEMTIME        from{.wYear = static_cast<WORD>(static_cast<int>(day.year())),
                                 .wMonth = static_cast<WORD>(static_cast<unsigned>(day.month())),
                                 .wDayOfWeek = 0,
                                 .wDay = static_cast<WORD>(static_cast<unsigned>(day.day())),
                                 .wHour = static_cast<WORD>(time.hours().count()),
                                 .wMinute = static_cast<WORD>(time.minutes().count()),
                                 .wSecond = 0,
                                 .wMilliseconds = 0};
    SYSTEMTIME here{};
    if (SystemTimeToTzSpecificLocalTimeEx(zone, &from, &here) == FALSE) {
        return Wall(utc.time_since_epoch());
    }
    return local_days(year(here.wYear) / month(here.wMonth) / std::chrono::day(here.wDay)) + hours(here.wHour) +
           minutes(here.wMinute);
}

// Unix milliseconds. Found with wall() alone: what Windows makes of a time
// that comes twice, or never, isn't written down.
[[nodiscard]] inline std::int64_t instant(Wall turn, Zone zone = nullptr) {
    using namespace std::chrono;
    const auto as_utc = duration_cast<milliseconds>(turn.time_since_epoch()).count();
    const auto ahead = [&](std::int64_t at) {
        return duration_cast<milliseconds>(wall(at, zone).time_since_epoch()).count() - at;
    };
    constexpr std::int64_t kDay = 24LL * 60 * 60 * 1000;
    // How far ahead the wall is on either side of it, a day away: if they
    // differ, the clocks change nearby. The earlier rule is tried first, so of
    // two it's the first; and if neither fits, there's none, and the earlier
    // rule puts it as much later as the clocks skip.
    const std::int64_t before = as_utc - ahead(as_utc - kDay);
    const std::int64_t later = as_utc - ahead(as_utc + kDay);
    return wall(before, zone) != turn && wall(later, zone) == turn ? later : before;
}

// When the first turn after `taken` comes.
[[nodiscard]] inline std::optional<std::int64_t> next(const When& when, Wall taken, Zone zone = nullptr) {
    const auto turn = after(when, taken);
    return turn.has_value() ? std::optional(instant(*turn, zone)) : std::nullopt;
}

struct Turn {
    Wall at;
    bool missed = false;
};

// The latest turn that has come since `taken`. Those before it, if there are
// any, are gone.
[[nodiscard]] inline std::optional<Turn> due(const When& when, Wall taken, std::int64_t now, Zone zone = nullptr) {
    Wall                turn = std::max<Wall>(taken, wall(now, zone) - kLookBack);
    std::optional<Turn> latest;
    for (auto next = after(when, turn); next.has_value(); next = after(when, turn)) {
        const auto at = instant(*next, zone);
        if (at > now) {
            break;
        }
        latest = Turn{.at = *next, .missed = now - at > kFresh};
        turn = *next;
    }
    return latest;
}

// The same on every machine that has the schedule, so that what they said is
// shown together.
[[nodiscard]] inline std::string run_id(std::string_view schedule, Wall turn) {
    const auto                        date = std::chrono::floor<std::chrono::days>(turn);
    const std::chrono::year_month_day day(date);
    const std::chrono::hh_mm_ss       time(turn - date);
    return std::format("{}-{:04}{:02}{:02}{:02}{:02}", schedule, static_cast<int>(day.year()),
                       static_cast<unsigned>(day.month()), static_cast<unsigned>(day.day()), time.hours().count(),
                       time.minutes().count());
}

}  // namespace hawk::service::schedule
