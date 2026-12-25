//! Dates the way a person reads them, in the time zone of this PC.

use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) use fablex_install::parse_utc;
use fablex_install::load_order::days_from_civil;

const DAY: i64 = 86_400;
const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September",
    "October", "November", "December",
];

/// Days since 1970 to year, month and day (Howard Hinnant's `civil_from_days`).
fn civil(days: i64) -> (i64, usize, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month as usize, doy - (153 * mp + 2) / 5 + 1)
}

/// Seconds since 1970 on the clock of this PC, with the daylight saving time of that day.
#[allow(unsafe_code)]
fn to_local(utc: i64) -> i64 {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;

    let (days, rest) = (utc.div_euclid(DAY), utc.rem_euclid(DAY));
    let (year, month, day) = civil(days);
    let Ok(year) = u16::try_from(year) else {
        return utc;
    };
    let from = SYSTEMTIME {
        wYear: year,
        wMonth: month as u16,
        wDay: day as u16,
        wHour: (rest / 3600) as u16,
        wMinute: (rest % 3600 / 60) as u16,
        wSecond: (rest % 60) as u16,
        ..Default::default()
    };
    let mut to = SYSTEMTIME::default();
    // SAFETY: both point to live values of the right type, and no time zone means this PC's.
    if unsafe { SystemTimeToTzSpecificLocalTime(None, &from, &mut to) }.is_err() {
        return utc;
    }
    days_from_civil(to.wYear.into(), to.wMonth.into(), to.wDay.into()) * DAY
        + i64::from(to.wHour) * 3600
        + i64::from(to.wMinute) * 60
        + i64::from(to.wSecond)
}

/// `Today`, `Yesterday` or `December 25, 2026`. Both are local.
fn describe_day(at: i64, now: i64) -> String {
    let (year, month, day) = civil(at.div_euclid(DAY));
    match now.div_euclid(DAY) - at.div_euclid(DAY) {
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        _ => format!("{} {day}, {year}", MONTHS[month - 1]),
    }
}

/// `Today at 4:25 AM`, `Yesterday at 4:25 AM` or `December 25, 2026 at 4:25 AM`. Both are local.
fn describe(at: i64, now: i64) -> String {
    let date = describe_day(at, now);
    let minutes = at.rem_euclid(DAY) / 60;
    let (hour, minute) = (minutes / 60, minutes % 60);
    let half = if hour < 12 { "AM" } else { "PM" };
    let hour = if hour % 12 == 0 { 12 } else { hour % 12 };
    format!("{date} at {hour}:{minute:02} {half}")
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Day and time to the second, apart, for a log. One that can't be read is a time as it is.
pub(crate) fn day_and_time(text: &str) -> (Option<String>, String) {
    let Some(at) = parse_utc(text).map(to_local) else {
        return (None, text.to_owned());
    };
    let hour = at.rem_euclid(DAY) / 3600;
    let half = if hour < 12 { "AM" } else { "PM" };
    let hour = if hour % 12 == 0 { 12 } else { hour % 12 };
    let (minute, second) = (at.rem_euclid(3600) / 60, at.rem_euclid(60));
    let time = format!("{hour}:{minute:02}:{second:02} {half}");
    (Some(describe_day(at, to_local(now()))), time)
}

/// A moment given in seconds since 1970 (UTC), for the player.
pub(crate) fn friendly(utc: i64) -> String {
    describe(to_local(utc), to_local(now()))
}

/// Like [`friendly`] for a written date. One that can't be read is shown as it is.
pub(crate) fn friendly_text(text: &str) -> String {
    parse_utc(text).map_or_else(|| text.to_owned(), friendly)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_read_and_described() {
        let at = parse_utc("2026-12-25T04:25:17Z").unwrap();
        assert_eq!(at, 1_798_172_717);
        assert_eq!(parse_utc("2026-12-25T04-25-17Z-Before-combat.zip"), Some(at));
        assert_eq!(parse_utc("2024-02-29T00:00:00.123Z"), Some(1_709_164_800));
        for bad in ["", "yesterday", "2026-13-01T00:00:00Z", "2026-12-25", "2026-12-25T4:25:17Zé"] {
            assert_eq!(parse_utc(bad), None, "{bad}");
        }
        assert_eq!(describe(at, at), "Today at 4:25 AM");
        assert_eq!(describe(at, at + DAY), "Yesterday at 4:25 AM");
        assert_eq!(describe(at + 12 * 3600, at + 9 * DAY), "December 25, 2026 at 4:25 PM");
        assert_eq!(describe(at - 4 * 3600, at + 9 * DAY), "December 25, 2026 at 12:25 AM");
        let (day, time) = day_and_time("2020-06-15T10:04:12Z");
        assert!(day.is_some_and(|d| d.starts_with("June 1") && d.ends_with(", 2020")));
        assert!(time.contains(":04:12 ") || time.contains(":34:12 ") || time.contains(":49:12 "), "{time}");
        assert_eq!(day_and_time("10:00:01"), (None, "10:00:01".to_owned()));
        // Any zone is a whole number of quarter hours away and at most 14 hours.
        let shift = to_local(at) - at;
        assert!(shift % 900 == 0 && shift.abs() <= 14 * 3600, "{shift}");
    }
}
