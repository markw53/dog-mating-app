use axum::{
    Json,
    extract::{Path, Request, State},
    http::StatusCode,
    response::IntoResponse,
};
use chrono::{Months, Utc};
use serde_json::{Value, json};
use sqlx::{Postgres, QueryBuilder};

use super::{Query, contains_pattern, param, success, to_json, with};
use crate::{
    error::{ApiError, ApiResult, InvalidInput, OrFail},
    http::extract::{AuthUser, JsonBody, MaybeUser, read_images},
    js::{self, Body, now, pick, truthy},
    models::{DOG_COLS, Dog, User, dog_keys, find_dog, find_user, find_users, new_id, user_keys},
    services::{cloudinary, geocoding, notify, pagination},
    state::AppState,
    validation,
};

fn not_found() -> ApiError {
    ApiError::bare(StatusCode::NOT_FOUND, "Dog not found")
}

fn forbidden() -> ApiError {
    ApiError::bare(StatusCode::FORBIDDEN, "Not authorized")
}

fn owner_json(owner: Option<&User>, keys: &[&str]) -> Value {
    owner.map(|o| pick(to_json(o), keys)).unwrap_or(Value::Null)
}

/// Dogs as JSON with their owner attached; `dog_fields` narrows the dog
/// like a Prisma `select`
pub async fn with_owners(
    state: &AppState,
    dogs: &[Dog],
    dog_fields: Option<&[&str]>,
    owner_fields: &[&str],
) -> sqlx::Result<Vec<Value>> {
    let ids: Vec<String> = dogs.iter().map(|d| d.owner_id.clone()).collect();
    let owners = find_users(&state.db, &ids).await?;
    Ok(dogs
        .iter()
        .map(|d| {
            let dog = match dog_fields {
                Some(keys) => pick(to_json(d), keys),
                None => to_json(d),
            };
            with(
                dog,
                "owner",
                owner_json(owners.get(&d.owner_id), owner_fields),
            )
        })
        .collect())
}

async fn locate(
    state: &AppState,
    address: Option<&str>,
    city: &str,
    county: Option<&str>,
    postcode: Option<&str>,
    country: &str,
) -> Option<(f64, f64)> {
    match geocoding::geocode_address(&state.http, address, city, county, postcode, country).await {
        Some(c) => Some(c),
        None => geocoding::fallback_coordinates(city),
    }
}

/// `parseInt(x) || 0` for an Int column
fn int_or_zero(v: Option<&Value>) -> Result<i32, InvalidInput> {
    let n = js::parse_int(v).unwrap_or(0);
    i32::try_from(n).map_err(|_| InvalidInput("integer out of range".into()))
}

pub async fn create(
    State(state): State<AppState>,
    user: AuthUser,
    JsonBody(mut body): JsonBody,
) -> ApiResult<impl IntoResponse> {
    validation::create_dog(&mut body)?;
    const FAIL: &str = "Failed to create dog";
    let b = &body;
    let s = |k: &str| b.get(k).and_then(Value::as_str);

    let coords = if truthy(b.get("latitude")) && truthy(b.get("longitude")) {
        Some((
            js::parse_float(b.get("latitude")),
            js::parse_float(b.get("longitude")),
        ))
    } else {
        let country = s("country").filter(|c| !c.is_empty()).unwrap_or("UK");
        locate(
            &state,
            s("address"),
            s("city").unwrap_or(""),
            s("county"),
            s("postcode"),
            country,
        )
        .await
    };
    let (lat, lng) = match coords {
        Some((lat, lng)) => (
            Some(js::finite(lat).or_fail(FAIL)?),
            Some(js::finite(lng).or_fail(FAIL)?),
        ),
        None => (None, None),
    };

    let arr = |k: &str| {
        if truthy(b.get(k)) {
            js::string_array(b.get(k))
        } else {
            Ok(vec![])
        }
    };
    let stud_fee = if truthy(b.get("studFee")) {
        Some(js::finite(js::parse_float(b.get("studFee"))).or_fail(FAIL)?)
    } else {
        None
    };
    let ts = now();

    let id: (String,) = sqlx::query_as(
        r#"INSERT INTO dogs (id, name, breed, gender, "dateOfBirth", weight, color, description, images, "mainImage",
             vaccinated, neutered, "vetName", "vetContact", "medicalHistory", registered, "registrationNumber",
             registry, sire, dam, available, "studFee", "studFeeNegotiable", "previousLitters", temperament,
             address, city, county, postcode, country, latitude, longitude, "ownerId", status, "createdAt", "updatedAt")
           VALUES ($1, $2, $3, $4::"Gender", $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19,
             $20, $21, $22, $23, $24, $25, $26, $27, $28, $29, $30, $31, $32, $33, 'PENDING', $34, $34)
           RETURNING id"#,
    )
    .bind(new_id())
    .bind(js::string(b.get("name")).or_fail(FAIL)?)
    .bind(js::string(b.get("breed")).or_fail(FAIL)?)
    .bind(js::to_string(b.get("gender")).to_uppercase())
    .bind(js::parse_date(b.get("dateOfBirth")).or_fail(FAIL)?)
    .bind(js::finite(js::parse_float(b.get("weight"))).or_fail(FAIL)?)
    .bind(js::string(b.get("color")).or_fail(FAIL)?)
    .bind(js::string(b.get("description")).or_fail(FAIL)?)
    .bind(arr("images").or_fail(FAIL)?)
    .bind(js::opt_string(b.get("mainImage")).or_fail(FAIL)?)
    .bind(truthy(b.get("vaccinated")))
    .bind(truthy(b.get("neutered")))
    .bind(js::opt_string(b.get("vetName")).or_fail(FAIL)?)
    .bind(js::opt_string(b.get("vetContact")).or_fail(FAIL)?)
    .bind(js::opt_string(b.get("medicalHistory")).or_fail(FAIL)?)
    .bind(truthy(b.get("registered")))
    .bind(js::opt_string(b.get("registrationNumber")).or_fail(FAIL)?)
    .bind(js::opt_string(b.get("registry")).or_fail(FAIL)?)
    .bind(js::opt_string(b.get("sire")).or_fail(FAIL)?)
    .bind(js::opt_string(b.get("dam")).or_fail(FAIL)?)
    .bind(b.get("available") != Some(&Value::Bool(false)))
    .bind(stud_fee)
    .bind(truthy(b.get("studFeeNegotiable")))
    .bind(int_or_zero(b.get("previousLitters")).or_fail(FAIL)?)
    .bind(arr("temperament").or_fail(FAIL)?)
    .bind(js::opt_string(b.get("address")).or_fail(FAIL)?)
    .bind(js::string(b.get("city")).or_fail(FAIL)?)
    .bind(js::string(b.get("county")).or_fail(FAIL)?)
    .bind(js::opt_string(b.get("postcode")).or_fail(FAIL)?)
    .bind(js::opt_string(b.get("country")).or_fail(FAIL)?.unwrap_or_else(|| "UK".into()))
    .bind(lat)
    .bind(lng)
    .bind(&user.id)
    .bind(ts)
    .fetch_one(&state.db)
    .await
    .or_fail(FAIL)?;

    let dog = find_dog(&state.db, &id.0)
        .await
        .or_fail(FAIL)?
        .ok_or("missing")
        .or_fail(FAIL)?;
    let owner = find_user(&state.db, &user.id).await.or_fail(FAIL)?;

    tracing::info!(dog_id = %dog.id, user_id = %user.id, "Dog created");
    if let Some(o) = &owner {
        notify::notify_admin(
            &state,
            "Dog listing awaiting approval".into(),
            format!(
                "{} ({}, {}) listed by {} {} — review it in the admin dashboard",
                dog.name,
                dog.breed,
                dog.gender.to_lowercase(),
                o.first_name,
                o.last_name
            ),
        );
    }

    let json = with(
        to_json(&dog),
        "owner",
        owner_json(owner.as_ref(), user_keys::OWNER_ON_CREATE),
    );
    Ok((StatusCode::CREATED, success(json!({ "dog": json }))))
}

/// Upper bound on dateOfBirth for a dog at least `years` old
fn max_dob_for_min_age(years: i64) -> chrono::NaiveDateTime {
    shift_years(years)
}

/// Lower bound on dateOfBirth for a dog at most `years` old (it stays that
/// age until its next birthday)
fn min_dob_for_max_age(years: i64) -> chrono::NaiveDateTime {
    shift_years(years + 1)
}

fn shift_years(years: i64) -> chrono::NaiveDateTime {
    let now = Utc::now().naive_utc();
    let months = (years.unsigned_abs().min(10_000) * 12) as u32;
    if years >= 0 {
        now.checked_sub_months(Months::new(months))
    } else {
        now.checked_add_months(Months::new(months))
    }
    .unwrap_or(now)
}

pub async fn list(State(state): State<AppState>, q: Query) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to fetch dogs";
    let page = pagination::parse(param(&q, "page"), param(&q, "limit"), 12, 100);

    let filters = |qb: &mut QueryBuilder<'_, Postgres>| {
        qb.push(" WHERE status = 'ACTIVE'");
        if let Some(breed) = param(&q, "breed") {
            qb.push(" AND breed ILIKE ")
                .push_bind(contains_pattern(breed));
        }
        if let Some(gender) = param(&q, "gender")
            .map(str::to_uppercase)
            .filter(|g| g == "MALE" || g == "FEMALE")
        {
            qb.push(r#" AND gender = "#)
                .push_bind(gender)
                .push(r#"::"Gender""#);
        }
        if let Some(city) = param(&q, "city") {
            qb.push(" AND city ILIKE ")
                .push_bind(contains_pattern(city));
        }
        if let Some(county) = param(&q, "county") {
            qb.push(" AND county ILIKE ")
                .push_bind(contains_pattern(county));
        }
        // Age is derived, so age filters become dateOfBirth ranges
        if let Some(min) = param(&q, "minAge") {
            qb.push(r#" AND "dateOfBirth" <= "#)
                .push_bind(max_dob_for_min_age(pagination::int_or(Some(min), 0)));
        }
        if let Some(max) = param(&q, "maxAge") {
            qb.push(r#" AND "dateOfBirth" > "#)
                .push_bind(min_dob_for_max_age(pagination::int_or(Some(max), 30)));
        }
        if param(&q, "available") == Some("true") {
            qb.push(" AND available = true");
        }
    };

    let mut qb = QueryBuilder::new(format!("SELECT {DOG_COLS} FROM dogs"));
    filters(&mut qb);
    qb.push(r#" ORDER BY "createdAt" DESC LIMIT "#)
        .push_bind(page.limit)
        .push(" OFFSET ")
        .push_bind(page.skip);
    let dogs: Vec<Dog> = qb
        .build_query_as()
        .fetch_all(&state.db)
        .await
        .or_fail(FAIL)?;
    let dogs: Vec<Dog> = dogs.into_iter().map(Dog::with_age).collect();

    let mut count = QueryBuilder::new("SELECT COUNT(*) FROM dogs");
    filters(&mut count);
    let (total,): (i64,) = count
        .build_query_as()
        .fetch_one(&state.db)
        .await
        .or_fail(FAIL)?;

    let cards = with_owners(&state, &dogs, Some(dog_keys::CARD), user_keys::OWNER_CARD)
        .await
        .or_fail(FAIL)?;
    Ok(success(json!({
        "dogs": cards,
        "total": total,
        "page": page.page,
        "totalPages": pagination::total_pages(total, page.limit),
    })))
}

pub async fn mine(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to fetch your dogs";
    let dogs: Vec<Dog> = sqlx::query_as(&format!(
        r#"SELECT {DOG_COLS} FROM dogs WHERE "ownerId" = $1 ORDER BY "createdAt" DESC"#
    ))
    .bind(&user.id)
    .fetch_all(&state.db)
    .await
    .or_fail(FAIL)?;
    let dogs: Vec<Dog> = dogs.into_iter().map(Dog::with_age).collect();
    let json = with_owners(&state, &dogs, None, user_keys::OWNER_STD)
        .await
        .or_fail(FAIL)?;
    Ok(success(json!({ "total": json.len(), "dogs": json })))
}

/// Reviews for a dog, newest first, each with its reviewer
pub async fn reviews_json(state: &AppState, dog_id: &str) -> sqlx::Result<Vec<Value>> {
    let reviews: Vec<crate::models::Review> = sqlx::query_as(
        r#"SELECT id, rating, comment, "dogId", "reviewerId", "createdAt" FROM reviews WHERE "dogId" = $1 ORDER BY "createdAt" DESC"#,
    )
    .bind(dog_id)
    .fetch_all(&state.db)
    .await?;
    let ids: Vec<String> = reviews.iter().map(|r| r.reviewer_id.clone()).collect();
    let reviewers = find_users(&state.db, &ids).await?;
    Ok(reviews
        .iter()
        .map(|r| {
            with(
                to_json(r),
                "reviewer",
                owner_json(reviewers.get(&r.reviewer_id), user_keys::REVIEWER),
            )
        })
        .collect())
}

pub async fn get_one(
    State(state): State<AppState>,
    MaybeUser(user): MaybeUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to fetch dog";
    let dog = find_dog(&state.db, &id)
        .await
        .or_fail(FAIL)?
        .ok_or_else(not_found)?;

    // Non-ACTIVE listings are only visible to their owner and admins
    let owner_or_admin = user
        .as_ref()
        .is_some_and(|u| u.id == dog.owner_id || u.is_admin());
    if dog.status != "ACTIVE" && !owner_or_admin {
        return Err(not_found());
    }

    if !owner_or_admin {
        // Fire-and-forget: view counting must not delay the response
        let (db, id) = (state.db.clone(), id.clone());
        tokio::spawn(async move {
            if let Err(err) =
                sqlx::query(r#"UPDATE dogs SET views = views + 1, "updatedAt" = $2 WHERE id = $1"#)
                    .bind(&id)
                    .bind(now())
                    .execute(&db)
                    .await
            {
                tracing::warn!(error = %err, dog_id = %id, "View count update failed");
            }
        });
    }

    let owner = find_user(&state.db, &dog.owner_id).await.or_fail(FAIL)?;
    let reviews = reviews_json(&state, &dog.id).await.or_fail(FAIL)?;
    let json = with(
        with(
            to_json(&dog),
            "owner",
            owner_json(owner.as_ref(), user_keys::OWNER_DETAIL),
        ),
        "reviews",
        json!(reviews),
    );
    Ok(success(json!({ "dog": json })))
}

fn opt_str_eq(v: Option<&Value>, current: &Option<String>) -> bool {
    match (v, current) {
        (Some(Value::Null), None) => true,
        (Some(Value::String(s)), Some(c)) => s == c,
        _ => false,
    }
}

pub async fn update(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
    JsonBody(mut body): JsonBody,
) -> ApiResult<Json<Value>> {
    validation::update_dog(&mut body)?;
    const FAIL: &str = "Failed to update dog";

    let dog = find_dog(&state.db, &id)
        .await
        .or_fail(FAIL)?
        .ok_or_else(not_found)?;
    if dog.owner_id != user.id && !user.is_admin() {
        return Err(forbidden());
    }
    let b: &Body = &body;
    let s = |k: &str| b.get(k).and_then(Value::as_str);
    let has = |k: &str| b.contains_key(k);
    let t = |k: &str| truthy(b.get(k));

    let parse_coord = |k: &str| -> Result<Option<f64>, InvalidInput> {
        if t(k) {
            js::finite(js::parse_float(b.get(k))).map(Some)
        } else {
            Ok(None)
        }
    };
    let mut new_lat = if has("latitude") {
        Some(parse_coord("latitude").or_fail(FAIL)?)
    } else {
        None
    };
    let mut new_lng = if has("longitude") {
        Some(parse_coord("longitude").or_fail(FAIL)?)
    } else {
        None
    };

    let location_changed = (t("city") && s("city") != Some(dog.city.as_str()))
        || (t("county") && s("county") != Some(dog.county.as_str()))
        || (has("address") && !opt_str_eq(b.get("address"), &dog.address))
        || (has("postcode") && !opt_str_eq(b.get("postcode"), &dog.postcode));

    if location_changed && !has("latitude") && !has("longitude") {
        let address = if has("address") {
            s("address")
        } else {
            dog.address.as_deref()
        };
        let city = s("city").filter(|_| t("city")).unwrap_or(&dog.city);
        let county = s("county").filter(|_| t("county")).unwrap_or(&dog.county);
        let postcode = if has("postcode") {
            s("postcode")
        } else {
            dog.postcode.as_deref()
        };
        let country = s("country")
            .filter(|_| t("country"))
            .unwrap_or(&dog.country);
        if let Some((lat, lng)) =
            locate(&state, address, city, Some(county), postcode, country).await
        {
            new_lat = Some(Some(lat));
            new_lng = Some(Some(lng));
        }
    }

    let mut qb = QueryBuilder::new(r#"UPDATE dogs SET "updatedAt" = "#);
    qb.push_bind(now());
    macro_rules! set {
        ($col:expr, $val:expr) => {{
            qb.push(concat!(", ", $col, " = ")).push_bind($val);
        }};
    }

    if t("name") {
        set!("name", js::string(b.get("name")).or_fail(FAIL)?);
    }
    if t("breed") {
        set!("breed", js::string(b.get("breed")).or_fail(FAIL)?);
    }
    if t("gender") {
        set!("gender", js::to_string(b.get("gender")).to_uppercase());
        qb.push(r#"::"Gender""#);
    }
    if t("dateOfBirth") {
        set!(
            r#""dateOfBirth""#,
            js::parse_date(b.get("dateOfBirth")).or_fail(FAIL)?
        );
    }
    if has("weight") {
        set!(
            "weight",
            js::finite(js::parse_float(b.get("weight"))).or_fail(FAIL)?
        );
    }
    if t("color") {
        set!("color", js::string(b.get("color")).or_fail(FAIL)?);
    }
    if t("description") {
        set!(
            "description",
            js::string(b.get("description")).or_fail(FAIL)?
        );
    }

    let images = if t("images") {
        Some(js::string_array(b.get("images")).or_fail(FAIL)?)
    } else {
        None
    };
    if has("mainImage") {
        // Explicit value (including null) wins
        let main = match b.get("mainImage") {
            Some(Value::Null) => None,
            v => Some(js::string(v).or_fail(FAIL)?),
        };
        set!(r#""mainImage""#, main);
    } else if let (Some(imgs), Some(current)) = (&images, &dog.main_image) {
        // The main image was removed: fall back to the first remaining image
        if !current.is_empty() && !imgs.contains(current) {
            set!(r#""mainImage""#, imgs.first().cloned());
        }
    }
    if let Some(imgs) = images {
        set!("images", imgs);
    }

    for (key, col) in [
        ("vaccinated", "vaccinated"),
        ("neutered", "neutered"),
        ("registered", "registered"),
        ("available", "available"),
        ("studFeeNegotiable", r#""studFeeNegotiable""#),
    ] {
        if has(key) {
            qb.push(format!(", {col} = ")).push_bind(t(key));
        }
    }
    for (key, col) in [
        ("vetName", r#""vetName""#),
        ("vetContact", r#""vetContact""#),
        ("medicalHistory", r#""medicalHistory""#),
        ("registrationNumber", r#""registrationNumber""#),
        ("registry", "registry"),
        ("sire", "sire"),
        ("dam", "dam"),
        ("address", "address"),
        ("postcode", "postcode"),
    ] {
        if has(key) {
            qb.push(format!(", {col} = "))
                .push_bind(js::opt_string(b.get(key)).or_fail(FAIL)?);
        }
    }
    if has("studFee") {
        let fee = if t("studFee") {
            Some(js::finite(js::parse_float(b.get("studFee"))).or_fail(FAIL)?)
        } else {
            None
        };
        set!(r#""studFee""#, fee);
    }
    if has("previousLitters") {
        set!(
            r#""previousLitters""#,
            int_or_zero(b.get("previousLitters")).or_fail(FAIL)?
        );
    }
    if t("temperament") {
        set!(
            "temperament",
            js::string_array(b.get("temperament")).or_fail(FAIL)?
        );
    }
    if t("city") {
        set!("city", js::string(b.get("city")).or_fail(FAIL)?);
    }
    if t("county") {
        set!("county", js::string(b.get("county")).or_fail(FAIL)?);
    }
    if t("country") {
        set!("country", js::string(b.get("country")).or_fail(FAIL)?);
    }
    if let Some(lat) = new_lat {
        set!("latitude", lat);
    }
    if let Some(lng) = new_lng {
        set!("longitude", lng);
    }

    // Only admins change moderation status — otherwise owners could
    // self-approve. A rejected listing edited by its owner is resubmitted.
    let status = s("status").filter(|st| ["ACTIVE", "INACTIVE", "PENDING"].contains(st));
    if let (true, Some(status)) = (user.is_admin(), status) {
        set!("status", status.to_string());
        qb.push(r#"::"Status""#);
    } else if dog.status == "INACTIVE" && !user.is_admin() {
        qb.push(r#", status = 'PENDING', "rejectionReason" = NULL"#);
    }

    qb.push(" WHERE id = ").push_bind(&id);
    qb.build().execute(&state.db).await.or_fail(FAIL)?;

    let updated = find_dog(&state.db, &id)
        .await
        .or_fail(FAIL)?
        .ok_or("missing")
        .or_fail(FAIL)?;
    let json = with_owners(
        &state,
        std::slice::from_ref(&updated),
        None,
        user_keys::OWNER_STD,
    )
    .await
    .or_fail(FAIL)?;
    Ok(success(json!({ "dog": json[0] })))
}

pub async fn delete(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to delete dog";
    let dog = find_dog(&state.db, &id)
        .await
        .or_fail(FAIL)?
        .ok_or_else(not_found)?;
    if dog.owner_id != user.id && !user.is_admin() {
        return Err(forbidden());
    }
    sqlx::query("DELETE FROM dogs WHERE id = $1")
        .bind(&id)
        .execute(&state.db)
        .await
        .or_fail(FAIL)?;
    Ok(success(json!({ "message": "Dog deleted successfully" })))
}

pub async fn upload_images(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
    req: Request,
) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to upload images";
    // Files are parsed before anything else, as multer ran ahead of the handler
    let files = read_images(req, &state, "images", 10).await?;
    if files.is_empty() {
        return Err(ApiError::bare(StatusCode::BAD_REQUEST, "No files uploaded"));
    }

    let dog = find_dog(&state.db, &id)
        .await
        .or_fail(FAIL)?
        .ok_or_else(not_found)?;
    if dog.owner_id != user.id && !user.is_admin() {
        return Err(forbidden());
    }

    let uploads = files.into_iter().map(|f| {
        cloudinary::upload(
            &state.http,
            &state.config.cloudinary,
            f.bytes,
            "dogmate/dogs",
        )
    });
    let urls: Vec<String> = futures::future::try_join_all(uploads).await.or_fail(FAIL)?;

    let mut images = dog.images.clone();
    images.extend(urls.iter().cloned());
    let main_image = if dog.images.is_empty() {
        urls.first().cloned()
    } else {
        dog.main_image.clone()
    };
    sqlx::query(r#"UPDATE dogs SET images = $1, "mainImage" = $2, "updatedAt" = $3 WHERE id = $4"#)
        .bind(&images)
        .bind(main_image)
        .bind(now())
        .bind(&id)
        .execute(&state.db)
        .await
        .or_fail(FAIL)?;

    let updated = find_dog(&state.db, &id)
        .await
        .or_fail(FAIL)?
        .ok_or("missing")
        .or_fail(FAIL)?;
    let json = with_owners(
        &state,
        std::slice::from_ref(&updated),
        None,
        user_keys::OWNER_STD,
    )
    .await
    .or_fail(FAIL)?;
    Ok(success(json!({ "images": urls, "dog": json[0] })))
}
