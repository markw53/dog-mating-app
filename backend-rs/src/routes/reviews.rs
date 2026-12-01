use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
};
use serde_json::{Value, json};

use super::{dogs::reviews_json, success, to_json, with};
use crate::{
    error::{ApiError, ApiResult, OrFail},
    http::extract::{AuthUser, JsonBody},
    js::{self, js_round, now, pick},
    models::{Review, find_dog, find_user, new_id, user_keys},
    state::AppState,
    validation,
};

pub async fn create(
    State(state): State<AppState>,
    user: AuthUser,
    JsonBody(mut body): JsonBody,
) -> ApiResult<impl IntoResponse> {
    validation::review(&mut body)?;
    const FAIL: &str = "Failed to create review";
    let dog_id = js::string(body.get("dogId")).or_fail(FAIL)?;

    let dog = find_dog(&state.db, &dog_id)
        .await
        .or_fail(FAIL)?
        .ok_or_else(|| ApiError::bare(StatusCode::NOT_FOUND, "Dog not found"))?;
    if dog.owner_id == user.id {
        return Err(ApiError::bare(
            StatusCode::BAD_REQUEST,
            "You cannot review your own dog",
        ));
    }

    let existing: Option<(String,)> =
        sqlx::query_as(r#"SELECT id FROM reviews WHERE "dogId" = $1 AND "reviewerId" = $2"#)
            .bind(&dog_id)
            .bind(&user.id)
            .fetch_optional(&state.db)
            .await
            .or_fail(FAIL)?;
    if existing.is_some() {
        return Err(ApiError::bare(
            StatusCode::BAD_REQUEST,
            "You have already reviewed this dog",
        ));
    }

    let rating = js::parse_int(body.get("rating"))
        .ok_or("NaN rating")
        .or_fail(FAIL)?;
    let review: Review = sqlx::query_as(
        r#"INSERT INTO reviews (id, "dogId", "reviewerId", rating, comment, "createdAt") VALUES ($1, $2, $3, $4, $5, $6)
           RETURNING id, rating, comment, "dogId", "reviewerId", "createdAt""#,
    )
    .bind(new_id())
    .bind(&dog_id)
    .bind(&user.id)
    .bind(rating as i32)
    .bind(js::string(body.get("comment")).or_fail(FAIL)?)
    .bind(now())
    .fetch_one(&state.db)
    .await
    .or_fail(FAIL)?;

    let reviewer = find_user(&state.db, &user.id).await.or_fail(FAIL)?;
    let reviewer = reviewer
        .map(|r| pick(to_json(&r), user_keys::REVIEWER))
        .unwrap_or(Value::Null);
    Ok((
        StatusCode::CREATED,
        success(json!({ "review": with(to_json(&review), "reviewer", reviewer) })),
    ))
}

pub async fn for_dog(
    State(state): State<AppState>,
    Path(dog_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let reviews = reviews_json(&state, &dog_id)
        .await
        .or_fail("Failed to fetch reviews")?;
    let total = reviews.len();
    let avg = if total > 0 {
        reviews
            .iter()
            .map(|r| r["rating"].as_f64().unwrap_or(0.0))
            .sum::<f64>()
            / total as f64
    } else {
        0.0
    };
    Ok(success(json!({
        "reviews": reviews,
        "stats": { "total": total, "avgRating": js_round(avg * 10.0) / 10.0 },
    })))
}
