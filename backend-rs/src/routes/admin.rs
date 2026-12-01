use axum::{
    Json,
    extract::{Path, State},
};
use serde_json::{Value, json};
use std::collections::HashMap;

use super::{dogs::with_owners, success, to_json};
use crate::{
    error::{ApiResult, OrFail},
    http::extract::{AdminUser, JsonBody},
    js::{self, now, pick},
    models::{DOG_COLS, Dog, USER_COLS, User, user_keys},
    services::push::{PushPayload, push_to_user},
    state::AppState,
};

pub async fn pending(State(state): State<AppState>, _: AdminUser) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to fetch pending dogs";
    let dogs: Vec<Dog> = sqlx::query_as(&format!(
        r#"SELECT {DOG_COLS} FROM dogs WHERE status = 'PENDING' ORDER BY "createdAt" DESC"#
    ))
    .fetch_all(&state.db)
    .await
    .or_fail(FAIL)?;
    let dogs: Vec<Dog> = dogs.into_iter().map(Dog::with_age).collect();
    let json = with_owners(&state, &dogs, None, user_keys::OWNER_ADMIN)
        .await
        .or_fail(FAIL)?;
    Ok(success(json!({ "dogs": json })))
}

async fn set_status(
    state: &AppState,
    id: &str,
    status: &str,
    reason: Option<String>,
) -> anyhow::Result<Dog> {
    let dog: Option<Dog> = sqlx::query_as(&format!(
        r#"UPDATE dogs SET status = $1::"Status", "rejectionReason" = $2, "updatedAt" = $3 WHERE id = $4 RETURNING {DOG_COLS}"#
    ))
    .bind(status)
    .bind(reason)
    .bind(now())
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    // Prisma's update() threw on a missing row, which surfaced as a 500
    dog.map(Dog::with_age)
        .ok_or_else(|| anyhow::anyhow!("Record to update not found"))
}

fn data(dog_id: &str) -> Option<HashMap<String, String>> {
    Some(HashMap::from([("dogId".to_string(), dog_id.to_string())]))
}

pub async fn approve(
    State(state): State<AppState>,
    _: AdminUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let dog = set_status(&state, &id, "ACTIVE", None)
        .await
        .or_fail("Failed to approve dog")?;
    push_to_user(
        &state,
        &dog.owner_id,
        PushPayload {
            title: "Listing approved 🎉".into(),
            body: format!("{} is now live and visible to other owners", dog.name),
            url: Some(format!("/dogs/{}", dog.id)),
            data: data(&dog.id),
        },
    );
    Ok(success(json!({ "dog": to_json(&dog) })))
}

pub async fn reject(
    State(state): State<AppState>,
    _: AdminUser,
    Path(id): Path<String>,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<Value>> {
    let reason = body
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(|r| js::slice(r, 1000));

    let dog = set_status(&state, &id, "INACTIVE", reason.clone())
        .await
        .or_fail("Failed to reject dog")?;

    // Close the loop with the owner — a listing must never silently fail to appear
    push_to_user(
        &state,
        &dog.owner_id,
        PushPayload {
            title: format!("Listing for {} was not approved", dog.name),
            body: match &reason {
                Some(r) => format!("Reason: {}", js::slice(r, 100)),
                None => "Open your dashboard for details — you can edit and resubmit".into(),
            },
            url: Some("/dashboard".into()),
            data: data(&dog.id),
        },
    );
    Ok(success(json!({ "dog": to_json(&dog) })))
}

pub async fn users(State(state): State<AppState>, _: AdminUser) -> ApiResult<Json<Value>> {
    let users: Vec<User> = sqlx::query_as(&format!(
        r#"SELECT {USER_COLS} FROM users ORDER BY "createdAt" DESC"#
    ))
    .fetch_all(&state.db)
    .await
    .or_fail("Failed to fetch users")?;
    let users: Vec<Value> = users
        .iter()
        .map(|u| pick(to_json(u), user_keys::ADMIN_LIST))
        .collect();
    Ok(success(json!({ "users": users })))
}

pub async fn stats(State(state): State<AppState>, _: AdminUser) -> ApiResult<Json<Value>> {
    let (total_users, total_dogs, active_dogs, pending_dogs): (i64, i64, i64, i64) =
        sqlx::query_as(
            r#"SELECT (SELECT COUNT(*) FROM users),
                  (SELECT COUNT(*) FROM dogs),
                  (SELECT COUNT(*) FROM dogs WHERE status = 'ACTIVE'),
                  (SELECT COUNT(*) FROM dogs WHERE status = 'PENDING')"#,
        )
        .fetch_one(&state.db)
        .await
        .or_fail("Failed to fetch stats")?;
    Ok(success(json!({
        "stats": {
            "totalUsers": total_users,
            "totalDogs": total_dogs,
            "activeDogs": active_dogs,
            "pendingDogs": pending_dogs,
        }
    })))
}
