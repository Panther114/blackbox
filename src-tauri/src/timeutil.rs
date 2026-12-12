//! Tiny date helpers so the app needs no date/time dependency.

use std::time::{SystemTime, UNIX_EPOCH};

/// Days since 1970-01-01 to a civil (year, month, day) date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// `2026-10-05T14:33:12.345Z` for a Unix time in milliseconds.
pub fn iso_from_millis(millis: i64) -> String {
    let secs = millis.div_euclid(1000);
    let ms = millis.rem_euclid(1000);
    let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{ms:03}Z", rem / 3600, (rem % 3600) / 60, rem % 60)
}

/// `2026-12-04T23:59:00+08:00`: a Unix time shown in a fixed UTC offset, with the offset written out.
pub fn iso_with_offset(millis: i64, offset_minutes: i64) -> String {
    let local = millis + offset_minutes * 60_000;
    let secs = local.div_euclid(1000);
    let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400);
    let sign = if offset_minutes < 0 { '-' } else { '+' };
    let abs = offset_minutes.abs();
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}{sign}{:02}:{:02}", rem / 3600, (rem % 3600) / 60, rem % 60, abs / 60, abs % 60)
}

/// An HTTP date (`Wed, 21 Oct 2015 07:28:00 GMT`, as in `Last-Modified`) as Unix milliseconds.
pub fn parse_http_date(text: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let parts: Vec<&str> = text.split(|c: char| c == ' ' || c == ',').filter(|p| !p.is_empty()).collect();
    // [weekday] day month year hh:mm:ss GMT
    let start = if parts.first().is_some_and(|p| p.chars().all(|c| c.is_ascii_alphabetic())) { 1 } else { 0 };
    let day: u32 = parts.get(start)?.parse().ok()?;
    let month = MONTHS.iter().position(|m| parts.get(start + 1).is_some_and(|p| p.to_ascii_lowercase().starts_with(m)))? as u32 + 1;
    let year: i64 = parts.get(start + 2)?.parse().ok()?;
    let clock: Vec<i64> = parts.get(start + 3)?.split(':').map(|p| p.parse().ok()).collect::<Option<Vec<i64>>>()?;
    if clock.len() < 2 || !(1..=31).contains(&day) {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = month as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day as i64 - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(((days * 86_400) + clock[0] * 3600 + clock[1] * 60 + clock.get(2).copied().unwrap_or(0)) * 1000)
}

pub fn now_millis() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub fn iso_now() -> String {
    iso_from_millis(now_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_known_instants() {
        assert_eq!(iso_from_millis(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_from_millis(1_767_225_600_000), "2026-01-01T00:00:00.000Z");
        assert_eq!(iso_from_millis(1_709_210_096_789), "2024-02-29T12:34:56.789Z");
        assert_eq!(iso_with_offset(1_796_399_940_000, 480), "2026-12-04T23:59:00+08:00");
        assert_eq!(iso_with_offset(0, -330), "1969-12-31T18:30:00-05:30");
    }

    #[test]
    fn reads_http_dates() {
        assert_eq!(parse_http_date("Wed, 21 Oct 2015 07:28:00 GMT"), Some(1_445_412_480_000));
        assert_eq!(parse_http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(parse_http_date("garbage"), None);
    }
}
