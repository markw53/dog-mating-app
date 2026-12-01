//! Row types for the Prisma-managed schema. Table names are the `@@map`ped
//! snake_case names; columns stay camelCase, so they're quoted in SQL.
//!
//! Each struct serializes with every column (except secrets), matching what
//! Prisma returns for a row without a `select`. Narrower shapes are produced
//! with [`crate::js::pick`].

use chrono::{Datelike, NaiveDateTime, Utc};
use serde::Serialize;
use sqlx::{FromRow, PgExecutor};
use std::collections::HashMap;

use crate::js::{ser_ts, ser_ts_opt};

pub fn new_id() -> String {
    cuid::cuid1().expect("cuid generation")
}

// ---- users ----------------------------------------------------------------

pub const USER_COLS: &str = r#"id, email, password, "firstName", "lastName", role::text AS role, phone, avatar,
    verified, address, city, county, postcode, country, "createdAt", "updatedAt""#;

#[derive(Debug, Clone, FromRow, Serialize)]
#[sqlx(rename_all = "camelCase")]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: String,
    pub email: String,
    #[serde(skip)]
    pub password: String,
    pub first_name: String,
    pub last_name: String,
    pub role: String,
    pub phone: Option<String>,
    pub avatar: Option<String>,
    pub verified: bool,
    pub address: Option<String>,
    pub city: Option<String>,
    pub county: Option<String>,
    pub postcode: Option<String>,
    pub country: String,
    #[serde(serialize_with = "ser_ts")]
    pub created_at: NaiveDateTime,
    #[serde(serialize_with = "ser_ts")]
    pub updated_at: NaiveDateTime,
}

pub mod user_keys {
    pub const ADMIN_LIST: &[&str] = &[
        "id",
        "email",
        "firstName",
        "lastName",
        "role",
        "phone",
        "avatar",
        "verified",
        "city",
        "county",
        "createdAt",
    ];
    pub const OWNER_ON_CREATE: &[&str] = &["id", "firstName", "lastName", "email", "avatar"];
    pub const OWNER_STD: &[&str] = &[
        "id",
        "firstName",
        "lastName",
        "email",
        "avatar",
        "city",
        "county",
    ];
    pub const OWNER_DETAIL: &[&str] = &[
        "id",
        "firstName",
        "lastName",
        "email",
        "phone",
        "avatar",
        "city",
        "county",
        "verified",
    ];
    pub const OWNER_CARD: &[&str] = &["id", "firstName", "lastName", "avatar", "city", "county"];
    pub const OWNER_ADMIN: &[&str] = &["id", "firstName", "lastName", "email"];
    pub const PARTICIPANT: &[&str] = &[
        "id",
        "firstName",
        "lastName",
        "avatar",
        "verified",
        "city",
        "county",
    ];
    pub const REVIEWER: &[&str] = &["id", "firstName", "lastName", "avatar"];
}

pub async fn find_user(db: impl PgExecutor<'_>, id: &str) -> sqlx::Result<Option<User>> {
    sqlx::query_as(&format!("SELECT {USER_COLS} FROM users WHERE id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await
}

pub async fn find_users(
    db: impl PgExecutor<'_>,
    ids: &[String],
) -> sqlx::Result<HashMap<String, User>> {
    let users: Vec<User> =
        sqlx::query_as(&format!("SELECT {USER_COLS} FROM users WHERE id = ANY($1)"))
            .bind(ids)
            .fetch_all(db)
            .await?;
    Ok(users.into_iter().map(|u| (u.id.clone(), u)).collect())
}

// ---- dogs -----------------------------------------------------------------

pub const DOG_COLS: &str = r#"id, name, breed, gender::text AS gender, "dateOfBirth", weight, color, description,
    images, "mainImage", "breedId", vaccinated, neutered, "vetName", "vetContact", "medicalHistory",
    registered, "registrationNumber", registry, sire, dam, available, "studFee", "studFeeNegotiable",
    "previousLitters", temperament, address, city, county, postcode, country, latitude, longitude,
    status::text AS status, "rejectionReason", views, favorites, "ownerId", "createdAt", "updatedAt""#;

#[derive(Debug, Clone, FromRow, Serialize)]
#[sqlx(rename_all = "camelCase")]
#[serde(rename_all = "camelCase")]
pub struct Dog {
    pub id: String,
    pub name: String,
    pub breed: String,
    pub gender: String,
    #[serde(serialize_with = "ser_ts")]
    pub date_of_birth: NaiveDateTime,
    /// Derived from dateOfBirth on every read, never stored
    #[sqlx(skip)]
    pub age: i32,
    pub weight: f64,
    pub color: String,
    pub description: String,
    pub images: Vec<String>,
    pub main_image: Option<String>,
    pub breed_id: Option<String>,
    pub vaccinated: bool,
    pub neutered: bool,
    pub vet_name: Option<String>,
    pub vet_contact: Option<String>,
    pub medical_history: Option<String>,
    pub registered: bool,
    pub registration_number: Option<String>,
    pub registry: Option<String>,
    pub sire: Option<String>,
    pub dam: Option<String>,
    pub available: bool,
    pub stud_fee: Option<f64>,
    pub stud_fee_negotiable: bool,
    pub previous_litters: i32,
    pub temperament: Vec<String>,
    pub address: Option<String>,
    pub city: String,
    pub county: String,
    pub postcode: Option<String>,
    pub country: String,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub status: String,
    pub rejection_reason: Option<String>,
    pub views: i32,
    pub favorites: i32,
    pub owner_id: String,
    #[serde(serialize_with = "ser_ts")]
    pub created_at: NaiveDateTime,
    #[serde(serialize_with = "ser_ts")]
    pub updated_at: NaiveDateTime,
}

impl Dog {
    pub fn with_age(mut self) -> Self {
        self.age = age_in_years(self.date_of_birth);
        self
    }

    /// JS truthiness of both coordinates (a 0.0 coordinate counts as missing)
    pub fn coords(&self) -> Option<(f64, f64)> {
        match (self.latitude, self.longitude) {
            (Some(lat), Some(lng)) if lat != 0.0 && lng != 0.0 => Some((lat, lng)),
            _ => None,
        }
    }
}

/// Whole years since `dob`, never negative
pub fn age_in_years(dob: NaiveDateTime) -> i32 {
    let now = Utc::now().naive_utc().date();
    let dob = dob.date();
    let mut age = now.year() - dob.year();
    if (now.month(), now.day()) < (dob.month(), dob.day()) {
        age -= 1;
    }
    age.max(0)
}

pub mod dog_keys {
    pub const CARD: &[&str] = &[
        "id",
        "name",
        "breed",
        "gender",
        "dateOfBirth",
        "age",
        "weight",
        "images",
        "mainImage",
        "available",
        "studFee",
        "status",
        "city",
        "county",
        "latitude",
        "longitude",
        "createdAt",
    ];
    pub const FAVORITE_CARD: &[&str] = &[
        "id",
        "name",
        "breed",
        "gender",
        "dateOfBirth",
        "age",
        "weight",
        "images",
        "mainImage",
        "available",
        "studFee",
        "status",
        "city",
        "county",
        "createdAt",
    ];
    pub const BREED_LISTING: &[&str] = &[
        "id",
        "name",
        "gender",
        "age",
        "mainImage",
        "city",
        "county",
        "available",
    ];
}

pub async fn find_dog(db: impl PgExecutor<'_>, id: &str) -> sqlx::Result<Option<Dog>> {
    let dog: Option<Dog> = sqlx::query_as(&format!("SELECT {DOG_COLS} FROM dogs WHERE id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?;
    Ok(dog.map(Dog::with_age))
}

// ---- breeds ---------------------------------------------------------------

pub const BREED_COLS: &str = r#"id, name, slug, type, height, weight, color, longevity, "healthProblems",
    "imageUrl", "officialLink", "kennelClubCategory", size, "exerciseNeeds", grooming, temperament,
    "goodWithChildren", "searchKeywords", "createdAt", "updatedAt""#;

#[derive(Debug, Clone, FromRow, Serialize)]
#[sqlx(rename_all = "camelCase")]
#[serde(rename_all = "camelCase")]
pub struct Breed {
    pub id: String,
    pub name: String,
    pub slug: String,
    #[sqlx(rename = "type")]
    #[serde(rename = "type")]
    pub kind: String,
    pub height: Option<String>,
    pub weight: Option<String>,
    pub color: String,
    pub longevity: Option<String>,
    pub health_problems: Option<String>,
    pub image_url: Option<String>,
    pub official_link: Option<String>,
    pub kennel_club_category: Option<String>,
    pub size: Option<String>,
    pub exercise_needs: Option<String>,
    pub grooming: Option<String>,
    pub temperament: Option<String>,
    pub good_with_children: Option<String>,
    pub search_keywords: Vec<String>,
    #[serde(serialize_with = "ser_ts")]
    pub created_at: NaiveDateTime,
    #[serde(serialize_with = "ser_ts")]
    pub updated_at: NaiveDateTime,
}

// ---- reviews --------------------------------------------------------------

#[derive(Debug, Clone, FromRow, Serialize)]
#[sqlx(rename_all = "camelCase")]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub id: String,
    pub rating: i32,
    pub comment: String,
    pub dog_id: String,
    pub reviewer_id: String,
    #[serde(serialize_with = "ser_ts")]
    pub created_at: NaiveDateTime,
}

// ---- messaging --------------------------------------------------------------

#[derive(Debug, Clone, FromRow, Serialize)]
#[sqlx(rename_all = "camelCase")]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub id: String,
    pub dog_id: Option<String>,
    pub last_message: Option<String>,
    #[serde(serialize_with = "ser_ts")]
    pub last_message_at: NaiveDateTime,
    #[serde(serialize_with = "ser_ts")]
    pub created_at: NaiveDateTime,
    #[serde(serialize_with = "ser_ts")]
    pub updated_at: NaiveDateTime,
}

#[derive(Debug, Clone, FromRow, Serialize)]
#[sqlx(rename_all = "camelCase")]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub content: String,
    pub read: bool,
    pub conversation_id: String,
    pub sender_id: String,
    pub receiver_id: String,
    #[serde(serialize_with = "ser_ts")]
    pub created_at: NaiveDateTime,
}

// ---- password reset ----------------------------------------------------------

#[derive(Debug, Clone, FromRow, Serialize)]
#[sqlx(rename_all = "camelCase")]
#[serde(rename_all = "camelCase")]
pub struct PasswordResetToken {
    pub id: String,
    pub token_hash: String,
    #[serde(serialize_with = "ser_ts")]
    pub expires_at: NaiveDateTime,
    #[serde(serialize_with = "ser_ts_opt")]
    pub used_at: Option<NaiveDateTime>,
    pub user_id: String,
}
