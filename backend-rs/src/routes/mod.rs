pub mod admin;
pub mod auth;
pub mod breeds;
pub mod dogs;
pub mod favorites;
pub mod matching;
pub mod messages;
pub mod push;
pub mod reviews;

use axum::Json;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;

pub type Query = axum::extract::Query<HashMap<String, String>>;

pub fn to_json<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).expect("model serialization cannot fail")
}

/// Adds or replaces a key on a JSON object (an `include`d relation)
pub fn with(mut obj: Value, key: &str, value: Value) -> Value {
    obj[key] = value;
    obj
}

/// A query-string value, treating empty strings as absent (JS truthiness)
pub fn param<'a>(q: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    q.get(key).map(String::as_str).filter(|s| !s.is_empty())
}

/// `%term%` for a case-insensitive `contains` filter, with LIKE wildcards escaped
pub fn contains_pattern(term: &str) -> String {
    let escaped = term
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%")
}

pub fn success(mut body: Value) -> Json<Value> {
    if let Value::Object(map) = &mut body {
        let mut out = serde_json::Map::new();
        out.insert("success".into(), json!(true));
        out.append(map);
        return Json(Value::Object(out));
    }
    Json(body)
}
