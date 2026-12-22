//! Dates for `{{$datetime}}` and the history, without a time zone
//! database: UTC, or an offset the caller knows.

/// Year, month, day, hour, minute, second of a Unix time.
pub fn civil(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let s = secs.rem_euclid(86_400) as u32;
    // Howard Hinnant's civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, s / 3600, s / 60 % 60, s % 60)
}

/// Unix time of a day at midnight.
fn days(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `millis` moved by `n` units: `ms`, `s`, `m`, `h`, `d`, `w`, `M`
/// (months), `y`.
pub fn shift(millis: i64, n: i64, unit: &str) -> Option<i64> {
    let by = match unit {
        "ms" => 1,
        "s" => 1000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        "w" => 604_800_000,
        "M" | "y" => {
            let secs = millis.div_euclid(1000);
            let (y, m, d, ..) = civil(secs);
            let months = n.checked_mul(if unit == "y" { 12 } else { 1 })?;
            let total = y
                .checked_mul(12)?
                .checked_add(i64::from(m) - 1)?
                .checked_add(months)?;
            let (y, m) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
            if !(-9999..=9999).contains(&y) {
                return None;
            }
            let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
            let last = match m {
                2 if leap => 29,
                2 => 28,
                4 | 6 | 9 | 11 => 30,
                _ => 31,
            };
            return Some(days(y, m, d.min(last)) * 86_400_000 + millis.rem_euclid(86_400_000));
        }
        _ => return None,
    };
    millis
        .checked_add(n.checked_mul(by)?)
        .filter(|t| t.abs() < 253_402_300_800_000)
}

/// A date as `iso8601`, `rfc1123`, or a pattern of day.js (`YYYY-MM-DD
/// HH:mm:ss.SSS Z`), in a zone `offset` seconds from UTC.
pub fn format(millis: i64, offset: i64, pattern: &str) -> String {
    let secs = millis.div_euclid(1000) + offset;
    let ms = millis.rem_euclid(1000);
    let (y, mo, d, h, mi, s) = civil(secs);
    let zone = |colon: &str| {
        let a = offset.abs() / 60;
        let sign = if offset < 0 { '-' } else { '+' };
        format!("{sign}{:02}{colon}{:02}", a / 60, a % 60)
    };
    let day = DAYS[(secs.div_euclid(86_400) + 4).rem_euclid(7) as usize];
    let month = MONTHS[mo as usize - 1];
    match pattern {
        "iso8601" => {
            let z = if offset == 0 { "Z".into() } else { zone(":") };
            return format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{ms:03}{z}");
        }
        "rfc1123" => {
            let z = if offset == 0 { "GMT".into() } else { zone("") };
            return format!("{day}, {d:02} {month} {y:04} {h:02}:{mi:02}:{s:02} {z}");
        }
        _ => {}
    }
    let tokens: [(&str, String); 18] = [
        ("YYYY", format!("{y:04}")),
        ("YY", format!("{:02}", y.rem_euclid(100))),
        ("MMM", month.to_string()),
        ("MM", format!("{mo:02}")),
        ("M", mo.to_string()),
        ("ddd", day.to_string()),
        ("DD", format!("{d:02}")),
        ("D", d.to_string()),
        ("HH", format!("{h:02}")),
        ("H", h.to_string()),
        ("mm", format!("{mi:02}")),
        ("m", mi.to_string()),
        ("ss", format!("{s:02}")),
        ("SSS", format!("{ms:03}")),
        ("s", s.to_string()),
        ("ZZ", zone("")),
        ("Z", zone(":")),
        ("A", if h < 12 { "AM" } else { "PM" }.to_string()),
    ];
    let mut out = String::new();
    let mut rest = pattern;
    'next: while let Some(c) = rest.chars().next() {
        // [text] is kept as it is
        if let Some((text, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            out.push_str(text);
            rest = after;
            continue;
        }
        for (t, v) in &tokens {
            if let Some(after) = rest.strip_prefix(t) {
                out.push_str(v);
                rest = after;
                continue 'next;
            }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        let t = 1_709_210_096_007; // 2024-02-29T12:34:56.007Z
        assert_eq!(format(t, 0, "iso8601"), "2024-02-29T12:34:56.007Z");
        assert_eq!(format(t, 0, "rfc1123"), "Thu, 29 Feb 2024 12:34:56 GMT");
        assert_eq!(
            format(t, -5400, "YYYY/M/D [at] HH:mm Z"),
            "2024/2/29 at 11:04 -01:30"
        );
        assert_eq!(
            format(shift(t, 1, "y").unwrap(), 0, "YYYY-MM-DD"),
            "2025-02-28"
        );
        assert_eq!(
            format(shift(t, -2, "M").unwrap(), 0, "YYYY-MM-DD"),
            "2023-12-29"
        );
        assert_eq!(shift(t, 1, "s"), Some(t + 1000));
        assert_eq!(shift(t, i64::MAX, "w"), None);
        assert_eq!(shift(t, i64::MAX, "y"), None);
        assert_eq!(shift(t, 1, "x"), None);
        assert_eq!(format(-1, 0, "iso8601"), "1969-12-31T23:59:59.999Z");
    }
}
