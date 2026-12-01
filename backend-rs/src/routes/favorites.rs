use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde_json::{Value, json};

use super::{dogs::with_owners, success};
use crate::{
    error::{ApiError, ApiResult, OrFail},
    http::extract::AuthUser,
    js::now,
    models::{DOG_COLS, Dog, dog_keys, find_dog, new_id, user_keys},
    state::AppState,
};

/// Save if not saved, unsave if saved. The Dog.favorites counter changes in
/// the same transaction so it can't drift from the join table.
pub async fn toggle(
    State(state): State<AppState>,
    user: AuthUser,
    Path(dog_id): Path<String>,
) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to update favourite";
    let not_found = || ApiError::fail(StatusCode::NOT_FOUND, "Dog not found");
    let dog = find_dog(&state.db, &dog_id)
        .await
        .or_fail(FAIL)?
        .ok_or_else(not_found)?;
    if dog.status != "ACTIVE" {
        return Err(not_found());
    }

    let mut tx = state.db.begin().await.or_fail(FAIL)?;
    let removed = sqlx::query(r#"DELETE FROM favorites WHERE "userId" = $1 AND "dogId" = $2"#)
        .bind(&user.id)
        .bind(&dog_id)
        .execute(&mut *tx)
        .await
        .or_fail(FAIL)?
        .rows_affected()
        > 0;

    let delta = if removed {
        -1
    } else {
        sqlx::query(
            r#"INSERT INTO favorites (id, "userId", "dogId", "createdAt") VALUES ($1, $2, $3, $4)"#,
        )
        .bind(new_id())
        .bind(&user.id)
        .bind(&dog_id)
        .bind(now())
        .execute(&mut *tx)
        .await
        .or_fail(FAIL)?;
        1
    };
    let (count,): (i32,) =
        sqlx::query_as(r#"UPDATE dogs SET favorites = favorites + $1, "updatedAt" = $2 WHERE id = $3 RETURNING favorites"#)
            .bind(delta)
            .bind(now())
            .bind(&dog_id)
            .fetch_one(&mut *tx)
            .await
            .or_fail(FAIL)?;
    tx.commit().await.or_fail(FAIL)?;

    Ok(success(
        json!({ "favorited": !removed, "count": count.max(0) }),
    ))
}

/// Saved dogs as cards, most recently saved first. Dogs no longer ACTIVE
/// are left out rather than shown as dead cards.
pub async fn list(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to fetch favourites";
    // The subquery exposes only dogId/saved_at, so DOG_COLS stays unambiguous
    let dogs: Vec<Dog> = sqlx::query_as(&format!(
        r#"SELECT {DOG_COLS} FROM dogs
           JOIN (SELECT "dogId", "createdAt" AS saved_at FROM favorites WHERE "userId" = $1) f ON f."dogId" = dogs.id
           WHERE status = 'ACTIVE' ORDER BY f.saved_at DESC"#
    ))
    .bind(&user.id)
    .fetch_all(&state.db)
    .await
    .or_fail(FAIL)?;
    let dogs: Vec<Dog> = dogs.into_iter().map(Dog::with_age).collect();
    let cards = with_owners(
        &state,
        &dogs,
        Some(dog_keys::FAVORITE_CARD),
        user_keys::OWNER_CARD,
    )
    .await
    .or_fail(FAIL)?;
    Ok(success(json!({ "total": cards.len(), "dogs": cards })))
}

pub async fn ids(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    let ids: Vec<(String,)> =
        sqlx::query_as(r#"SELECT "dogId" FROM favorites WHERE "userId" = $1"#)
            .bind(&user.id)
            .fetch_all(&state.db)
            .await
            .or_fail("Failed to fetch favourites")?;
    Ok(success(
        json!({ "ids": ids.into_iter().map(|(id,)| id).collect::<Vec<_>>() }),
    ))
}
