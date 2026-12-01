use lettre::{AsyncSmtpTransport, Tokio1Executor};
use socketioxide::SocketIo;
use sqlx::PgPool;
use std::{ops::Deref, sync::Arc};

use crate::config::Config;

#[derive(Clone)]
pub struct AppState(Arc<Inner>);

pub struct Inner {
    pub db: PgPool,
    pub config: Config,
    pub io: SocketIo,
    pub http: reqwest::Client,
    pub mailer: Option<AsyncSmtpTransport<Tokio1Executor>>,
}

impl AppState {
    pub fn new(inner: Inner) -> Self {
        Self(Arc::new(inner))
    }
}

impl Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}
