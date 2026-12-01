use std::env;

/// Reads an env var, treating an empty value as unset — the Node backend
/// tested `process.env.X` for truthiness, so `X=` meant "not configured".
pub fn env_nonempty(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.is_empty())
}

pub fn is_production() -> bool {
    env::var("NODE_ENV").as_deref() == Ok("production")
        || env::var("APP_ENV").as_deref() == Ok("production")
}

#[derive(Clone, Debug)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    /// Implicit TLS (port 465); otherwise STARTTLS when the server offers it
    pub secure: bool,
    pub credentials: Option<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct VapidConfig {
    pub public_key: String,
    pub private_key: String,
    pub subject: String,
}

#[derive(Clone, Debug)]
pub struct CloudinaryConfig {
    pub cloud_name: String,
    pub api_key: String,
    pub api_secret: String,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub port: u16,
    pub database_url: String,
    pub jwt_secret: String,
    pub frontend_url: String,
    pub is_production: bool,
    pub smtp: Option<SmtpConfig>,
    pub mail_from: Option<String>,
    pub admin_email: Option<String>,
    pub discord_webhook_url: Option<String>,
    pub vapid: Option<VapidConfig>,
    pub cloudinary: CloudinaryConfig,
}

impl Config {
    /// Loads configuration, returning the names of missing required variables on failure
    pub fn from_env() -> Result<Self, Vec<&'static str>> {
        let missing: Vec<&'static str> = ["JWT_SECRET", "DATABASE_URL"]
            .into_iter()
            .filter(|name| env_nonempty(name).is_none())
            .collect();
        if !missing.is_empty() {
            return Err(missing);
        }

        let smtp = env_nonempty("SMTP_HOST").map(|host| {
            let port_raw = env_nonempty("SMTP_PORT");
            SmtpConfig {
                host,
                port: port_raw
                    .as_deref()
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(587),
                secure: port_raw.as_deref() == Some("465"),
                credentials: env_nonempty("SMTP_USER")
                    .map(|user| (user, env::var("SMTP_PASS").unwrap_or_default())),
            }
        });

        let vapid = match (
            env_nonempty("VAPID_PUBLIC_KEY"),
            env_nonempty("VAPID_PRIVATE_KEY"),
        ) {
            (Some(public_key), Some(private_key)) => Some(VapidConfig {
                public_key,
                private_key,
                subject: env_nonempty("VAPID_SUBJECT")
                    .unwrap_or_else(|| "mailto:admin@example.com".into()),
            }),
            _ => None,
        };

        Ok(Self {
            port: env_nonempty("PORT")
                .and_then(|p| p.parse().ok())
                .unwrap_or(5000),
            database_url: env_nonempty("DATABASE_URL").unwrap(),
            jwt_secret: env_nonempty("JWT_SECRET").unwrap(),
            frontend_url: env_nonempty("FRONTEND_URL")
                .unwrap_or_else(|| "http://localhost:3000".into()),
            is_production: is_production(),
            smtp,
            mail_from: env_nonempty("NOTIFY_FROM").or_else(|| env_nonempty("SMTP_USER")),
            admin_email: env_nonempty("ADMIN_EMAIL"),
            discord_webhook_url: env_nonempty("DISCORD_WEBHOOK_URL"),
            vapid,
            cloudinary: CloudinaryConfig {
                cloud_name: env::var("CLOUDINARY_CLOUD_NAME").unwrap_or_default(),
                api_key: env::var("CLOUDINARY_API_KEY").unwrap_or_default(),
                api_secret: env::var("CLOUDINARY_API_SECRET").unwrap_or_default(),
            },
        })
    }
}
