use axum::{
    Json,
    extract::{Request, State},
    http::StatusCode,
    response::IntoResponse,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::QueryBuilder;

use super::{success, to_json};
use crate::{
    auth::{hash_password, sign_token, verify_password},
    error::{ApiError, ApiResult, OrFail},
    http::extract::{AuthUser, JsonBody, read_images},
    js::{self, now, truthy},
    models::{PasswordResetToken, USER_COLS, User, find_user, new_id},
    services::{cloudinary, notify},
    state::AppState,
    validation,
};

const RESET_TOKEN_TTL: chrono::Duration = chrono::Duration::hours(1);

fn hash_reset_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

async fn find_by_email(state: &AppState, email: &str) -> sqlx::Result<Option<User>> {
    sqlx::query_as(&format!("SELECT {USER_COLS} FROM users WHERE email = $1"))
        .bind(email)
        .fetch_optional(&state.db)
        .await
}

pub async fn login(
    State(state): State<AppState>,
    JsonBody(mut body): JsonBody,
) -> ApiResult<Json<Value>> {
    validation::login(&mut body)?;
    const FAIL: &str = "Server error during login";

    if !truthy(body.get("email")) || !truthy(body.get("password")) {
        return Err(ApiError::fail(
            StatusCode::BAD_REQUEST,
            "Email and password are required",
        ));
    }
    let email = js::string(body.get("email")).or_fail(FAIL)?.to_lowercase();
    let password = js::string(body.get("password")).or_fail(FAIL)?;

    let invalid = || ApiError::fail(StatusCode::UNAUTHORIZED, "Invalid credentials");
    let user = find_by_email(&state, &email)
        .await
        .or_fail(FAIL)?
        .ok_or_else(invalid)?;
    if !verify_password(password, user.password.clone())
        .await
        .or_fail(FAIL)?
    {
        return Err(invalid());
    }

    let token = sign_token(&user.id, &state.config.jwt_secret);
    tracing::info!(user_id = %user.id, "User logged in");
    Ok(success(json!({ "token": token, "user": to_json(&user) })))
}

pub async fn register(
    State(state): State<AppState>,
    JsonBody(mut body): JsonBody,
) -> ApiResult<impl IntoResponse> {
    validation::register(&mut body)?;
    const FAIL: &str = "Server error during registration";

    if ["email", "password", "firstName", "lastName"]
        .iter()
        .any(|k| !truthy(body.get(*k)))
    {
        return Err(ApiError::fail(
            StatusCode::BAD_REQUEST,
            "All fields are required",
        ));
    }
    let email = js::string(body.get("email")).or_fail(FAIL)?.to_lowercase();
    let password = js::string(body.get("password")).or_fail(FAIL)?;
    if password.encode_utf16().count() < 8 {
        return Err(ApiError::fail(
            StatusCode::BAD_REQUEST,
            "Password must be at least 8 characters",
        ));
    }

    if find_by_email(&state, &email).await.or_fail(FAIL)?.is_some() {
        return Err(ApiError::fail(
            StatusCode::BAD_REQUEST,
            "Email already registered",
        ));
    }

    let hashed = hash_password(password).await.or_fail(FAIL)?;
    let ts = now();
    let user: User = sqlx::query_as(&format!(
        r#"INSERT INTO users (id, email, password, "firstName", "lastName", phone, country, role, verified, "createdAt", "updatedAt")
           VALUES ($1, $2, $3, $4, $5, $6, 'UK', 'USER', false, $7, $7)
           RETURNING {USER_COLS}"#
    ))
    .bind(new_id())
    .bind(&email)
    .bind(hashed)
    .bind(js::string(body.get("firstName")).or_fail(FAIL)?)
    .bind(js::string(body.get("lastName")).or_fail(FAIL)?)
    .bind(js::opt_string(body.get("phone")).or_fail(FAIL)?)
    .bind(ts)
    .fetch_one(&state.db)
    .await
    .or_fail(FAIL)?;

    let token = sign_token(&user.id, &state.config.jwt_secret);
    tracing::info!(user_id = %user.id, "User registered");
    notify::notify_admin(
        &state,
        "New user registered".into(),
        format!("{} {} ({})", user.first_name, user.last_name, user.email),
    );

    Ok((
        StatusCode::CREATED,
        success(json!({ "token": token, "user": to_json(&user) })),
    ))
}

pub async fn forgot_password(
    State(state): State<AppState>,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Server error";
    // Same response whether or not the email exists, so addresses can't be probed
    let generic =
        || success(json!({ "message": "If that email is registered, a reset link has been sent" }));

    if !truthy(body.get("email")) {
        return Err(ApiError::fail(StatusCode::BAD_REQUEST, "Email is required"));
    }
    // Lowercased only — not normalizeEmail()'d like login/register
    let email = js::to_string(body.get("email")).to_lowercase();
    let Some(user) = find_by_email(&state, &email).await.or_fail(FAIL)? else {
        return Ok(generic());
    };

    let token = hex::encode(rand::random::<[u8; 32]>());

    // One live token per user: a new link invalidates older ones
    let mut tx = state.db.begin().await.or_fail(FAIL)?;
    sqlx::query(r#"DELETE FROM password_reset_tokens WHERE "userId" = $1"#)
        .bind(&user.id)
        .execute(&mut *tx)
        .await
        .or_fail(FAIL)?;
    sqlx::query(
        r#"INSERT INTO password_reset_tokens (id, "tokenHash", "userId", "expiresAt", "createdAt")
           VALUES ($1, $2, $3, $4, $5)"#,
    )
    .bind(new_id())
    .bind(hash_reset_token(&token))
    .bind(&user.id)
    .bind(now() + RESET_TOKEN_TTL)
    .bind(now())
    .execute(&mut *tx)
    .await
    .or_fail(FAIL)?;
    tx.commit().await.or_fail(FAIL)?;

    let reset_url = format!("{}/reset-password?token={token}", state.config.frontend_url);
    let sent = notify::send_email(
        &state,
        &user.email,
        "Reset your password",
        &format!(
            "Hi {},\n\nSomeone requested a password reset for your DogMate account. \
             If this was you, open the link below within 1 hour:\n\n{reset_url}\n\n\
             If you didn't request this, you can safely ignore this email.",
            user.first_name
        ),
    )
    .await;
    if !sent {
        // No SMTP configured (local dev): surface the link in debug logs only
        tracing::debug!(%reset_url, "SMTP not configured — password reset link");
    }

    tracing::info!(user_id = %user.id, "Password reset requested");
    Ok(generic())
}

pub async fn reset_password(
    State(state): State<AppState>,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Server error";

    let Some(Value::String(token)) = body.get("token").filter(|t| truthy(Some(t))) else {
        return Err(ApiError::fail(
            StatusCode::BAD_REQUEST,
            "Reset token is required",
        ));
    };
    let too_short = || {
        ApiError::fail(
            StatusCode::BAD_REQUEST,
            "Password must be at least 8 characters",
        )
    };
    if !truthy(body.get("password")) {
        return Err(too_short());
    }
    let password = js::string(body.get("password")).or_fail(FAIL)?;
    if password.encode_utf16().count() < 8 {
        return Err(too_short());
    }

    let reset: Option<PasswordResetToken> = sqlx::query_as(
        r#"SELECT id, "tokenHash", "expiresAt", "usedAt", "userId" FROM password_reset_tokens WHERE "tokenHash" = $1"#,
    )
    .bind(hash_reset_token(token))
    .fetch_optional(&state.db)
    .await
    .or_fail(FAIL)?;

    let reset = match reset {
        Some(r) if r.used_at.is_none() && r.expires_at >= now() => r,
        _ => {
            return Err(ApiError::fail(
                StatusCode::BAD_REQUEST,
                "This reset link is invalid or has expired. Please request a new one.",
            ));
        }
    };

    let hashed = hash_password(password).await.or_fail(FAIL)?;
    let mut tx = state.db.begin().await.or_fail(FAIL)?;
    sqlx::query(r#"UPDATE users SET password = $1, "updatedAt" = $2 WHERE id = $3"#)
        .bind(hashed)
        .bind(now())
        .bind(&reset.user_id)
        .execute(&mut *tx)
        .await
        .or_fail(FAIL)?;
    sqlx::query(r#"UPDATE password_reset_tokens SET "usedAt" = $1 WHERE id = $2"#)
        .bind(now())
        .bind(&reset.id)
        .execute(&mut *tx)
        .await
        .or_fail(FAIL)?;
    tx.commit().await.or_fail(FAIL)?;

    tracing::info!(user_id = %reset.user_id, "Password reset completed");
    Ok(success(
        json!({ "message": "Password updated — you can now log in" }),
    ))
}

pub async fn me(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    let user = find_user(&state.db, &user.id)
        .await
        .or_fail("Server error")?
        .ok_or_else(|| ApiError::fail(StatusCode::NOT_FOUND, "User not found"))?;
    Ok(success(json!({ "user": to_json(&user) })))
}

pub async fn update_profile(
    State(state): State<AppState>,
    user: AuthUser,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to update profile";

    let mut qb = QueryBuilder::new(r#"UPDATE users SET "updatedAt" = "#);
    qb.push_bind(now());
    // Names and country: only when truthy; the rest: whenever sent, blank → null
    for (key, col) in [
        ("firstName", r#""firstName""#),
        ("lastName", r#""lastName""#),
        ("country", "country"),
    ] {
        if truthy(body.get(key)) {
            qb.push(format!(", {col} = "))
                .push_bind(js::string(body.get(key)).or_fail(FAIL)?);
        }
    }
    for key in ["phone", "address", "city", "county", "postcode"] {
        if body.contains_key(key) {
            qb.push(format!(", {key} = "))
                .push_bind(js::opt_string(body.get(key)).or_fail(FAIL)?);
        }
    }
    qb.push(" WHERE id = ")
        .push_bind(&user.id)
        .push(format!(" RETURNING {USER_COLS}"));

    let updated: User = qb
        .build_query_as()
        .fetch_one(&state.db)
        .await
        .or_fail(FAIL)?;
    Ok(success(json!({ "user": to_json(&updated) })))
}

pub async fn upload_avatar(
    State(state): State<AppState>,
    user: AuthUser,
    req: Request,
) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to upload avatar";
    let files = read_images(req, &state, "avatar", 1).await?;
    let Some(file) = files.into_iter().next() else {
        return Err(ApiError::fail(StatusCode::BAD_REQUEST, "No file uploaded"));
    };

    let url = cloudinary::upload(
        &state.http,
        &state.config.cloudinary,
        file.bytes,
        "dogmate/avatars",
    )
    .await
    .or_fail(FAIL)?;
    let updated: User = sqlx::query_as(&format!(
        r#"UPDATE users SET avatar = $1, "updatedAt" = $2 WHERE id = $3 RETURNING {USER_COLS}"#
    ))
    .bind(url)
    .bind(now())
    .bind(&user.id)
    .fetch_one(&state.db)
    .await
    .or_fail(FAIL)?;
    Ok(success(json!({ "user": to_json(&updated) })))
}
