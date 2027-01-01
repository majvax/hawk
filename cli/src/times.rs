//! When something starts and ends, as it's typed and shown: in this
//! computer's time zone.

use jiff::Timestamp;
use jiff::civil::{DateTime, Time};
use jiff::tz::TimeZone;

const HOUR: i64 = 3600;
const TYPED: &str = "%Y-%m-%d %H:%M";

/// "30m", "2h", "3d", "1w", in seconds.
pub fn duration(text: &str) -> Result<i64, String> {
    let text = text.trim();
    let units = [('m', 60), ('h', HOUR), ('d', 24 * HOUR), ('w', 7 * 24 * HOUR)];
    let read = units.iter().find_map(|(unit, seconds)| text.strip_suffix(*unit)?.parse::<u32>().ok().map(|count| i64::from(count) * seconds));
    read.filter(|seconds| *seconds > 0).ok_or_else(|| format!("{text} isn't a duration: type one like 30m, 2h, 3d or 1w"))
}

/// What's typed after `--from`, `--for` and `--until`, in unix seconds.
pub fn read(from: Option<&str>, lasts: Option<&str>, until: Option<&str>, now: i64) -> Result<(Option<i64>, Option<i64>), String> {
    let from = from.map(|from| at(from, now)).transpose()?;
    let until = match lasts {
        Some(lasts) => Some(from.unwrap_or(now) + duration(lasts)?),
        None => until.map(|until| at(until, now)).transpose()?,
    };
    Ok((from, until))
}

/// "18:00" is the next one there is.
pub fn at(text: &str, now: i64) -> Result<i64, String> {
    at_in(text, now, &TimeZone::system())
}

fn at_in(text: &str, now: i64, zone: &TimeZone) -> Result<i64, String> {
    let text = text.trim();
    let seconds = |local: DateTime| local.to_zoned(zone.clone()).ok().map(|there| there.timestamp().as_second());
    let today = || Some(Timestamp::from_second(now).ok()?.to_zoned(zone.clone()).date());
    let next = |time: Time| {
        let today = today()?;
        seconds(today.to_datetime(time)).filter(|at| *at > now).or_else(|| seconds(today.tomorrow().ok()?.to_datetime(time)))
    };
    let read = match DateTime::strptime(TYPED, text) {
        Ok(whole) => seconds(whole),
        Err(_) => Time::strptime("%H:%M", text).ok().and_then(next),
    };
    read.ok_or_else(|| format!("{text} isn't a time: type one like 18:00 or 2027-03-01 18:00"))
}

/// As it's typed; without the day if that's today.
pub fn shown(at: i64, now: i64) -> String {
    shown_in(at, now, &TimeZone::system())
}

fn shown_in(at: i64, now: i64, zone: &TimeZone) -> String {
    let there = |at| Timestamp::from_second(at).map(|at| at.to_zoned(zone.clone()));
    match (there(at), there(now)) {
        (Ok(at), Ok(now)) if at.date() == now.date() => at.strftime("%H:%M").to_string(),
        (Ok(at), _) => at.strftime(TYPED).to_string(),
        _ => at.to_string(),
    }
}

/// "from 09:00, until 11:00, one visit".
pub fn limits(from: Option<i64>, until: Option<i64>, once: bool, now: i64) -> String {
    let from = from.filter(|from| *from > now).map(|from| format!("from {}", shown(from, now)));
    let until = until.map(|until| format!("until {}", shown(until, now)));
    let all: Vec<_> = [from, until, once.then(|| "one visit".into())].into_iter().flatten().collect();
    if all.is_empty() { "until revoked".into() } else { all.join(", ") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(["30m", "2h", "3d", " 1w "].map(duration), [Ok(1800), Ok(7200), Ok(259_200), Ok(604_800)]);
        for bad in ["", "2", "h", "0h", "-1h", "2 hours", "99999999999h"] {
            assert!(duration(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn times_there() {
        let zone = TimeZone::fixed(jiff::tz::offset(2));
        // 2027-01-01 12:00 there.
        let now = 1_798_797_600;
        let read = |text| at_in(text, now, &zone);
        assert_eq!(read("18:00"), Ok(now + 6 * HOUR));
        assert_eq!(read("09:30"), Ok(now + 24 * HOUR - 5 * HOUR / 2));
        assert_eq!(read("2027-01-03 12:00"), Ok(now + 48 * HOUR));
        for bad in ["", "25:00", "2027-02-30 10:00", "tomorrow"] {
            assert!(read(bad).is_err(), "{bad}");
        }
        assert_eq!(shown_in(now + 6 * HOUR, now, &zone), "18:00");
        assert_eq!(shown_in(now + 48 * HOUR, now, &zone), "2027-01-03 12:00");
    }

    #[test]
    fn limits_in_words() {
        assert_eq!(limits(None, None, false, 0), "until revoked");
        assert_eq!(limits(Some(5), None, true, 10), "one visit");
        assert!(limits(Some(20 * HOUR), Some(100 * HOUR), true, 0).starts_with("from "));
    }
}
