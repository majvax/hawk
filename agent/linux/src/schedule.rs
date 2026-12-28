//! When a scheduled script is due (docs/roadmap/023), by this computer's own
//! clock and time zone.
//!
//! agent/windows/service/schedule.hpp does the same, down to the examples in the
//! tests: change them together.
//!
//! A turn is named by what a clock on the wall says then, and each is taken
//! once: in the night the clocks go back, one within the repeated hour comes
//! the first time only, and in the night they go forward, one within the
//! missing hour comes an hour later.

use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use serde::{Deserialize, Serialize};

/// Later than this, it was missed.
const FRESH: i64 = 5 * 60 * 1000;
/// How far back a missed one is looked for: more than a month, for those that
/// come once in one.
const LOOK_BACK: i64 = 40;

/// Those of the fields that `every` needs; the others are left alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct When {
    /// `hours`, `days` or `month`.
    pub every: String,
    /// `hours`: how many apart, counted from midnight.
    pub hours: i8,
    /// `days`: which of the week, Monday being 1.
    pub days: Vec<i8>,
    /// `month`: which day, or the last in a month that doesn't have it.
    pub day: i8,
    pub hour: i8,
    pub minute: i8,
}

impl Default for When {
    fn default() -> Self {
        Self { every: String::new(), hours: 1, days: Vec::new(), day: 1, hour: 0, minute: 0 }
    }
}

impl When {
    pub fn is_valid(&self) -> bool {
        (0..24).contains(&self.hour)
            && (0..60).contains(&self.minute)
            && match self.every.as_str() {
                "hours" => [1, 2, 3, 4, 6, 8, 12].contains(&self.hours),
                "days" => {
                    (1..=7).contains(&self.days.len()) && self.days.iter().all(|day| (1..=7).contains(day))
                }
                "month" => (1..=31).contains(&self.day),
                _ => false,
            }
    }

    fn is_on(&self, date: Date) -> bool {
        match self.every.as_str() {
            "days" => self.days.contains(&date.weekday().to_monday_one_offset()),
            "month" => date.day() == self.day.min(date.days_in_month()),
            _ => true,
        }
    }

    /// The first turn after `then`, on the wall.
    fn after(&self, then: DateTime) -> Option<DateTime> {
        let mut date = then.date();
        for _ in 0..=LOOK_BACK {
            if self.is_on(date) {
                let hours: Vec<i8> =
                    if self.every == "hours" { (0..24).step_by(usize::try_from(self.hours).ok()?).collect() } else { vec![self.hour] };
                let turns = hours.into_iter().filter_map(|hour| Time::new(hour, self.minute, 0, 0).ok());
                if let Some(turn) = turns.map(|time| date.to_datetime(time)).find(|turn| *turn > then) {
                    return Some(turn);
                }
            }
            date = date.tomorrow().ok()?;
        }
        None
    }
}

/// What a clock on the wall says, to the minute.
pub fn wall(now: i64, zone: &TimeZone) -> DateTime {
    let now = zone.to_datetime(Timestamp::from_millisecond(now).unwrap_or_default());
    now.date().at(now.hour(), now.minute(), 0, 0)
}

/// Unix milliseconds.
fn instant(turn: DateTime, zone: &TimeZone) -> Option<i64> {
    Some(zone.to_ambiguous_timestamp(turn).compatible().ok()?.as_millisecond())
}

/// When the first turn after `taken` comes.
pub fn next(when: &When, taken: DateTime, zone: &TimeZone) -> Option<i64> {
    instant(when.after(taken)?, zone)
}

/// The latest turn that has come since `taken`, and whether it was missed.
/// Those before it, if there are any, are gone.
pub fn due(when: &When, taken: DateTime, now: i64, zone: &TimeZone) -> Option<(DateTime, bool)> {
    let here = wall(now, zone);
    let mut turn = taken.max(here.checked_sub(LOOK_BACK.days()).ok()?);
    let mut latest = None;
    while let Some(next) = when.after(turn) {
        let at = instant(next, zone)?;
        if at > now {
            break;
        }
        latest = Some((next, now - at > FRESH));
        turn = next;
    }
    latest
}

/// The same on every machine that has the schedule, so that what they said is
/// shown together.
pub fn run_id(schedule: &str, turn: DateTime) -> String {
    format!("{schedule}-{}", turn.strftime("%Y%m%d%H%M"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime {
        text.parse().unwrap()
    }

    fn paris() -> TimeZone {
        // By its rules, so that it's there without the system's list of zones.
        TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap()
    }

    fn ms(utc: &str) -> i64 {
        utc.parse::<Timestamp>().unwrap().as_millisecond()
    }

    fn hours(hours: i8, minute: i8) -> When {
        When { every: "hours".into(), hours, minute, ..When::default() }
    }

    fn days(days: &[i8], hour: i8, minute: i8) -> When {
        When { every: "days".into(), days: days.into(), hour, minute, ..When::default() }
    }

    fn month(day: i8, hour: i8, minute: i8) -> When {
        When { every: "month".into(), day, hour, minute, ..When::default() }
    }

    #[test]
    fn the_next_turn_on_the_wall() {
        for (when, then, next) in [
            (hours(1, 30), "2027-01-31T23:30", "2027-02-01T00:30"),
            (hours(6, 15), "2027-01-01T06:14", "2027-01-01T06:15"),
            (hours(6, 15), "2027-01-01T18:15", "2027-01-02T00:15"),
            (days(&[1, 2, 3, 4, 5, 6, 7], 3, 0), "2027-01-01T03:00", "2027-01-02T03:00"),
            // The first of January 2027 is a Friday.
            (days(&[1, 5], 3, 0), "2027-01-01T02:59", "2027-01-01T03:00"),
            (days(&[1, 5], 3, 0), "2027-01-01T03:00", "2027-01-04T03:00"),
            (days(&[5], 3, 0), "2027-01-01T03:00", "2027-01-08T03:00"),
            (month(31, 12, 0), "2027-01-31T12:00", "2027-02-28T12:00"),
            (month(31, 12, 0), "2028-01-31T12:00", "2028-02-29T12:00"),
            (month(1, 0, 0), "2027-12-01T00:00", "2028-01-01T00:00"),
        ] {
            assert_eq!(when.after(at(then)), Some(at(next)), "{when:?} after {then}");
        }
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        assert!(hours(6, 0).is_valid() && days(&[7], 23, 59).is_valid() && month(31, 0, 0).is_valid());
        for wrong in [hours(5, 0), hours(0, 0), hours(1, 60), days(&[], 1, 0), days(&[0], 1, 0), days(&[8], 1, 0)] {
            assert!(!wrong.is_valid(), "{wrong:?}");
        }
        for wrong in [days(&[1], 24, 0), month(0, 1, 0), month(32, 1, 0), When { every: "year".into(), ..month(1, 1, 0) }] {
            assert!(!wrong.is_valid(), "{wrong:?}");
        }
    }

    #[test]
    fn the_clocks_change() {
        let every_night = days(&[1, 2, 3, 4, 5, 6, 7], 2, 30);
        let zone = paris();
        // Forward on 2027-03-28: there's no half past two, so at half past three.
        assert_eq!(next(&every_night, at("2027-03-27T02:30"), &zone), Some(ms("2027-03-28T01:30Z")));
        // Back on 2027-10-31: there are two, and it's the first.
        assert_eq!(next(&every_night, at("2027-10-30T02:30"), &zone), Some(ms("2027-10-31T00:30Z")));
        let turn = at("2027-10-31T02:30");
        assert_eq!(due(&every_night, at("2027-10-30T02:30"), ms("2027-10-31T00:30Z"), &zone), Some((turn, false)));
        assert_eq!(due(&every_night, turn, ms("2027-10-31T01:30Z"), &zone), None);
    }

    #[test]
    fn those_missed_come_down_to_the_last() {
        let when = hours(1, 0);
        let taken = at("2027-01-01T10:00");
        let zone = paris(); // an hour ahead
        assert_eq!(due(&when, taken, ms("2027-01-01T09:59:59Z"), &zone), None);
        assert_eq!(due(&when, taken, ms("2027-01-01T10:00:00Z"), &zone), Some((at("2027-01-01T11:00"), false)));
        assert_eq!(due(&when, taken, ms("2027-01-01T10:06:00Z"), &zone), Some((at("2027-01-01T11:00"), true)));
        assert_eq!(due(&when, taken, ms("2027-01-05T10:30:00Z"), &zone), Some((at("2027-01-05T11:00"), true)));
        // Years later too, without counting them all.
        assert_eq!(due(&when, taken, ms("2037-01-05T10:00:01Z"), &zone), Some((at("2037-01-05T11:00"), false)));
        assert_eq!(run_id("abc", at("2027-01-05T11:00")), "abc-202701051100");
    }
}
