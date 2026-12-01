use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde_json::{Value, json};
use sqlx::{Postgres, QueryBuilder};

use super::{Query, contains_pattern, param, success, to_json, with};
use crate::{
    error::{ApiError, ApiResult, OrFail},
    js::{parse_int_str, pick},
    models::{BREED_COLS, Breed, DOG_COLS, Dog, dog_keys},
    services::pagination,
    state::AppState,
};

pub async fn list(State(state): State<AppState>, q: Query) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to fetch breeds";
    let page = pagination::parse(param(&q, "page"), param(&q, "limit"), 50, 300);

    let filters = |qb: &mut QueryBuilder<'_, Postgres>| {
        qb.push(" WHERE true");
        if let Some(kind) = param(&q, "type").filter(|t| *t != "all") {
            qb.push(" AND type = ").push_bind(kind.to_string());
        }
        if let Some(size) = param(&q, "size").filter(|s| *s != "all") {
            qb.push(" AND size ILIKE ")
                .push_bind(contains_pattern(size));
        }
    };

    // Allow-listed sort columns only — the value is interpolated into SQL
    let sort = match q.get("sortBy").map(String::as_str).unwrap_or("name") {
        "type" => "type",
        "size" => "size",
        "createdAt" => r#""createdAt""#,
        _ => "name",
    };
    let order = if q.get("order").map(String::as_str) == Some("desc") {
        "DESC"
    } else {
        "ASC"
    };

    let mut qb = QueryBuilder::new(format!("SELECT {BREED_COLS} FROM breeds"));
    filters(&mut qb);
    qb.push(format!(" ORDER BY {sort} {order} LIMIT "))
        .push_bind(page.limit)
        .push(" OFFSET ")
        .push_bind(page.skip);
    let breeds: Vec<Breed> = qb
        .build_query_as()
        .fetch_all(&state.db)
        .await
        .or_fail(FAIL)?;

    let mut count = QueryBuilder::new("SELECT COUNT(*) FROM breeds");
    filters(&mut count);
    let (total,): (i64,) = count
        .build_query_as()
        .fetch_one(&state.db)
        .await
        .or_fail(FAIL)?;

    Ok(success(json!({
        "data": breeds,
        "pagination": {
            "page": page.page,
            "limit": page.limit,
            "total": total,
            "totalPages": pagination::total_pages(total, page.limit),
        },
    })))
}

pub async fn types(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to fetch breed types";
    let types: Vec<(String, i64)> =
        sqlx::query_as("SELECT type, COUNT(type) FROM breeds GROUP BY type ORDER BY type ASC")
            .fetch_all(&state.db)
            .await
            .or_fail(FAIL)?;
    let sizes: Vec<(Option<String>, i64)> =
        sqlx::query_as("SELECT size, COUNT(size) FROM breeds GROUP BY size ORDER BY size ASC")
            .fetch_all(&state.db)
            .await
            .or_fail(FAIL)?;

    let types: Vec<Value> = types
        .into_iter()
        .map(|(name, count)| json!({ "name": name, "count": count }))
        .collect();
    let sizes: Vec<Value> = sizes
        .into_iter()
        .filter_map(|(name, count)| {
            name.filter(|n| !n.is_empty())
                .map(|n| json!({ "name": n, "count": count }))
        })
        .collect();
    Ok(success(
        json!({ "data": { "types": types, "sizes": sizes } }),
    ))
}

pub async fn search(State(state): State<AppState>, q: Query) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to search breeds";
    let term = q.get("q").map(|s| s.trim()).unwrap_or("");
    if term.is_empty() {
        return Err(ApiError::fail(
            StatusCode::BAD_REQUEST,
            "Search query is required",
        ));
    }

    // Math.min(parseInt(limit), 50): NaN was a Prisma error; a negative take
    // reads from the end of the ordering
    let limit = parse_int_str(q.get("limit").map(String::as_str).unwrap_or("20"))
        .ok_or("limit is NaN")
        .or_fail(FAIL)?
        .min(50);
    let (direction, take) = if limit < 0 {
        ("DESC", -limit)
    } else {
        ("ASC", limit)
    };

    let pattern = contains_pattern(term);
    let mut breeds: Vec<Breed> = sqlx::query_as(&format!(
        r#"SELECT {BREED_COLS} FROM breeds
           WHERE name ILIKE $1 OR type ILIKE $1 OR "kennelClubCategory" ILIKE $1 OR temperament ILIKE $1
              OR $2 = ANY("searchKeywords")
           ORDER BY name {direction} LIMIT $3"#
    ))
    .bind(&pattern)
    .bind(term.to_lowercase())
    .bind(take)
    .fetch_all(&state.db)
    .await
    .or_fail(FAIL)?;
    if limit < 0 {
        breeds.reverse();
    }

    Ok(success(json!({ "total": breeds.len(), "data": breeds })))
}

pub async fn by_slug(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to fetch breed";
    let breed: Breed = sqlx::query_as(&format!("SELECT {BREED_COLS} FROM breeds WHERE slug = $1"))
        .bind(&slug)
        .fetch_optional(&state.db)
        .await
        .or_fail(FAIL)?
        .ok_or_else(|| ApiError::fail(StatusCode::NOT_FOUND, "Breed not found"))?;

    let dogs: Vec<Dog> = sqlx::query_as(&format!(
        r#"SELECT {DOG_COLS} FROM dogs WHERE "breedId" = $1 AND status = 'ACTIVE' ORDER BY "createdAt" DESC LIMIT 10"#
    ))
    .bind(&breed.id)
    .fetch_all(&state.db)
    .await
    .or_fail(FAIL)?;
    let dogs: Vec<Value> = dogs
        .into_iter()
        .map(|d| pick(to_json(&d.with_age()), dog_keys::BREED_LISTING))
        .collect();

    Ok(success(
        json!({ "data": with(to_json(&breed), "dogs", json!(dogs)) }),
    ))
}
