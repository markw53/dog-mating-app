//! Socket.io: server-to-client only. Clients authenticate with their JWT in
//! the handshake `auth.token`, and each joins a room named after their user
//! id so events reach every tab and device they have open.

use serde::{Deserialize, Serialize};
use socketioxide::{
    SocketIo,
    extract::{SocketRef, State, TryData},
    handler::ConnectHandler,
};
use std::fmt;

use crate::auth::verify_token;

#[derive(Clone)]
pub struct SocketAuthSecret(pub String);

#[derive(Deserialize)]
struct Handshake {
    token: Option<serde_json::Value>,
}

#[derive(Debug)]
struct AuthError(&'static str);

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for AuthError {}

async fn authenticate(
    s: SocketRef,
    TryData(auth): TryData<Handshake>,
    State(secret): State<SocketAuthSecret>,
) -> Result<(), AuthError> {
    let token = match auth.ok().and_then(|a| a.token) {
        Some(serde_json::Value::String(t)) if !t.is_empty() => t,
        _ => return Err(AuthError("Authentication required")),
    };
    let user_id = verify_token(&token, &secret.0).ok_or(AuthError("Invalid token"))?;
    s.extensions.insert(user_id);
    Ok(())
}

async fn on_connect(s: SocketRef) {
    if let Some(user_id) = s.extensions.get::<String>() {
        tracing::debug!(%user_id, "Socket connected");
        s.join(user_id);
    }
}

pub fn register(io: &SocketIo) {
    io.ns("/", on_connect.with(authenticate));
}

/// Emits to every socket of a user. Clients cannot emit to each other:
/// events originate only from validated REST handlers.
pub async fn emit_to_user<T: Serialize + ?Sized>(
    io: &SocketIo,
    user_id: &str,
    event: &str,
    payload: &T,
) {
    if let Err(err) = io.to(user_id.to_string()).emit(event, payload).await {
        tracing::warn!(error = %err, user_id, "Socket emit failed");
    }
}

/// True when the user has at least one live socket
pub fn is_user_connected(io: &SocketIo, user_id: &str) -> bool {
    !io.to(user_id.to_string()).sockets().is_empty()
}
