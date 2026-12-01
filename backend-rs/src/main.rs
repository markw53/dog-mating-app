mod auth;
mod config;
mod error;
mod http;
mod js;
mod migrate;
mod models;
mod routes;
mod services;
mod socket;
mod state;
mod validation;

use axum::{
    Json, Router,
    http::{HeaderValue, Method, StatusCode},
    middleware::{from_fn, from_fn_with_state},
    routing::{get, post, put},
};
use serde_json::json;
use socketioxide::SocketIo;
use sqlx::{
    ConnectOptions,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{net::SocketAddr, str::FromStr, time::Duration};
use tower_http::{
    compression::CompressionLayer,
    cors::{AllowHeaders, CorsLayer},
    trace::TraceLayer,
};
use tracing_subscriber::EnvFilter;

use crate::routes::auth as auth_handlers;
use crate::{
    config::Config,
    error::ApiError,
    http::{
        rate_limit::{RateLimiter, rate_limit},
        security::security_headers,
    },
    routes::{admin, breeds, dogs, favorites, matching, messages, push, reviews},
    state::{AppState, Inner},
};

const WINDOW: Duration = Duration::from_secs(15 * 60);

async fn health() -> Json<serde_json::Value> {
    Json(json!({ "message": "Backend is running!" }))
}

async fn not_found() -> ApiError {
    ApiError::fail(StatusCode::NOT_FOUND, "Route not found")
}

fn api_router(auth_limiter: RateLimiter) -> Router<AppState> {
    // The strict brute-force limiter covers credential endpoints only;
    // routine calls like /auth/me share the general API limit
    let auth_routes = Router::new()
        .route("/login", post(auth_handlers::login))
        .route("/register", post(auth_handlers::register))
        .route("/forgot-password", post(auth_handlers::forgot_password))
        .route("/reset-password", post(auth_handlers::reset_password))
        .route_layer(from_fn_with_state(auth_limiter, rate_limit))
        .route("/me", get(auth_handlers::me))
        .route("/profile", put(auth_handlers::update_profile))
        .route("/upload-avatar", post(auth_handlers::upload_avatar));

    let dog_routes = Router::new()
        .route("/", get(dogs::list).post(dogs::create))
        .route("/my-dogs", get(dogs::mine))
        .route(
            "/{id}",
            get(dogs::get_one).put(dogs::update).delete(dogs::delete),
        )
        .route("/{id}/images", post(dogs::upload_images));

    let message_routes = Router::new()
        .route("/unread-count", get(messages::unread_count))
        .route(
            "/conversations",
            get(messages::list_conversations).post(messages::create_conversation),
        )
        .route(
            "/conversations/{id}/messages",
            get(messages::list_messages).post(messages::send),
        )
        .route("/conversations/{id}/read", put(messages::mark_read));

    let review_routes = Router::new()
        .route("/", post(reviews::create))
        .route("/dog/{dog_id}", get(reviews::for_dog));

    let admin_routes = Router::new()
        .route("/dogs/pending", get(admin::pending))
        .route("/dogs/{id}/approve", put(admin::approve))
        .route("/dogs/{id}/reject", put(admin::reject))
        .route("/users", get(admin::users))
        .route("/stats", get(admin::stats));

    let matching_routes = Router::new()
        .route("/{dog_id}/stats", get(matching::stats))
        .route("/{dog_id}/matches", get(matching::find));

    let breed_routes = Router::new()
        .route("/", get(breeds::list))
        .route("/types", get(breeds::types))
        .route("/search", get(breeds::search))
        .route("/{slug}", get(breeds::by_slug));

    let push_routes = Router::new()
        .route("/config", get(push::config))
        .route("/subscribe", post(push::subscribe))
        .route("/unsubscribe", post(push::unsubscribe))
        .route("/device-token", post(push::register_device))
        .route("/device-token/remove", post(push::remove_device));

    let favorite_routes = Router::new()
        .route("/", get(favorites::list))
        .route("/ids", get(favorites::ids))
        .route("/{dog_id}", post(favorites::toggle));

    Router::new()
        .nest("/auth", auth_routes)
        .nest("/dogs", dog_routes)
        .nest("/messages", message_routes)
        .nest("/reviews", review_routes)
        .nest("/admin", admin_routes)
        .nest("/matching", matching_routes)
        .nest("/breeds", breed_routes)
        .nest("/push", push_routes)
        .nest("/favorites", favorite_routes)
}

/// Prisma-style URLs may carry Prisma-only parameters; strip them and map
/// `schema` onto the search_path
fn connect_options(url: &str) -> anyhow::Result<PgConnectOptions> {
    let mut parsed = url::Url::parse(url)?;
    let mut schema = None;
    let kept: Vec<(String, String)> = parsed
        .query_pairs()
        .filter_map(|(k, v)| match k.as_ref() {
            "schema" => {
                schema = Some(v.into_owned());
                None
            }
            "connection_limit" | "pool_timeout" | "pgbouncer" | "connect_timeout"
            | "socket_timeout" => None,
            _ => Some((k.into_owned(), v.into_owned())),
        })
        .collect();
    parsed.set_query(None);
    if !kept.is_empty() {
        parsed.query_pairs_mut().extend_pairs(kept);
    }
    let mut opts = PgConnectOptions::from_str(parsed.as_str())?;
    if let Some(schema) = schema {
        opts = opts.options([("search_path", schema)]);
    }
    Ok(opts)
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = terminate => {} }
}

fn init_logging() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn"));
    if config::is_production() {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .json()
            .init();
    } else {
        // Colour only on a terminal, so captured logs stay plain text
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
            .init();
    }
}

/// `dogmate-api migrate` — the pre-deploy step; needs only DATABASE_URL
async fn migrate_command() -> anyhow::Result<()> {
    let Some(url) = config::env_nonempty("DATABASE_URL") else {
        eprintln!("Missing required environment variables: DATABASE_URL");
        std::process::exit(1);
    };
    let mut conn = connect_options(&url)?.connect().await?;
    let applied = migrate::run(&mut conn).await?;
    if applied == 0 {
        tracing::info!("No pending migrations");
    } else {
        tracing::info!(applied, "Migrations complete");
    }
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    init_logging();

    match std::env::args().nth(1).as_deref() {
        None | Some("serve") => {}
        Some("migrate") => return migrate_command().await,
        Some(other) => {
            eprintln!("Unknown command `{other}`. Usage: dogmate-api [serve|migrate]");
            std::process::exit(2);
        }
    }

    let config = match Config::from_env() {
        Ok(c) => c,
        Err(missing) => {
            eprintln!(
                "Missing required environment variables: {}",
                missing.join(", ")
            );
            std::process::exit(1);
        }
    };

    let db = match PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(connect_options(&config.database_url)?)
        .await
    {
        Ok(pool) => pool,
        Err(err) => {
            tracing::error!(error = %err, "Database connection error");
            std::process::exit(1);
        }
    };
    tracing::info!("PostgreSQL connected");

    let mailer = match &config.smtp {
        Some(smtp) => Some(services::notify::build_mailer(smtp)?),
        None => None,
    };

    let (socket_layer, io) = SocketIo::builder()
        .with_state(socket::SocketAuthSecret(config.jwt_secret.clone()))
        .build_layer();
    socket::register(&io);

    let cors = CorsLayer::new()
        .allow_origin(HeaderValue::from_str(&config.frontend_url)?)
        .allow_credentials(true)
        .allow_methods([
            Method::GET,
            Method::HEAD,
            Method::PUT,
            Method::PATCH,
            Method::POST,
            Method::DELETE,
        ])
        .allow_headers(AllowHeaders::mirror_request());

    let port = config.port;
    let state = AppState::new(Inner {
        db,
        config,
        io,
        http: reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()?,
        mailer,
    });

    let auth_limiter = RateLimiter::new(20, WINDOW);
    let api_limiter = RateLimiter::new(300, WINDOW);

    let app = Router::new()
        .route("/", get(health))
        .nest(
            "/api",
            api_router(auth_limiter).route_layer(from_fn_with_state(api_limiter, rate_limit)),
        )
        .fallback(not_found)
        .method_not_allowed_fallback(not_found)
        .layer(socket_layer)
        .layer(CompressionLayer::new())
        .layer(cors)
        .layer(from_fn(security_headers))
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port))).await?;
    tracing::info!(port, "Server started");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    Ok(())
}
