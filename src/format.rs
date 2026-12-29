use chrono::DateTime;

use crate::model::{GIB, MIB};

const DAY: i64 = 86_400;

/// A modification time as `ls -l` writes it, in the local time `utc_offset` seconds from UTC:
/// `Dec 29 13:32` within the last 12 months, `Oct 11  2025` when older or in the future, and
/// empty for 0, which means unknown.
pub fn modified(at: i64, now: i64, utc_offset: i32) -> String {
    if at == 0 {
        return String::new();
    }
    let recent = (0..365 * DAY).contains(&(now - at)) || (0..DAY).contains(&(at - now));
    local(
        at,
        utc_offset,
        if recent { "%b %e %H:%M" } else { "%b %e  %Y" },
    )
}

/// A timestamp as `Dec 29 13:32:10` in the local time `utc_offset` seconds from UTC.
pub fn local_time(at: i64, utc_offset: i32) -> String {
    local(at, utc_offset, "%b %e %H:%M:%S")
}

/// A day as `Dec 29` in the local time `utc_offset` seconds from UTC.
pub fn local_day(at: i64, utc_offset: i32) -> String {
    local(at, utc_offset, "%b %e")
}

fn local(at: i64, utc_offset: i32, pattern: &str) -> String {
    DateTime::from_timestamp(at.saturating_add(i64::from(utc_offset)), 0)
        .map_or_else(String::new, |t| t.naive_utc().format(pattern).to_string())
}

/// MiB below 1 GiB, GiB above.
pub fn size(bytes: u64) -> String {
    if bytes >= GIB {
        format!("{:.2} GiB", bytes as f64 / GIB as f64)
    } else {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    }
}

/// A size change with an explicit `+` or `-`, so growth reads without colour.
pub fn delta(bytes: i64) -> String {
    let sign = if bytes < 0 { '-' } else { '+' };
    match bytes.unsigned_abs() {
        0 => "0".to_owned(),
        abs if abs < MIB / 10 => format!("{sign}<0.1 MiB"),
        abs => format!("{sign}{}", size(abs)),
    }
}

/// A rounded duration such as `45s`, `12m`, `3h 5m` or `2d 4h`.
pub fn age(secs: i64) -> String {
    let secs = secs.max(0);
    let (d, h, m) = (secs / 86_400, secs / 3_600 % 24, secs / 60 % 60);
    match () {
        _ if d > 0 && h > 0 => format!("{d}d {h}h"),
        _ if d > 0 => format!("{d}d"),
        _ if h > 0 && m > 0 => format!("{h}h {m}m"),
        _ if h > 0 => format!("{h}h"),
        _ if m > 0 => format!("{m}m"),
        _ => format!("{secs}s"),
    }
}

/// Parses `30m`, `6h`, `1d`, `7d`, `2w` or `90s` into seconds.
pub fn parse_duration(text: &str) -> Result<i64, String> {
    let text = text.trim();
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: i64 = number
        .parse()
        .map_err(|_| format!("expected a number and a unit, such as 6h or 7d, not {text:?}"))?;
    let unit = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3_600,
        "d" => 86_400,
        "w" => 7 * 86_400,
        _ => return Err(format!("unknown unit in {text:?}; use s, m, h, d or w")),
    };
    number
        .checked_mul(unit)
        .ok_or_else(|| format!("{text:?} is too long"))
}
