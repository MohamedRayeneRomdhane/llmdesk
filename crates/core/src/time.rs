//! Just enough date handling to avoid a dependency.

use std::time::{Duration, SystemTime};

/// Parses UTC timestamps such as `2026-12-12T23:08:53.009Z` and `2026-12-12 22:50:00.437140+00:00`.
/// Other offsets are refused instead of being read wrongly.
pub fn parse_utc(text: &str) -> Option<SystemTime> {
    let text = text.strip_suffix('Z').or_else(|| text.strip_suffix("+00:00"))?;
    let (date, time) = text.split_once(['T', ' '])?;
    let mut date = date.splitn(3, '-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (date.next()??, date.next()??, date.next()??);
    let (time, fraction) = time.split_once('.').unwrap_or((time, "0"));
    let mut time = time.splitn(3, ':').map(|part| part.parse::<u64>().ok());
    let (hour, minute, second) = (time.next()??, time.next()??, time.next()??);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let days = days_since_1970(year, month, day);
    let seconds = u64::try_from(days).ok()? * 86_400 + hour * 3600 + minute * 60 + second;
    let fraction: f64 = format!("0.{fraction}").parse().ok()?;
    Some(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds) + Duration::from_secs_f64(fraction))
}

/// Days from the beginning of 1970 to a date of the Gregorian calendar.
pub fn days_since_1970(year: i64, month: i64, day: i64) -> i64 {
    // Counting years from March puts the leap day at the end.
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 719_468
}

/// "8s", "3m 20s", "2h 5m", "3d 4h".
pub fn short(duration: Duration) -> String {
    let s = duration.as_secs();
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {}s", s / 60, s % 60),
        3600..86_400 => format!("{}h {}m", s / 3600, s / 60 % 60),
        _ => format!("{}d {}h", s / 86_400, s / 3600 % 24),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn millis(text: &str) -> u128 {
        parse_utc(text).unwrap().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis()
    }

    #[test]
    fn parses_both_spellings() {
        assert_eq!(millis("1970-01-01T00:00:00Z"), 0);
        assert_eq!(millis("2000-02-29T12:00:00Z"), 951_825_600_000);
        assert_eq!(millis("2026-12-13T01:19:29.716Z"), 1_797_124_769_716);
        assert_eq!(millis("2026-12-13 01:19:29.716000+00:00"), 1_797_124_769_716);
    }

    #[test]
    fn refuses_what_it_does_not_understand() {
        for text in ["", "yesterday", "2026-12-13", "2026-12-13T01:19:29+01:00", "2026-13-01T00:00:00Z"] {
            assert_eq!(parse_utc(text), None, "{text}");
        }
    }

    #[test]
    fn durations_are_short() {
        let of = |s| short(Duration::from_secs(s));
        assert_eq!([of(8), of(200), of(7500), of(273_600)], ["8s", "3m 20s", "2h 5m", "3d 4h"]);
    }
}
