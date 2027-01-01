//! Seconds since the Unix epoch, written as dates.

use alloc::format;
use alloc::string::String;

/// An ISO 8601 UTC timestamp, e.g. `2026-12-13T14:42:00Z`.
pub fn utc(secs: u64) -> String {
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil-from-days, after Howard Hinnant's algorithm.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

/// For people: the date, time and weekday `offset` minutes from UTC, and the
/// name of that zone.
pub fn local(secs: u64, offset: i64) -> (String, String) {
    let secs = secs.saturating_add_signed(offset * 60);
    let time = utc(secs);
    // 1970-01-01 was a Thursday.
    let day = ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"][(secs / 86_400 % 7) as usize];
    let zone = match offset {
        0 => String::from("UTC"),
        o => format!("UTC{}{:02}:{:02}", if o < 0 { '-' } else { '+' }, o.abs() / 60, o.abs() % 60),
    };
    (format!("{} {} {day}", &time[..10], &time[11..16]), zone)
}
