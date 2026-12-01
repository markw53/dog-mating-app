use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use fancy_regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

use super::success;
use crate::{
    error::{ApiError, ApiResult, OrFail},
    http::extract::{AuthUser, JsonBody},
    js::now,
    models::new_id,
    state::AppState,
};

static EXPO_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^Expo(nent)?PushToken\[.+\]$").unwrap());

/// Whether push is configured, plus the public VAPID key browsers need
pub async fn config(State(state): State<AppState>, _: AuthUser) -> Json<Value> {
    success(json!({
        "enabled": state.config.vapid.is_some(),
        "publicKey": state.config.vapid.as_ref().map(|v| v.public_key.clone()),
    }))
}

pub async fn subscribe(
    State(state): State<AppState>,
    user: AuthUser,
    JsonBody(body): JsonBody,
) -> ApiResult<impl IntoResponse> {
    let endpoint = body
        .get("endpoint")
        .and_then(Value::as_str)
        .filter(|e| e.starts_with("https://"));
    let keys = body.get("keys");
    let p256dh = keys.and_then(|k| k.get("p256dh")).and_then(Value::as_str);
    let auth = keys.and_then(|k| k.get("auth")).and_then(Value::as_str);
    let (Some(endpoint), Some(p256dh), Some(auth)) = (endpoint, p256dh, auth) else {
        return Err(ApiError::fail(
            StatusCode::BAD_REQUEST,
            "Invalid subscription",
        ));
    };

    // A browser re-subscribing (or another account on it) reuses the
    // endpoint — always attach it to the current user
    sqlx::query(
        r#"INSERT INTO push_subscriptions (id, endpoint, p256dh, auth, "userId", "createdAt") VALUES ($1, $2, $3, $4, $5, $6)
           ON CONFLICT (endpoint) DO UPDATE SET p256dh = EXCLUDED.p256dh, auth = EXCLUDED.auth, "userId" = EXCLUDED."userId""#,
    )
    .bind(new_id())
    .bind(endpoint)
    .bind(p256dh)
    .bind(auth)
    .bind(&user.id)
    .bind(now())
    .execute(&state.db)
    .await
    .or_fail("Failed to save subscription")?;

    Ok((StatusCode::CREATED, success(json!({}))))
}

pub async fn unsubscribe(
    State(state): State<AppState>,
    user: AuthUser,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<Value>> {
    let Some(endpoint) = body.get("endpoint").and_then(Value::as_str) else {
        return Err(ApiError::fail(
            StatusCode::BAD_REQUEST,
            "Endpoint is required",
        ));
    };
    // Scoped to the caller so nobody can remove another user's subscription
    sqlx::query(r#"DELETE FROM push_subscriptions WHERE endpoint = $1 AND "userId" = $2"#)
        .bind(endpoint)
        .bind(&user.id)
        .execute(&state.db)
        .await
        .or_fail("Failed to remove subscription")?;
    Ok(success(json!({})))
}

pub async fn register_device(
    State(state): State<AppState>,
    user: AuthUser,
    JsonBody(body): JsonBody,
) -> ApiResult<impl IntoResponse> {
    let Some(token) = body
        .get("token")
        .and_then(Value::as_str)
        .filter(|t| EXPO_TOKEN.is_match(t).unwrap_or(false))
    else {
        return Err(ApiError::fail(
            StatusCode::BAD_REQUEST,
            "Invalid device token",
        ));
    };
    sqlx::query(
        r#"INSERT INTO device_push_tokens (id, token, "userId", "createdAt") VALUES ($1, $2, $3, $4)
           ON CONFLICT (token) DO UPDATE SET "userId" = EXCLUDED."userId""#,
    )
    .bind(new_id())
    .bind(token)
    .bind(&user.id)
    .bind(now())
    .execute(&state.db)
    .await
    .or_fail("Failed to save device token")?;
    Ok((StatusCode::CREATED, success(json!({}))))
}

pub async fn remove_device(
    State(state): State<AppState>,
    user: AuthUser,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<Value>> {
    let Some(token) = body.get("token").and_then(Value::as_str) else {
        return Err(ApiError::fail(StatusCode::BAD_REQUEST, "Token is required"));
    };
    sqlx::query(r#"DELETE FROM device_push_tokens WHERE token = $1 AND "userId" = $2"#)
        .bind(token)
        .bind(&user.id)
        .execute(&state.db)
        .await
        .or_fail("Failed to remove device token")?;
    Ok(success(json!({})))
}
