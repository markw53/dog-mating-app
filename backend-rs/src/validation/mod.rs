//! Request validation equivalent to the express-validator chains in
//! `backend/src/middleware/validate.ts`. Like express-validator, sanitizers
//! (trim, normalizeEmail, phone cleanup) rewrite the body in place, so
//! handlers see — and store — the sanitized values.

mod phone_patterns;
pub mod validators;

use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::{error::ApiError, js, js::Body};
use validators::*;

struct Validator<'a> {
    body: &'a mut Body,
    errors: Vec<Value>,
}

/// JS `String.prototype.trim` whitespace (Unicode White_Space plus BOM)
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

impl<'a> Validator<'a> {
    fn new(body: &'a mut Body) -> Self {
        Self {
            body,
            errors: Vec::new(),
        }
    }

    fn get(&self, field: &str) -> Option<&Value> {
        self.body.get(field)
    }

    /// `optional()`: the chain is skipped when the field is undefined
    fn present(&self, field: &str) -> bool {
        self.body.contains_key(field)
    }

    /// `optional({ nullable: true })`
    fn present_non_null(&self, field: &str) -> bool {
        !matches!(self.get(field), None | Some(Value::Null))
    }

    fn string(&self, field: &str) -> String {
        js::to_string(self.get(field))
    }

    /// `.trim()` — stores the trimmed string back into the body
    fn trim(&mut self, field: &str) -> String {
        let trimmed = js_trim(&self.string(field)).to_string();
        if self.present(field) {
            self.body
                .insert(field.into(), Value::String(trimmed.clone()));
        }
        trimmed
    }

    fn error(&mut self, field: &str, msg: &str) {
        let mut err = json!({ "type": "field", "msg": msg, "path": field, "location": "body" });
        if let Some(value) = self.get(field) {
            err["value"] = value.clone();
        }
        self.errors.push(err);
    }

    fn check(&mut self, ok: bool, field: &str, msg: &str) {
        if !ok {
            self.error(field, msg);
        }
    }

    fn finish(self) -> Result<(), ApiError> {
        let Some(first) = self.errors.first() else {
            return Ok(());
        };
        Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            body: json!({ "success": false, "message": first["msg"], "errors": self.errors }),
        })
    }

    // ---- shared rules ----

    fn email(&mut self) {
        let email = self.string("email");
        self.check(is_email(&email), "email", "Valid email is required");
        if self.present("email") || !email.is_empty() {
            let normalized = normalize_email(&email)
                .map(Value::String)
                .unwrap_or(Value::Bool(false));
            self.body.insert("email".into(), normalized);
        }
    }

    fn not_empty_trimmed(&mut self, field: &str, msg: &str) {
        let v = self.trim(field);
        self.check(!v.is_empty(), field, msg);
    }

    fn min_length_trimmed(&mut self, field: &str, min: usize, msg: &str) {
        let v = self.trim(field);
        self.check(v.chars().count() >= min, field, msg);
    }

    fn float_min(&mut self, field: &str, min: f64, msg: &str) {
        let v = self.string(field);
        self.check(is_float_min(&v, min), field, msg);
    }

    fn gender(&mut self) {
        let v = self.string("gender");
        self.check(
            ["MALE", "FEMALE", "male", "female"].contains(&v.as_str()),
            "gender",
            "Gender must be MALE or FEMALE",
        );
    }
}

pub fn register(body: &mut Body) -> Result<(), ApiError> {
    let mut v = Validator::new(body);
    v.email();
    let password = v.string("password");
    v.check(
        password.chars().count() >= 8,
        "password",
        "Password must be at least 8 characters",
    );
    v.not_empty_trimmed("firstName", "First name is required");
    v.not_empty_trimmed("lastName", "Last name is required");
    // optional({ values: 'falsy' }): blank form fields count as not provided
    if js::truthy(v.get("phone")) {
        let cleaned: String = v
            .string("phone")
            .chars()
            .filter(|c| !(c.is_whitespace() || *c == '(' || *c == ')' || *c == '-'))
            .collect();
        v.body
            .insert("phone".into(), Value::String(cleaned.clone()));
        v.check(
            is_mobile_phone_any(&cleaned),
            "phone",
            "Invalid phone number",
        );
    }
    v.finish()
}

pub fn login(body: &mut Body) -> Result<(), ApiError> {
    let mut v = Validator::new(body);
    v.email();
    let password = v.string("password");
    v.check(!password.is_empty(), "password", "Password is required");
    v.finish()
}

pub fn create_dog(body: &mut Body) -> Result<(), ApiError> {
    let mut v = Validator::new(body);
    v.not_empty_trimmed("name", "Dog name is required");
    v.not_empty_trimmed("breed", "Breed is required");
    v.gender();
    let dob = v.string("dateOfBirth");
    v.check(
        is_iso8601(&dob),
        "dateOfBirth",
        "Valid date of birth is required",
    );
    v.float_min("weight", 0.1, "Weight must be a positive number");
    v.not_empty_trimmed("color", "Color is required");
    v.min_length_trimmed(
        "description",
        10,
        "Description must be at least 10 characters",
    );
    v.not_empty_trimmed("city", "City is required");
    v.not_empty_trimmed("county", "County is required");
    if v.present_non_null("studFee") {
        v.float_min("studFee", 0.0, "Stud fee must be a positive number");
    }
    v.finish()
}

pub fn update_dog(body: &mut Body) -> Result<(), ApiError> {
    let mut v = Validator::new(body);
    if v.present("name") {
        v.not_empty_trimmed("name", "Dog name cannot be empty");
    }
    if v.present("breed") {
        v.not_empty_trimmed("breed", "Breed cannot be empty");
    }
    if v.present("gender") {
        v.gender();
    }
    if v.present("dateOfBirth") {
        let dob = v.string("dateOfBirth");
        v.check(
            is_iso8601(&dob),
            "dateOfBirth",
            "Valid date of birth is required",
        );
    }
    if v.present("weight") {
        v.float_min("weight", 0.1, "Weight must be a positive number");
    }
    if v.present("color") {
        v.not_empty_trimmed("color", "Color cannot be empty");
    }
    if v.present("description") {
        v.min_length_trimmed(
            "description",
            10,
            "Description must be at least 10 characters",
        );
    }
    if v.present("city") {
        v.not_empty_trimmed("city", "City cannot be empty");
    }
    if v.present("county") {
        v.not_empty_trimmed("county", "County cannot be empty");
    }
    if v.present_non_null("studFee") {
        v.float_min("studFee", 0.0, "Stud fee must be a positive number");
    }
    if v.present("previousLitters") {
        let s = v.string("previousLitters");
        v.check(
            is_int_range(&s, Some(0), None),
            "previousLitters",
            "Previous litters must be a non-negative number",
        );
    }
    v.finish()
}

pub fn review(body: &mut Body) -> Result<(), ApiError> {
    let mut v = Validator::new(body);
    let dog_id = v.string("dogId");
    v.check(!dog_id.is_empty(), "dogId", "Dog ID is required");
    let rating = v.string("rating");
    v.check(
        is_int_range(&rating, Some(1), Some(5)),
        "rating",
        "Rating must be between 1 and 5",
    );
    v.min_length_trimmed("comment", 5, "Comment must be at least 5 characters");
    v.finish()
}

pub fn message(body: &mut Body) -> Result<(), ApiError> {
    let mut v = Validator::new(body);
    let content = v.trim("content");
    let len = content.chars().count();
    v.check(
        (1..=2000).contains(&len),
        "content",
        "Message must be between 1 and 2000 characters",
    );
    let receiver = v.string("receiverId");
    v.check(
        !receiver.is_empty(),
        "receiverId",
        "Receiver ID is required",
    );
    v.finish()
}
