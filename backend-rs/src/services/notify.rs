//! Email and admin notifications. Best-effort: failures are logged and never
//! fail the request that triggered them.

use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::Mailbox,
    transport::smtp::{
        authentication::Credentials,
        client::{Tls, TlsParameters},
    },
};
use serde_json::json;
use std::time::Duration;

use crate::{config::SmtpConfig, state::AppState};

pub fn build_mailer(cfg: &SmtpConfig) -> anyhow::Result<AsyncSmtpTransport<Tokio1Executor>> {
    let tls_params = TlsParameters::new(cfg.host.clone())?;
    // Like nodemailer: implicit TLS on 465, otherwise upgrade with STARTTLS
    // when the server offers it
    let tls = if cfg.secure {
        Tls::Wrapper(tls_params)
    } else {
        Tls::Opportunistic(tls_params)
    };
    let mut builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&cfg.host)
        .port(cfg.port)
        .tls(tls);
    if let Some((user, pass)) = &cfg.credentials {
        builder = builder.credentials(Credentials::new(user.clone(), pass.clone()));
    }
    Ok(builder.build())
}

async fn send(state: &AppState, to: &str, subject: &str, body: &str) -> anyhow::Result<()> {
    let mailer = state
        .mailer
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("SMTP not configured"))?;
    let from = state.config.mail_from.as_deref().unwrap_or_default();
    let message = Message::builder()
        .from(from.parse::<Mailbox>()?)
        .to(to.parse::<Mailbox>()?)
        .subject(format!("[DogMate] {subject}"))
        .body(body.to_string())?;
    mailer.send(message).await?;
    Ok(())
}

/// Transactional email to a user. False when SMTP isn't configured or sending
/// fails, so callers can degrade.
pub async fn send_email(state: &AppState, to: &str, subject: &str, body: &str) -> bool {
    if state.mailer.is_none() {
        return false;
    }
    match send(state, to, subject, body).await {
        Ok(()) => true,
        Err(err) => {
            tracing::warn!(error = %err, "Transactional email failed");
            false
        }
    }
}

/// Fire-and-forget admin alert via Discord webhook and/or email
pub fn notify_admin(state: &AppState, subject: String, body: String) {
    let state = state.clone();
    tokio::spawn(async move {
        if let Some(url) = &state.config.discord_webhook_url {
            let content = format!("**{subject}**\n{body}");
            let res = state
                .http
                .post(url)
                .json(&json!({ "content": content }))
                .timeout(Duration::from_secs(5))
                .send()
                .await;
            if let Err(err) = res.and_then(|r| r.error_for_status()) {
                tracing::warn!(error = %err, "Admin notification failed");
                return;
            }
        }
        if let (Some(_), Some(admin)) = (&state.mailer, &state.config.admin_email)
            && let Err(err) = send(&state, admin, &subject, &body).await
        {
            tracing::warn!(error = %err, "Admin notification failed");
        }
    });
}
