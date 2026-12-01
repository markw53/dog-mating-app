//! Ports of the validator.js functions the API relies on (v13.15), with the
//! same default options express-validator used.

use fancy_regex::Regex;
use std::sync::LazyLock;

use super::phone_patterns::MOBILE_PHONE_PATTERNS;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("bad regex {pattern}: {e}"))
}

// ---- isEmail ---------------------------------------------------------------

static EMAIL_USER_UTF8_PART: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)^[a-z0-9!#$%&'*+\-/=?^_`{|}~\x{00A1}-\x{D7FF}\x{F900}-\x{FDCF}\x{FDF0}-\x{FFEF}]+$")
});
static QUOTED_EMAIL_USER_UTF8: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^([\s\x01-\x08\x0b\x0c\x0e-\x1f\x7f\x21\x23-\x5b\x5d-\x7e\x{00A0}-\x{D7FF}\x{F900}-\x{FDCF}\x{FDF0}-\x{FFEF}]|(\\[\x01-\x09\x0b\x0c\x0d-\x7f\x{00A0}-\x{D7FF}\x{F900}-\x{FDCF}\x{FDF0}-\x{FFEF}]))*$",
    )
});
static FQDN_TLD: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^([a-z\x{00A1}-\x{00A8}\x{00AA}-\x{D7FF}\x{F900}-\x{FDCF}\x{FDF0}-\x{FFEF}]{2,}|xn[a-z0-9-]{2,})$",
    )
});
static FQDN_PART: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^[a-z_\x{00a1}-\x{ffff}0-9-]+$"));
static FULL_WIDTH: LazyLock<Regex> = LazyLock::new(|| re(r"[\x{ff01}-\x{ff5e}]"));

/// JS `str.length` (UTF-16 code units)
fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn is_fqdn(domain: &str) -> bool {
    let parts: Vec<&str> = domain.split('.').collect();
    let tld = parts[parts.len() - 1];
    if parts.len() < 2
        || !FQDN_TLD.is_match(tld).unwrap_or(false)
        || tld.chars().any(char::is_whitespace)
    {
        return false;
    }
    if !tld.is_empty() && tld.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    parts.iter().all(|part| {
        js_len(part) <= 63
            && FQDN_PART.is_match(part).unwrap_or(false)
            && !FULL_WIDTH.is_match(part).unwrap_or(false)
            && !part.starts_with('-')
            && !part.ends_with('-')
            && !part.contains('_')
    })
}

pub fn is_email(s: &str) -> bool {
    if js_len(s) > 254 {
        return false;
    }
    let Some(at) = s.rfind('@') else { return false };
    let (user, domain) = (&s[..at], &s[at + 1..]);
    if user.len() > 64 || domain.len() > 254 {
        return false;
    }
    if !is_fqdn(domain) {
        return false;
    }
    if user.len() >= 2 && user.starts_with('"') && user.ends_with('"') {
        return QUOTED_EMAIL_USER_UTF8
            .is_match(&user[1..user.len() - 1])
            .unwrap_or(false);
    }
    user.split('.')
        .all(|part| EMAIL_USER_UTF8_PART.is_match(part).unwrap_or(false))
}

// ---- normalizeEmail --------------------------------------------------------

const ICLOUD: &[&str] = &["icloud.com", "me.com"];
const OUTLOOK: &[&str] = &[
    "hotmail.at",
    "hotmail.be",
    "hotmail.ca",
    "hotmail.cl",
    "hotmail.co.il",
    "hotmail.co.nz",
    "hotmail.co.th",
    "hotmail.co.uk",
    "hotmail.com",
    "hotmail.com.ar",
    "hotmail.com.au",
    "hotmail.com.br",
    "hotmail.com.gr",
    "hotmail.com.mx",
    "hotmail.com.pe",
    "hotmail.com.tr",
    "hotmail.com.vn",
    "hotmail.cz",
    "hotmail.de",
    "hotmail.dk",
    "hotmail.es",
    "hotmail.fr",
    "hotmail.hu",
    "hotmail.id",
    "hotmail.ie",
    "hotmail.in",
    "hotmail.it",
    "hotmail.jp",
    "hotmail.kr",
    "hotmail.lv",
    "hotmail.my",
    "hotmail.ph",
    "hotmail.pt",
    "hotmail.sa",
    "hotmail.sg",
    "hotmail.sk",
    "live.be",
    "live.co.uk",
    "live.com",
    "live.com.ar",
    "live.com.mx",
    "live.de",
    "live.es",
    "live.eu",
    "live.fr",
    "live.it",
    "live.nl",
    "msn.com",
    "outlook.at",
    "outlook.be",
    "outlook.cl",
    "outlook.co.il",
    "outlook.co.nz",
    "outlook.co.th",
    "outlook.com",
    "outlook.com.ar",
    "outlook.com.au",
    "outlook.com.br",
    "outlook.com.gr",
    "outlook.com.pe",
    "outlook.com.tr",
    "outlook.com.vn",
    "outlook.cz",
    "outlook.de",
    "outlook.dk",
    "outlook.es",
    "outlook.fr",
    "outlook.hu",
    "outlook.id",
    "outlook.ie",
    "outlook.in",
    "outlook.it",
    "outlook.jp",
    "outlook.kr",
    "outlook.lv",
    "outlook.my",
    "outlook.ph",
    "outlook.pt",
    "outlook.sa",
    "outlook.sg",
    "outlook.sk",
    "passport.com",
];
const YAHOO: &[&str] = &[
    "rocketmail.com",
    "yahoo.ca",
    "yahoo.co.uk",
    "yahoo.com",
    "yahoo.de",
    "yahoo.fr",
    "yahoo.in",
    "yahoo.it",
    "ymail.com",
];
const YANDEX: &[&str] = &[
    "yandex.ru",
    "yandex.ua",
    "yandex.kz",
    "yandex.com",
    "yandex.by",
    "ya.ru",
];

/// Single dots are removed; runs of two or more are kept (validator's dotsReplacer)
fn remove_single_dots(s: &str) -> String {
    let mut out = String::new();
    let mut run = 0usize;
    for c in s.chars().chain(std::iter::once('\0')) {
        if c == '.' {
            run += 1;
            continue;
        }
        if run > 1 {
            out.push_str(&".".repeat(run));
        }
        run = 0;
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

/// Returns None where validator returns `false`
pub fn normalize_email(email: &str) -> Option<String> {
    let at = email.rfind('@')?;
    let mut user = email[..at].to_string();
    let mut domain = email[at + 1..].to_lowercase();
    let before_plus = |u: &str| u.split('+').next().unwrap_or("").to_string();

    if domain == "gmail.com" || domain == "googlemail.com" {
        user = remove_single_dots(&before_plus(&user));
        if user.is_empty() {
            return None;
        }
        user = user.to_lowercase();
        domain = "gmail.com".into();
    } else if ICLOUD.contains(&domain.as_str()) || OUTLOOK.contains(&domain.as_str()) {
        user = before_plus(&user);
        if user.is_empty() {
            return None;
        }
        user = user.to_lowercase();
    } else if YAHOO.contains(&domain.as_str()) {
        let components: Vec<&str> = user.split('-').collect();
        user = if components.len() > 1 {
            components[..components.len() - 1].join("-")
        } else {
            components[0].to_string()
        };
        if user.is_empty() {
            return None;
        }
        user = user.to_lowercase();
    } else if YANDEX.contains(&domain.as_str()) {
        user = user.to_lowercase();
        domain = "yandex.ru".into();
    } else {
        user = user.to_lowercase();
    }
    Some(format!("{user}@{domain}"))
}

// ---- isMobilePhone('any') --------------------------------------------------

static MOBILE_PHONES: LazyLock<Vec<Regex>> =
    LazyLock::new(|| MOBILE_PHONE_PATTERNS.iter().map(|(_, p)| re(p)).collect());

pub fn is_mobile_phone_any(s: &str) -> bool {
    MOBILE_PHONES.iter().any(|r| r.is_match(s).unwrap_or(false))
}

// ---- isISO8601 -------------------------------------------------------------

static ISO8601: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^([\+-]?[0-9]{4}(?![0-9]{2}\b))((-?)((0[1-9]|1[0-2])(\3([12][0-9]|0[1-9]|3[01]))?|W([0-4][0-9]|5[0-3])(-?[1-7])?|(00[1-9]|0[1-9][0-9]|[12][0-9]{2}|3([0-5][0-9]|6[1-6])))([T\s]((([01][0-9]|2[0-3])((:?)[0-5][0-9])?|24:?00)([\.,][0-9]+(?!:))?)?(\17[0-5][0-9]([\.,][0-9]+)?)?([zZ]|([\+-])([01][0-9]|2[0-3]):?([0-5][0-9])?)?)?)?$",
    )
});

pub fn is_iso8601(s: &str) -> bool {
    ISO8601.is_match(s).unwrap_or(false)
}

// ---- isFloat / isInt -------------------------------------------------------

static FLOAT: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?:[-+])?(?:[0-9]+)?(?:\.[0-9]*)?(?:[eE][\+\-]?(?:[0-9]+))?$"));
static INT_LEADING_ZEROES: LazyLock<Regex> = LazyLock::new(|| re(r"^[-+]?[0-9]+$"));

pub fn is_float_min(s: &str, min: f64) -> bool {
    if matches!(s, "" | "." | "," | "-" | "+") || !FLOAT.is_match(s).unwrap_or(false) {
        return false;
    }
    crate::js::parse_float_str(&s.replacen(',', ".", 1)) >= min
}

pub fn is_int_range(s: &str, min: Option<i64>, max: Option<i64>) -> bool {
    if !INT_LEADING_ZEROES.is_match(s).unwrap_or(false) {
        return false;
    }
    let Ok(n) = s.parse::<f64>() else {
        return false;
    };
    min.is_none_or(|m| n >= m as f64) && max.is_none_or(|m| n <= m as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_phone_patterns_compile() {
        assert_eq!(MOBILE_PHONES.len(), MOBILE_PHONE_PATTERNS.len());
    }

    #[test]
    fn phones() {
        assert!(is_mobile_phone_any("07700900123"));
        assert!(is_mobile_phone_any("+447700900123"));
        assert!(!is_mobile_phone_any("not-a-phone"));
        assert!(!is_mobile_phone_any("12"));
    }

    #[test]
    fn emails() {
        assert!(is_email("a@example.com"));
        assert!(is_email("first.last+tag@gmail.com"));
        assert!(is_email("MiXeD@Example.COM"));
        assert!(!is_email("not-an-email"));
        assert!(!is_email("a@b"));
        assert!(!is_email("a..b@example.com"));
        assert!(!is_email("a@-example.com"));
        assert!(!is_email("a@example.123"));
    }

    #[test]
    fn normalization() {
        assert_eq!(
            normalize_email("First.Last.x+dogs@GMAIL.com").as_deref(),
            Some("firstlastx@gmail.com")
        );
        assert_eq!(
            normalize_email("a..b@gmail.com").as_deref(),
            Some("a..b@gmail.com")
        );
        assert_eq!(
            normalize_email("A@googlemail.com").as_deref(),
            Some("a@gmail.com")
        );
        assert_eq!(
            normalize_email("Me+x@Outlook.com").as_deref(),
            Some("me@outlook.com")
        );
        assert_eq!(
            normalize_email("me-x-y@yahoo.com").as_deref(),
            Some("me-x@yahoo.com")
        );
        assert_eq!(
            normalize_email("MiXeD@Example.COM").as_deref(),
            Some("mixed@example.com")
        );
        assert_eq!(normalize_email("+x@gmail.com"), None);
    }

    #[test]
    fn iso_dates() {
        assert!(is_iso8601("2022-01-15"));
        assert!(is_iso8601("2022-01-15T10:00:00.000Z"));
        assert!(is_iso8601("2022"));
        assert!(!is_iso8601("yesterday"));
        assert!(!is_iso8601("2022-13-01"));
    }

    #[test]
    fn numbers() {
        assert!(is_float_min("0.1", 0.1));
        assert!(is_float_min("30", 0.1));
        assert!(!is_float_min("0", 0.1));
        assert!(!is_float_min("abc", 0.0));
        assert!(is_int_range("5", Some(1), Some(5)));
        assert!(!is_int_range("4.5", Some(1), Some(5)));
        assert!(!is_int_range("6", Some(1), Some(5)));
        assert!(is_int_range("007", Some(0), None));
    }
}
