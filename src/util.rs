use std::time::{SystemTime, UNIX_EPOCH};

/// FNV-1a 64 as 16 hex digits.
/// shortcut: detects change, not tampering; swap for SHA-256 when real signing is added.
pub fn fnv(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Current UTC time as `YYYY-MM-DD HH:MM`, the log format.
pub fn now_utc() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let (y, m, d) = civil_from_days(secs.div_euclid(86400));
    let rem = secs.rem_euclid(86400);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rem / 3600, rem % 3600 / 60)
}

/// Mask text that looks like a secret: known token prefixes, key=value pairs for secret names, private keys and long unbroken tokens.
pub fn redact(s: &str) -> String {
    const NAMES: [&str; 6] = ["password", "passwd", "secret", "token", "api_key", "apikey"];
    const PREFIX: [&str; 6] = ["sk-", "ghp_", "gho_", "AKIA", "xoxb-", "eyJ"];
    if s.contains("-----BEGIN") {
        return "[redacted: private key]".into();
    }
    let mut out: Vec<String> = vec![];
    let mut mask_next = false;
    for w in s.split(' ') {
        let low = w.to_lowercase();
        let named = NAMES.iter().find(|n| low.starts_with(&format!("{n}=")) || low.starts_with(&format!("--{n}=")));
        let long = w.len() >= 32 && w.chars().all(|c| c.is_ascii_alphanumeric() || "+/=_-.".contains(c)) && w.chars().any(|c| c.is_ascii_digit());
        if mask_next {
            out.push("[redacted]".into());
            mask_next = false;
        } else if let Some(n) = named {
            out.push(format!("{}=[redacted]", &w[..w.find('=').unwrap_or(n.len())]));
        } else if PREFIX.iter().any(|p| w.starts_with(p)) && w.len() >= 12 || long {
            out.push("[redacted]".into());
        } else {
            mask_next = low == "bearer" || low == "--password" || low == "--token";
            out.push(w.to_string());
        }
    }
    out.join(" ")
}

/// `YYYY-MM-DD HH:MM` for minutes since the epoch, the inverse of `minutes`.
pub fn fmt_minutes(m: i64) -> String {
    let (y, mo, d) = civil_from_days(m.div_euclid(1440));
    let rem = m.rem_euclid(1440);
    format!("{y:04}-{mo:02}-{d:02} {:02}:{:02}", rem / 60, rem % 60)
}

/// Minutes since the epoch for `YYYY-MM-DD HH:MM`.
pub fn minutes(s: &str) -> Option<i64> {
    let (date, time) = s.split_once(' ')?;
    let mut d = date.split('-').map(|x| x.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let mut t = time.split(':').map(|x| x.parse::<i64>().ok());
    let (h, min) = (t.next()??, t.next()??);
    Some(days_from_civil(y, m, day) * 1440 + h * 60 + min)
}

pub fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_round_trip() {
        assert_eq!(minutes("1970-01-01 00:00"), Some(0));
        assert_eq!(minutes("2026-12-24 15:00").unwrap() - minutes("2026-12-23 15:00").unwrap(), 1440);
        assert_eq!(civil_from_days(days_from_civil(2026, 12, 24)), (2026, 12, 24));
        assert!(minutes(&now_utc()).is_some());
    }

    #[test]
    fn secrets_are_masked_and_ordinary_text_is_not() {
        assert_eq!(redact("curl -H Authorization: Bearer abc123def https://x"), "curl -H Authorization: Bearer [redacted] https://x");
        assert_eq!(redact("deploy --token=abc ok"), "deploy --token=[redacted] ok");
        assert_eq!(redact("export password=hunter2"), "export password=[redacted]");
        assert_eq!(redact("git push with ghp_abcdefghijklmnop12"), "git push with [redacted]");
        assert_eq!(redact("key 0123456789abcdef0123456789abcdef0123 end"), "key [redacted] end");
        assert_eq!(redact("rm -rf build/ and cargo test --lib"), "rm -rf build/ and cargo test --lib");
        assert_eq!(redact("-----BEGIN RSA PRIVATE KEY-----"), "[redacted: private key]");
    }

    #[test]
    fn json_escapes() {
        assert_eq!(json_str("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
    }
}
