use axum::{
    body::to_bytes,
    extract::{FromRequest, FromRequestParts, Multipart, Request},
    http::{StatusCode, header, request::Parts},
};
use bytes::Bytes;
use serde_json::{Map, Value};

use crate::{
    auth,
    error::{ApiError, NOT_AUTHORIZED},
    js::Body,
    state::AppState,
};

/// express.json() / express.urlencoded() defaults
const BODY_LIMIT: usize = 100 * 1024;

/// The parsed request body as a JSON object. Like Express, a missing or
/// non-JSON body is an empty object rather than an error.
pub struct JsonBody(pub Body);

fn content_type(headers: &axum::http::HeaderMap) -> String {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        })
        .unwrap_or_default()
}

impl FromRequest<AppState> for JsonBody {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &AppState) -> Result<Self, ApiError> {
        let is_prod = state.config.is_production;
        let ctype = content_type(req.headers());
        let is_json = ctype == "application/json" || ctype.ends_with("+json");
        let is_form = ctype == "application/x-www-form-urlencoded";
        if !is_json && !is_form {
            return Ok(JsonBody(Map::new()));
        }

        let bytes = to_bytes(req.into_body(), BODY_LIMIT).await.map_err(|_| {
            ApiError::unexpected(
                StatusCode::PAYLOAD_TOO_LARGE,
                "request entity too large",
                is_prod,
            )
        })?;
        if bytes.is_empty() {
            return Ok(JsonBody(Map::new()));
        }

        if is_form {
            let pairs: Vec<(String, String)> =
                serde_urlencoded::from_bytes(&bytes).unwrap_or_default();
            let mut map = Map::new();
            for (k, v) in pairs {
                match map.get_mut(&k) {
                    Some(Value::Array(items)) => items.push(Value::String(v)),
                    Some(existing) => {
                        *existing = Value::Array(vec![existing.take(), Value::String(v)])
                    }
                    None => {
                        map.insert(k, Value::String(v));
                    }
                }
            }
            return Ok(JsonBody(map));
        }

        // Strict mode: only objects and arrays are accepted at the top level
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Object(map)) => Ok(JsonBody(map)),
            Ok(Value::Array(_)) => Ok(JsonBody(Map::new())),
            Ok(_) => Err(ApiError::unexpected(
                StatusCode::BAD_REQUEST,
                "Unexpected JSON value at top level",
                is_prod,
            )),
            Err(err) => Err(ApiError::unexpected(StatusCode::BAD_REQUEST, err, is_prod)),
        }
    }
}

/// The authenticated user (Express `protect`): 401 without a valid token
#[derive(Debug, Clone, sqlx::FromRow)]
#[sqlx(rename_all = "camelCase")]
pub struct AuthUser {
    pub id: String,
    pub role: String,
}

impl AuthUser {
    pub fn is_admin(&self) -> bool {
        self.role == "ADMIN"
    }
}

async fn resolve_user(parts: &Parts, state: &AppState) -> Option<AuthUser> {
    let header = parts.headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    if !header.starts_with("Bearer") {
        return None;
    }
    let token = header.split(' ').nth(1).filter(|t| !t.is_empty())?;
    let user_id = auth::verify_token(token, &state.config.jwt_secret)?;
    sqlx::query_as("SELECT id, role::text AS role FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        resolve_user(parts, state)
            .await
            .ok_or_else(ApiError::unauthorized)
    }
}

/// Express `optionalAuth`: the user when a valid token is sent, otherwise anonymous
pub struct MaybeUser(pub Option<AuthUser>);

impl FromRequestParts<AppState> for MaybeUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        Ok(MaybeUser(resolve_user(parts, state).await))
    }
}

/// `protect` followed by `authorize('ADMIN')`
pub struct AdminUser(#[allow(dead_code)] pub AuthUser);

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        if !user.is_admin() {
            return Err(ApiError::fail(StatusCode::FORBIDDEN, NOT_AUTHORIZED));
        }
        Ok(AdminUser(user))
    }
}

// ---- image uploads (multer equivalent) -----------------------------------

pub struct UploadedFile {
    pub bytes: Bytes,
}

const MAX_FILE_SIZE: usize = 5 * 1024 * 1024;
const ALLOWED: [&str; 5] = ["jpeg", "jpg", "png", "gif", "webp"];

/// `path.extname`: the last `.suffix`, ignoring a leading dot
fn extname(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match base.rfind('.') {
        Some(i) if i > 0 => base[i..].to_lowercase(),
        _ => String::new(),
    }
}

/// multer's `/jpeg|jpg|png|gif|webp/.test(...)` is a substring match
fn allowed_image(file_name: &str, mime: &str) -> bool {
    let ext = extname(file_name);
    ALLOWED.iter().any(|a| ext.contains(a)) && ALLOWED.iter().any(|a| mime.contains(a))
}

/// Reads image files from a multipart field with multer's limits: 5 MB per
/// file, images only, at most `max_count` files. A non-multipart request
/// yields no files. Multer's errors surfaced through the generic error
/// handler as 500s; that is preserved.
pub async fn read_images(
    req: Request,
    state: &AppState,
    field: &str,
    max_count: usize,
) -> Result<Vec<UploadedFile>, ApiError> {
    let is_prod = state.config.is_production;
    if content_type(req.headers()) != "multipart/form-data" {
        return Ok(Vec::new());
    }
    let fail = |msg: &str| ApiError::unexpected(StatusCode::INTERNAL_SERVER_ERROR, msg, is_prod);

    let mut multipart = Multipart::from_request(req, state)
        .await
        .map_err(|e| fail(&e.body_text()))?;
    let mut files = Vec::new();
    while let Some(part) = multipart
        .next_field()
        .await
        .map_err(|e| fail(&e.body_text()))?
    {
        let Some(file_name) = part.file_name().map(str::to_owned) else {
            continue;
        };
        if part.name() != Some(field) || files.len() >= max_count {
            return Err(fail("Unexpected field"));
        }
        let mime = part.content_type().unwrap_or("").to_string();
        if !allowed_image(&file_name, &mime) {
            return Err(fail(
                "Only image files (jpeg, jpg, png, gif, webp) are allowed",
            ));
        }
        let bytes = part.bytes().await.map_err(|e| fail(&e.body_text()))?;
        if bytes.len() > MAX_FILE_SIZE {
            return Err(fail("File too large"));
        }
        files.push(UploadedFile { bytes });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_filter() {
        assert!(allowed_image("dog.JPG", "image/jpeg"));
        assert!(allowed_image("a.webp", "image/webp"));
        assert!(!allowed_image("a.pdf", "application/pdf"));
        assert!(!allowed_image("a.png", "text/plain"));
        assert!(!allowed_image(".png", "image/png"));
    }
}
