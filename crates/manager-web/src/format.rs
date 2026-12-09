//! Display helpers (pure: tested natively).

/// A count with thin-space thousands separators (`1 234 567`).
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 * 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(c);
    }
    out
}

/// A probability (0 to 1) as a percentage with one decimal.
pub fn percent(p: f64) -> String {
    format!("{:.1}\u{202f}%", p * 100.0)
}

/// A Unix time as `YYYY-MM-DD HH:MM` (UTC).
pub fn datetime(ts: i64) -> String {
    let days = ts.div_euclid(86_400);
    let secs = ts.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        secs / 3600,
        secs % 3600 / 60
    )
}

/// How far `ts` is from `now`, in words (`in 12 min`, `3 h ago`).
pub fn relative(ts: i64, now: i64) -> String {
    let d = ts - now;
    let a = d.unsigned_abs();
    let span = if a < 60 {
        format!("{a} s")
    } else if a < 3600 {
        format!("{} min", a / 60)
    } else if a < 86_400 {
        format!("{} h", a / 3600)
    } else {
        format!("{} d", a / 86_400)
    };
    if d >= 0 {
        format!("in {span}")
    } else {
        format!("{span} ago")
    }
}

/// A snake-case code as words (`battle_royale` → `battle royale`).
pub fn words(code: &str) -> String {
    code.replace('_', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_234_567), "1\u{202f}234\u{202f}567");
        assert_eq!(percent(0.25), "25.0\u{202f}%");
        assert_eq!(datetime(0), "1970-01-01 00:00");
        assert_eq!(datetime(1_800_000_000), "2027-01-15 08:00");
        assert_eq!(datetime(951_782_400), "2000-02-29 00:00");
        assert_eq!(relative(160, 100), "in 1 min");
        assert_eq!(relative(100, 100 + 7200), "2 h ago");
        assert_eq!(words("battle_royale"), "battle royale");
    }
}
