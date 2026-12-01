use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde_json::{Map, Value, json};

use super::{Query, param, success, to_json};
use crate::{
    error::{ApiError, ApiResult},
    http::extract::AuthUser,
    js::{format_ts, js_round, pick},
    models::{DOG_COLS, Dog, find_dog, find_users, user_keys},
    services::{
        matching::{MatchCriteria, distance_km, score},
        pagination,
    },
    state::AppState,
};

const NEARBY_RADIUS_KM: f64 = 50.0;

/// Candidate pool: opposite gender, live, available, intact, another owner's
const CANDIDATES: &str = r#"FROM dogs WHERE id <> $1 AND "ownerId" <> $2 AND status = 'ACTIVE' AND available = true
    AND gender = $3::"Gender" AND neutered = false"#;

fn opposite(gender: &str) -> &'static str {
    if gender == "MALE" { "FEMALE" } else { "MALE" }
}

/// Load the dog and check the caller may see its matches
async fn source_dog(
    state: &AppState,
    user: &AuthUser,
    id: &str,
    forbidden: &str,
) -> ApiResult<Dog> {
    let err = |e: sqlx::Error| {
        ApiError::unexpected(
            StatusCode::INTERNAL_SERVER_ERROR,
            e,
            state.config.is_production,
        )
    };
    let dog = find_dog(&state.db, id)
        .await
        .map_err(err)?
        .ok_or_else(|| ApiError::bare(StatusCode::NOT_FOUND, "Dog not found"))?;
    if dog.owner_id != user.id && !user.is_admin() {
        return Err(ApiError::bare(StatusCode::FORBIDDEN, forbidden));
    }
    Ok(dog)
}

fn criteria(dog: &Dog) -> MatchCriteria<'_> {
    MatchCriteria {
        breed: &dog.breed,
        gender: &dog.gender,
        age: dog.age,
        location: dog.coords(),
        temperament: &dog.temperament,
        vaccinated: dog.vaccinated,
        neutered: dog.neutered,
    }
}

pub async fn find(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
    q: Query,
) -> ApiResult<Json<Value>> {
    let err = |e: sqlx::Error| {
        ApiError::unexpected(
            StatusCode::INTERNAL_SERVER_ERROR,
            e,
            state.config.is_production,
        )
    };
    // Floors limit at 1 and caps it, so garbage can't become a negative slice
    let limit = pagination::parse(None, param(&q, "limit"), 10, 50).limit as usize;
    let min_score = pagination::int_or(q.get("minScore").map(String::as_str), 30);

    let source = source_dog(
        &state,
        &user,
        &id,
        "Not authorized to view matches for this dog",
    )
    .await?;

    let candidates: Vec<Dog> = sqlx::query_as(&format!("SELECT {DOG_COLS} {CANDIDATES}"))
        .bind(&source.id)
        .bind(&source.owner_id)
        .bind(opposite(&source.gender))
        .fetch_all(&state.db)
        .await
        .map_err(err)?;
    let candidates: Vec<Dog> = candidates.into_iter().map(Dog::with_age).collect();
    let owner_ids: Vec<String> = candidates.iter().map(|d| d.owner_id.clone()).collect();
    let owners = find_users(&state.db, &owner_ids).await.map_err(err)?;

    let mut matches: Vec<(i64, Value)> = candidates
        .iter()
        .map(|dog| {
            let m = score(&criteria(&source), &criteria(dog));

            let mut location = Map::new();
            location.insert("city".into(), json!(dog.city));
            location.insert("state".into(), json!(dog.county));
            location.insert("zipCode".into(), json!(dog.postcode));
            location.insert("country".into(), json!(dog.country));
            if let Some((lat, lng)) = dog.coords() {
                location.insert("coordinates".into(), json!({ "lat": lat, "lng": lng }));
            }

            let mut entry = json!({
                "dog": {
                    "id": dog.id,
                    "_id": dog.id,
                    "name": dog.name,
                    "breed": dog.breed,
                    "gender": dog.gender.to_lowercase(),
                    "dateOfBirth": format_ts(&dog.date_of_birth),
                    "age": dog.age,
                    "images": dog.images,
                    "mainImage": dog.main_image,
                    "vaccinated": dog.vaccinated,
                    "neutered": dog.neutered,
                    "temperament": dog.temperament,
                    "status": dog.status.to_lowercase(),
                    "ownerId": dog.owner_id,
                    "createdAt": format_ts(&dog.created_at),
                    "location": location,
                    "breeding": {
                        "available": dog.available,
                        "studFee": dog.stud_fee,
                        "studFeeNegotiable": dog.stud_fee_negotiable,
                        "previousLitters": dog.previous_litters,
                    },
                    "owner": owners.get(&dog.owner_id).map(|o| pick(to_json(o), user_keys::OWNER_CARD)),
                },
                "matchScore": m.score,
                "matchReasons": m.reasons,
            });
            // Omitted entirely (not null) when either dog has no location
            if let Some(d) = m.distance {
                entry["distance"] = json!(d);
            }
            (m.score, entry)
        })
        .filter(|(s, _)| *s >= min_score)
        .collect();
    // Stable sort, best first
    matches.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let matches: Vec<Value> = matches.into_iter().take(limit).map(|(_, v)| v).collect();

    Ok(success(json!({
        "sourceDog": {
            "id": source.id,
            "name": source.name,
            "breed": source.breed,
            "gender": source.gender.to_lowercase(),
            "age": source.age,
        },
        "total": matches.len(),
        "matches": matches,
    })))
}

pub async fn stats(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let err = |e: sqlx::Error| {
        ApiError::unexpected(
            StatusCode::INTERNAL_SERVER_ERROR,
            e,
            state.config.is_production,
        )
    };
    let source = source_dog(&state, &user, &id, "Not authorized").await?;
    let gender = opposite(&source.gender);

    let (total, same_breed): (i64, i64) = sqlx::query_as(&format!(
        r#"SELECT COUNT(*), COUNT(*) FILTER (WHERE breed = $4) {CANDIDATES}"#
    ))
    .bind(&source.id)
    .bind(&source.owner_id)
    .bind(gender)
    .bind(&source.breed)
    .fetch_one(&state.db)
    .await
    .map_err(err)?;

    // "Nearby" means within the radius, not merely "has coordinates"
    let nearby = match source.coords() {
        Some((lat, lng)) => {
            let coords: Vec<(f64, f64)> = sqlx::query_as(&format!(
                "SELECT latitude, longitude {CANDIDATES} AND latitude IS NOT NULL AND longitude IS NOT NULL"
            ))
            .bind(&source.id)
            .bind(&source.owner_id)
            .bind(gender)
            .fetch_all(&state.db)
            .await
            .map_err(err)?;
            coords
                .iter()
                .filter(|(la, lo)| distance_km(lat, lng, *la, *lo) <= NEARBY_RADIUS_KM)
                .count()
        }
        None => 0,
    };

    let compatibility = if total > 0 {
        js_round(same_breed as f64 / total as f64 * 100.0) as i64
    } else {
        0
    };
    Ok(success(json!({
        "stats": {
            "totalPotential": total,
            "sameBreed": same_breed,
            "nearby": nearby,
            "breedCompatibility": compatibility,
        }
    })))
}
