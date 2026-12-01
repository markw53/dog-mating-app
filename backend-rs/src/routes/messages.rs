use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde_json::{Value, json};
use std::collections::HashMap;

use super::{success, to_json, with};
use crate::{
    error::{ApiError, ApiResult, OrFail},
    http::extract::{AuthUser, JsonBody},
    js::{self, now, pick, truthy},
    models::{Conversation, DOG_COLS, Dog, Message, find_users, new_id, user_keys},
    services::push::{PushPayload, push_to_user},
    socket::{emit_to_user, is_user_connected},
    state::AppState,
    validation,
};

const CONVERSATION_COLS: &str =
    r#"id, "dogId", "lastMessage", "lastMessageAt", "createdAt", "updatedAt""#;
const MESSAGE_COLS: &str =
    r#"id, content, read, "conversationId", "senderId", "receiverId", "createdAt""#;

// Prisma's implicit many-to-many table: "A" = conversation id, "B" = user id
const IS_PARTICIPANT: &str =
    r#"EXISTS (SELECT 1 FROM "_ConversationToUser" p WHERE p."A" = conversations.id AND p."B" = "#;

fn not_found() -> ApiError {
    ApiError::bare(StatusCode::NOT_FOUND, "Conversation not found")
}

/// Conversations with their participants and dog, as the API returns them
async fn conversations_json(
    state: &AppState,
    conversations: &[Conversation],
) -> sqlx::Result<Vec<Value>> {
    let ids: Vec<String> = conversations.iter().map(|c| c.id.clone()).collect();
    let links: Vec<(String, String)> = sqlx::query_as(
        r#"SELECT "A", "B" FROM "_ConversationToUser" WHERE "A" = ANY($1) ORDER BY "B""#,
    )
    .bind(&ids)
    .fetch_all(&state.db)
    .await?;
    let user_ids: Vec<String> = links.iter().map(|(_, u)| u.clone()).collect();
    let users = find_users(&state.db, &user_ids).await?;

    let dog_ids: Vec<String> = conversations
        .iter()
        .filter_map(|c| c.dog_id.clone())
        .collect();
    let dogs: Vec<Dog> = sqlx::query_as(&format!("SELECT {DOG_COLS} FROM dogs WHERE id = ANY($1)"))
        .bind(&dog_ids)
        .fetch_all(&state.db)
        .await?;
    let dogs: HashMap<String, Value> = dogs
        .iter()
        .map(|d| {
            (
                d.id.clone(),
                pick(to_json(d), &["id", "name", "breed", "mainImage"]),
            )
        })
        .collect();

    Ok(conversations
        .iter()
        .map(|c| {
            let participants: Vec<Value> = links
                .iter()
                .filter(|(conv, _)| *conv == c.id)
                .filter_map(|(_, u)| users.get(u))
                .map(|u| pick(to_json(u), user_keys::PARTICIPANT))
                .collect();
            let dog = c
                .dog_id
                .as_ref()
                .and_then(|id| dogs.get(id))
                .cloned()
                .unwrap_or(Value::Null);
            with(
                with(to_json(c), "participants", json!(participants)),
                "dog",
                dog,
            )
        })
        .collect())
}

/// Messages with sender and receiver attached
async fn messages_json(state: &AppState, messages: &[Message]) -> sqlx::Result<Vec<Value>> {
    let ids: Vec<String> = messages
        .iter()
        .flat_map(|m| [m.sender_id.clone(), m.receiver_id.clone()])
        .collect();
    let users = find_users(&state.db, &ids).await?;
    let person = |id: &str| {
        users
            .get(id)
            .map(|u| pick(to_json(u), user_keys::PARTICIPANT))
            .unwrap_or(Value::Null)
    };
    Ok(messages
        .iter()
        .map(|m| {
            with(
                with(to_json(m), "sender", person(&m.sender_id)),
                "receiver",
                person(&m.receiver_id),
            )
        })
        .collect())
}

async fn find_for_participant(
    state: &AppState,
    id: &str,
    user_id: &str,
) -> sqlx::Result<Option<Conversation>> {
    sqlx::query_as(&format!(
        "SELECT {CONVERSATION_COLS} FROM conversations WHERE id = $1 AND {IS_PARTICIPANT}$2)"
    ))
    .bind(id)
    .bind(user_id)
    .fetch_optional(&state.db)
    .await
}

async fn insert_message(
    state: &AppState,
    conversation_id: &str,
    sender: &str,
    receiver: &str,
    content: &str,
) -> sqlx::Result<Value> {
    let message: Message = sqlx::query_as(&format!(
        r#"INSERT INTO messages (id, content, "conversationId", "senderId", "receiverId", read, "createdAt")
           VALUES ($1, $2, $3, $4, $5, false, $6) RETURNING {MESSAGE_COLS}"#
    ))
    .bind(new_id())
    .bind(content)
    .bind(conversation_id)
    .bind(sender)
    .bind(receiver)
    .bind(now())
    .fetch_one(&state.db)
    .await?;
    Ok(messages_json(state, &[message]).await?.remove(0))
}

/// Real-time delivery to the receiver, falling back to push notifications
/// when they have no live socket
async fn deliver(
    state: &AppState,
    receiver_id: &str,
    conversation_id: &str,
    message: &Value,
    content: &str,
) {
    emit_to_user(&state.io, receiver_id, "newMessage", message).await;
    if !is_user_connected(&state.io, receiver_id) {
        let sender_name = message["sender"]["firstName"].as_str().unwrap_or_default();
        push_to_user(
            state,
            receiver_id,
            PushPayload {
                title: format!("New message from {sender_name}"),
                body: js::slice(content, 120),
                url: Some(format!("/messages?conversation={conversation_id}")),
                data: Some(HashMap::from([(
                    "conversationId".to_string(),
                    conversation_id.to_string(),
                )])),
            },
        );
    }
}

pub async fn list_messages(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to fetch messages";
    find_for_participant(&state, &id, &user.id)
        .await
        .or_fail(FAIL)?
        .ok_or_else(not_found)?;
    let messages: Vec<Message> =
        sqlx::query_as(&format!(r#"SELECT {MESSAGE_COLS} FROM messages WHERE "conversationId" = $1 ORDER BY "createdAt" ASC"#))
            .bind(&id)
            .fetch_all(&state.db)
            .await
            .or_fail(FAIL)?;
    let json = messages_json(&state, &messages).await.or_fail(FAIL)?;
    Ok(success(json!({ "total": json.len(), "messages": json })))
}

pub async fn list_conversations(
    State(state): State<AppState>,
    user: AuthUser,
) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to fetch conversations";
    let conversations: Vec<Conversation> = sqlx::query_as(&format!(
        r#"SELECT {CONVERSATION_COLS} FROM conversations WHERE {IS_PARTICIPANT}$1) ORDER BY "lastMessageAt" DESC"#
    ))
    .bind(&user.id)
    .fetch_all(&state.db)
    .await
    .or_fail(FAIL)?;
    let json = conversations_json(&state, &conversations)
        .await
        .or_fail(FAIL)?;
    Ok(success(
        json!({ "total": json.len(), "conversations": json }),
    ))
}

pub async fn send(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
    JsonBody(mut body): JsonBody,
) -> ApiResult<Json<Value>> {
    validation::message(&mut body)?;
    const FAIL: &str = "Failed to send message";

    let content = js::to_string(body.get("content")).trim().to_string();
    if content.is_empty() {
        return Err(ApiError::bare(
            StatusCode::BAD_REQUEST,
            "Message content is required",
        ));
    }
    if !truthy(body.get("receiverId")) {
        return Err(ApiError::bare(
            StatusCode::BAD_REQUEST,
            "Receiver ID is required",
        ));
    }

    find_for_participant(&state, &id, &user.id)
        .await
        .or_fail(FAIL)?
        .ok_or_else(not_found)?;

    // The receiver must be the other participant of this conversation
    let receiver_id = body
        .get("receiverId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let is_participant: Option<(i32,)> =
        sqlx::query_as(r#"SELECT 1 FROM "_ConversationToUser" WHERE "A" = $1 AND "B" = $2"#)
            .bind(&id)
            .bind(&receiver_id)
            .fetch_optional(&state.db)
            .await
            .or_fail(FAIL)?;
    if is_participant.is_none() || receiver_id == user.id {
        return Err(ApiError::bare(
            StatusCode::BAD_REQUEST,
            "Invalid receiver for this conversation",
        ));
    }

    let message = insert_message(&state, &id, &user.id, &receiver_id, &content)
        .await
        .or_fail(FAIL)?;
    sqlx::query(r#"UPDATE conversations SET "lastMessage" = $1, "lastMessageAt" = $2, "updatedAt" = $2 WHERE id = $3"#)
        .bind(&content)
        .bind(now())
        .bind(&id)
        .execute(&state.db)
        .await
        .or_fail(FAIL)?;

    deliver(&state, &receiver_id, &id, &message, &content).await;
    Ok(success(json!({ "message": message })))
}

pub async fn create_conversation(
    State(state): State<AppState>,
    user: AuthUser,
    JsonBody(body): JsonBody,
) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to create conversation";

    if !truthy(body.get("participantId")) {
        return Err(ApiError::bare(
            StatusCode::BAD_REQUEST,
            "Participant ID is required",
        ));
    }
    let participant_id = js::string(body.get("participantId")).or_fail(FAIL)?;
    if participant_id == user.id {
        return Err(ApiError::bare(
            StatusCode::BAD_REQUEST,
            "Cannot create conversation with yourself",
        ));
    }
    let exists: Option<(String,)> = sqlx::query_as("SELECT id FROM users WHERE id = $1")
        .bind(&participant_id)
        .fetch_optional(&state.db)
        .await
        .or_fail(FAIL)?;
    if exists.is_none() {
        return Err(ApiError::bare(
            StatusCode::BAD_REQUEST,
            "Participant not found",
        ));
    }

    let dog_id = js::opt_string(body.get("dogId")).or_fail(FAIL)?;
    let existing: Option<Conversation> = sqlx::query_as(&format!(
        r#"SELECT {CONVERSATION_COLS} FROM conversations
           WHERE {IS_PARTICIPANT}$1) AND {IS_PARTICIPANT}$2) AND ($3::text IS NULL OR "dogId" = $3)
           LIMIT 1"#
    ))
    .bind(&user.id)
    .bind(&participant_id)
    .bind(&dog_id)
    .fetch_optional(&state.db)
    .await
    .or_fail(FAIL)?;
    if let Some(c) = existing {
        let json = conversations_json(&state, &[c]).await.or_fail(FAIL)?;
        return Ok(success(json!({ "conversation": json[0] })));
    }

    let initial = js::opt_string(body.get("initialMessage")).or_fail(FAIL)?;
    let ts = now();
    let mut tx = state.db.begin().await.or_fail(FAIL)?;
    let conversation: Conversation = sqlx::query_as(&format!(
        r#"INSERT INTO conversations (id, "dogId", "lastMessage", "lastMessageAt", "createdAt", "updatedAt")
           VALUES ($1, $2, $3, $4, $4, $4) RETURNING {CONVERSATION_COLS}"#
    ))
    .bind(new_id())
    .bind(&dog_id)
    .bind(&initial)
    .bind(ts)
    .fetch_one(&mut *tx)
    .await
    .or_fail(FAIL)?;
    sqlx::query(r#"INSERT INTO "_ConversationToUser" ("A", "B") VALUES ($1, $2), ($1, $3)"#)
        .bind(&conversation.id)
        .bind(&user.id)
        .bind(&participant_id)
        .execute(&mut *tx)
        .await
        .or_fail(FAIL)?;
    tx.commit().await.or_fail(FAIL)?;

    if let Some(content) = &initial {
        let message = insert_message(&state, &conversation.id, &user.id, &participant_id, content)
            .await
            .or_fail(FAIL)?;
        // The first message notifies like any other
        deliver(&state, &participant_id, &conversation.id, &message, content).await;
    }

    let json = conversations_json(&state, &[conversation])
        .await
        .or_fail(FAIL)?;
    Ok(success(json!({ "conversation": json[0] })))
}

/// Total unread messages for the badge
pub async fn unread_count(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    let (count,): (i64,) =
        sqlx::query_as(r#"SELECT COUNT(*) FROM messages WHERE "receiverId" = $1 AND read = false"#)
            .bind(&user.id)
            .fetch_one(&state.db)
            .await
            .or_fail("Failed to fetch unread count")?;
    Ok(success(json!({ "count": count })))
}

pub async fn mark_read(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    const FAIL: &str = "Failed to mark messages as read";
    find_for_participant(&state, &id, &user.id)
        .await
        .or_fail(FAIL)?
        .ok_or_else(not_found)?;
    sqlx::query(r#"UPDATE messages SET read = true WHERE "conversationId" = $1 AND "receiverId" = $2 AND read = false"#)
        .bind(&id)
        .bind(&user.id)
        .execute(&state.db)
        .await
        .or_fail(FAIL)?;
    Ok(success(json!({})))
}
