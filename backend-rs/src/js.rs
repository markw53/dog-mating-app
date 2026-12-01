//! JavaScript coercion rules, reproduced so request handling matches the
//! Express backend exactly (`Boolean(x)`, `parseFloat`, `x || null`, ...).

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use serde::Serializer;
use serde_json::{Map, Value};

use crate::error::InvalidInput;

pub type Body = Map<String, Value>;

/// JS truthiness of a body field (`undefined` when absent)
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_)) | Some(Value::Object(_)) => true,
    }
}

/// `String(value)` as express-validator applies it before validating:
/// null/undefined become ''
pub fn to_string(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => number_to_string(n),
        Some(Value::Array(items)) => items
            .iter()
            .map(|i| to_string(Some(i)))
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

fn number_to_string(n: &serde_json::Number) -> String {
    if let Some(i) = n.as_i64() {
        return i.to_string();
    }
    let f = n.as_f64().unwrap_or(f64::NAN);
    if f.fract() == 0.0 && f.abs() < 1e21 {
        format!("{f:.0}")
    } else {
        f.to_string()
    }
}

/// `parseFloat(String(value))` — longest numeric prefix, NaN when none
pub fn parse_float(v: Option<&Value>) -> f64 {
    if let Some(Value::Number(n)) = v {
        return n.as_f64().unwrap_or(f64::NAN);
    }
    parse_float_str(&to_string_undefined(v))
}

/// Like [`to_string`], but `undefined` stringifies as "undefined" the way
/// `String(undefined)` does in parseInt/parseFloat calls
fn to_string_undefined(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        other => to_string(other),
    }
}

pub fn parse_float_str(s: &str) -> f64 {
    let s = s.trim_start();
    let bytes = s.as_bytes();
    let mut end = 0;
    if end < bytes.len() && (bytes[end] == b'+' || bytes[end] == b'-') {
        end += 1;
    }
    if s[end..].starts_with("Infinity") {
        return if s.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let digits_start = end;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    let mut has_digits = end > digits_start;
    if end < bytes.len() && bytes[end] == b'.' {
        let frac_start = end + 1;
        let mut e = frac_start;
        while e < bytes.len() && bytes[e].is_ascii_digit() {
            e += 1;
        }
        if e > frac_start || has_digits {
            has_digits = has_digits || e > frac_start;
            end = e;
        }
    }
    if !has_digits {
        return f64::NAN;
    }
    if end < bytes.len() && (bytes[end] == b'e' || bytes[end] == b'E') {
        let mut e = end + 1;
        if e < bytes.len() && (bytes[e] == b'+' || bytes[e] == b'-') {
            e += 1;
        }
        let exp_start = e;
        while e < bytes.len() && bytes[e].is_ascii_digit() {
            e += 1;
        }
        if e > exp_start {
            end = e;
        }
    }
    s[..end].parse().unwrap_or(f64::NAN)
}

/// `parseInt(String(value), 10)` — None for NaN
pub fn parse_int(v: Option<&Value>) -> Option<i64> {
    parse_int_str(&to_string_undefined(v))
}

pub fn parse_int_str(s: &str) -> Option<i64> {
    let s = s.trim_start();
    let (neg, rest) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    // Saturate rather than overflow on absurd inputs
    let n: i64 = digits.parse().unwrap_or(i64::MAX);
    Some(if neg { -n } else { n })
}

/// The `x || fallback` string idiom: truthy strings pass through, falsy
/// values give None, and truthy non-strings are rejected (Prisma would throw)
pub fn opt_string(v: Option<&Value>) -> Result<Option<String>, InvalidInput> {
    if !truthy(v) {
        return Ok(None);
    }
    match v {
        Some(Value::String(s)) => Ok(Some(s.clone())),
        _ => Err(InvalidInput("expected a string".into())),
    }
}

/// A value that must be a string when present
pub fn string(v: Option<&Value>) -> Result<String, InvalidInput> {
    match v {
        Some(Value::String(s)) => Ok(s.clone()),
        _ => Err(InvalidInput("expected a string".into())),
    }
}

/// A `String[]` column value
pub fn string_array(v: Option<&Value>) -> Result<Vec<String>, InvalidInput> {
    match v {
        Some(Value::Array(items)) => items
            .iter()
            .map(|i| {
                i.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| InvalidInput("expected an array of strings".into()))
            })
            .collect(),
        _ => Err(InvalidInput("expected an array".into())),
    }
}

/// A Float column value; NaN/Infinity are rejected like Prisma does
pub fn finite(f: f64) -> Result<f64, InvalidInput> {
    if f.is_finite() {
        Ok(f)
    } else {
        Err(InvalidInput("expected a number".into()))
    }
}

/// `new Date(value)` for the ISO-8601 forms the API accepts. Date-only forms
/// are UTC midnight; date-times without an offset are read as UTC (the
/// server's timezone in production).
pub fn parse_date(v: Option<&Value>) -> Result<NaiveDateTime, InvalidInput> {
    let invalid = || InvalidInput("invalid date".into());
    match v {
        Some(Value::Number(n)) => {
            let ms = n.as_f64().ok_or_else(invalid)?;
            DateTime::from_timestamp_millis(ms as i64)
                .map(|d| d.naive_utc())
                .ok_or_else(invalid)
        }
        Some(Value::String(s)) => parse_date_str(s.trim()).ok_or_else(invalid),
        _ => Err(invalid()),
    }
}

fn parse_date_str(s: &str) -> Option<NaiveDateTime> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(truncate_ms(dt.with_timezone(&Utc).naive_utc()));
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f%:z",
        "%Y-%m-%dT%H:%M%:z",
        "%Y-%m-%dT%H:%M:%S%.fZ",
        "%Y-%m-%dT%H:%MZ",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(&s.replace('z', "Z"), fmt) {
            return Some(truncate_ms(dt.with_timezone(&Utc).naive_utc()));
        }
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(truncate_ms(dt));
        }
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Some(d.and_time(NaiveTime::MIN));
    }
    if let Ok(d) = NaiveDate::parse_from_str(&format!("{s}-01"), "%Y-%m-%d") {
        return Some(d.and_time(NaiveTime::MIN));
    }
    if s.len() == 4 && s.chars().all(|c| c.is_ascii_digit()) {
        return NaiveDate::from_ymd_opt(s.parse().ok()?, 1, 1).map(|d| d.and_time(NaiveTime::MIN));
    }
    None
}

/// Timestamps are stored with millisecond precision (TIMESTAMP(3))
pub fn truncate_ms(dt: NaiveDateTime) -> NaiveDateTime {
    let ms = dt.and_utc().timestamp_millis();
    DateTime::from_timestamp_millis(ms).unwrap().naive_utc()
}

pub fn now() -> NaiveDateTime {
    truncate_ms(Utc::now().naive_utc())
}

/// Serializes like JavaScript's `Date#toJSON`: `2026-01-15T00:00:00.000Z`
pub fn ser_ts<S: Serializer>(dt: &NaiveDateTime, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&format_ts(dt))
}

pub fn ser_ts_opt<S: Serializer>(dt: &Option<NaiveDateTime>, s: S) -> Result<S::Ok, S::Error> {
    match dt {
        Some(dt) => s.serialize_str(&format_ts(dt)),
        None => s.serialize_none(),
    }
}

pub fn format_ts(dt: &NaiveDateTime) -> String {
    dt.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// Keeps only the named keys of a serialized object — the equivalent of a
/// Prisma `select`
pub fn pick(value: Value, keys: &[&str]) -> Value {
    match value {
        Value::Object(mut map) => {
            map.retain(|k, _| keys.contains(&k.as_str()));
            Value::Object(map)
        }
        other => other,
    }
}

/// `str.slice(0, n)` — n UTF-16 code units, as JS counts string length
pub fn slice(s: &str, n: usize) -> String {
    let units: Vec<u16> = s.encode_utf16().take(n).collect();
    String::from_utf16_lossy(&units)
}

/// `Math.round` (halves round towards +∞)
pub fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_float_matches_js() {
        assert_eq!(parse_float_str("12.5kg"), 12.5);
        assert_eq!(parse_float_str("  -3"), -3.0);
        assert_eq!(parse_float_str(".5"), 0.5);
        assert_eq!(parse_float_str("5."), 5.0);
        assert_eq!(parse_float_str("1e3x"), 1000.0);
        assert_eq!(parse_float_str("1e"), 1.0);
        assert!(parse_float_str("abc").is_nan());
        assert!(parse_float_str(".").is_nan());
        assert!(parse_float(None).is_nan());
        assert!(parse_float(Some(&json!(null))).is_nan());
        assert!(parse_float(Some(&json!(true))).is_nan());
        assert_eq!(parse_float(Some(&json!("30"))), 30.0);
    }

    #[test]
    fn parse_int_matches_js() {
        assert_eq!(parse_int_str("42abc"), Some(42));
        assert_eq!(parse_int_str("-7"), Some(-7));
        assert_eq!(parse_int_str("3.9"), Some(3));
        assert_eq!(parse_int_str("abc"), None);
        assert_eq!(parse_int(None), None);
        assert_eq!(parse_int(Some(&json!(12))), Some(12));
    }

    #[test]
    fn truthiness() {
        assert!(!truthy(None));
        assert!(!truthy(Some(&json!(""))));
        assert!(!truthy(Some(&json!(0))));
        assert!(truthy(Some(&json!([]))));
        assert!(truthy(Some(&json!("false"))));
    }

    #[test]
    fn dates() {
        let d = parse_date(Some(&json!("2022-01-15"))).unwrap();
        assert_eq!(format_ts(&d), "2022-01-15T00:00:00.000Z");
        let d = parse_date(Some(&json!("2022-01-15T10:20:30.123456+01:00"))).unwrap();
        assert_eq!(format_ts(&d), "2022-01-15T09:20:30.123Z");
        assert!(parse_date(Some(&json!("yesterday"))).is_err());
    }

    #[test]
    fn rounding() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
    }
}
