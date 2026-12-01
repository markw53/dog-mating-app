//! Push notifications: Web Push (VAPID) for browsers and Expo for the
//! native app. Fire-and-forget; dead subscriptions and tokens are pruned.

use super::webpush::{self, PushOutcome, Vapid};
use crate::state::AppState;
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::HashMap, time::Duration};

const EXPO_PUSH_URL: &str = "https://exp.host/--/api/v2/push/send";

#[derive(Serialize, Clone)]
pub struct PushPayload {
    pub title: String,
    pub body: String,
    /// Web push: path to open on notification click
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Native push: data for the app's tap handler
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<HashMap<String, String>>,
}

/// Notifies every channel the user has registered
pub fn push_to_user(state: &AppState, user_id: &str, payload: PushPayload) {
    let (s1, s2) = (state.clone(), state.clone());
    let (u1, u2) = (user_id.to_string(), user_id.to_string());
    let p2 = payload.clone();
    tokio::spawn(async move { send_web_push(&s1, &u1, &payload).await });
    tokio::spawn(async move { send_expo_push(&s2, &u2, &p2).await });
}

#[derive(sqlx::FromRow)]
struct Subscription {
    id: String,
    endpoint: String,
    p256dh: String,
    auth: String,
}

async fn send_web_push(state: &AppState, user_id: &str, payload: &PushPayload) {
    let Some(vapid) = &state.config.vapid else {
        return;
    };
    let subs: Vec<Subscription> = match sqlx::query_as(
        r#"SELECT id, endpoint, p256dh, auth FROM push_subscriptions WHERE "userId" = $1"#,
    )
    .bind(user_id)
    .fetch_all(&state.db)
    .await
    {
        Ok(subs) => subs,
        Err(err) => return tracing::warn!(error = %err, user_id, "Push send failed"),
    };

    let body = serde_json::to_vec(payload).unwrap_or_default();
    let keys = Vapid {
        subject: &vapid.subject,
        public_key: &vapid.public_key,
        private_key: &vapid.private_key,
    };
    for sub in subs {
        match webpush::send(
            &state.http,
            &keys,
            &sub.endpoint,
            &sub.p256dh,
            &sub.auth,
            &body,
        )
        .await
        {
            Ok(PushOutcome::Delivered) => {}
            // The browser unsubscribed or the subscription expired
            Ok(PushOutcome::Expired) => {
                let _ = sqlx::query("DELETE FROM push_subscriptions WHERE id = $1")
                    .bind(&sub.id)
                    .execute(&state.db)
                    .await;
            }
            Err(err) => tracing::warn!(error = %err, user_id, "Push delivery failed"),
        }
    }
}

async fn send_expo_push(state: &AppState, user_id: &str, payload: &PushPayload) {
    let result: anyhow::Result<()> = async {
        let tokens: Vec<(String, String)> =
            sqlx::query_as(r#"SELECT id, token FROM device_push_tokens WHERE "userId" = $1"#)
                .bind(user_id)
                .fetch_all(&state.db)
                .await?;
        if tokens.is_empty() {
            return Ok(());
        }

        let messages: Vec<Value> = tokens
            .iter()
            .map(|(_, token)| {
                json!({
                    "to": token,
                    "title": payload.title,
                    "body": payload.body,
                    "sound": "default",
                    "data": payload.data.clone().unwrap_or_default(),
                })
            })
            .collect();

        let response: Value = state
            .http
            .post(EXPO_PUSH_URL)
            .json(&messages)
            .timeout(Duration::from_secs(10))
            .send()
            .await?
            .json()
            .await?;

        // Tickets come back index-aligned with the messages sent
        if let Some(tickets) = response["data"].as_array() {
            for (ticket, (id, _)) in tickets.iter().zip(&tokens) {
                if ticket["status"] == "error"
                    && ticket["details"]["error"] == "DeviceNotRegistered"
                {
                    let _ = sqlx::query("DELETE FROM device_push_tokens WHERE id = $1")
                        .bind(id)
                        .execute(&state.db)
                        .await;
                }
            }
        }
        Ok(())
    }
    .await;

    if let Err(err) = result {
        tracing::warn!(error = %err, user_id, "Expo push send failed");
    }
}
