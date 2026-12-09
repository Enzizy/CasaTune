//! Server configuration, read once from the environment at startup.

use anyhow::{Context, Result, bail};
use std::{env, net::SocketAddr, path::PathBuf};

#[derive(Clone, Debug)]
pub struct OidcProviderConfig {
    /// "google" or "microsoft".
    pub id: &'static str,
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Clone, Debug)]
pub struct LiveKitConfig {
    /// URL browsers connect to, e.g. wss://live.example.com
    pub public_url: String,
    /// URL the server uses for the API, e.g. http://livekit:7880
    pub api_url: String,
    pub api_key: String,
    pub api_secret: String,
    pub token_ttl_secs: u64,
    /// CasaTune's own stream layout page, as Egress's headless browser reaches
    /// it (e.g. http://casatune:4000/stream-layout.html). None = LiveKit's
    /// built-in layouts, which draw nothing for people with their camera off.
    pub egress_template_url: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub bind: SocketAddr,
    /// Public origin of this server, e.g. https://studio.example.com
    pub public_url: String,
    pub database_url: String,
    /// Built web app to serve (apps/web/dist). None in dev, where Vite serves it.
    pub web_dist: Option<PathBuf>,
    /// Extra origins allowed to call the API with credentials (dev, desktop).
    pub cors_origins: Vec<String>,
    /// Only emails in these domains may sign in. Empty = any verified email.
    pub allowed_email_domains: Vec<String>,
    /// Emails that are admins (can manage everyone's spaces).
    pub admin_emails: Vec<String>,
    pub session_ttl_days: i64,
    /// 32-byte key (base64) for encrypting stream keys at rest.
    pub encryption_key: [u8; 32],
    pub oidc: Vec<OidcProviderConfig>,
    pub livekit: Option<LiveKitConfig>,
    /// Deep link the desktop app registers.
    pub desktop_redirect: String,
}

fn var(name: &str) -> Option<String> {
    env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn list(name: &str) -> Vec<String> {
    var(name)
        .map(|v| {
            v.split(',')
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let bind = var("BIND_ADDR")
            .unwrap_or_else(|| "0.0.0.0:4000".into())
            .parse()
            .context("BIND_ADDR must look like 0.0.0.0:4000")?;
        let public_url = var("PUBLIC_URL")
            .unwrap_or_else(|| "http://localhost:3000".into())
            .trim_end_matches('/')
            .to_string();
        let database_url = var("DATABASE_URL").context("DATABASE_URL is required")?;

        let encryption_key = {
            use base64::Engine;
            let raw = var("ENCRYPTION_KEY").context(
                "ENCRYPTION_KEY is required (32 random bytes, base64). Generate one with: openssl rand -base64 32",
            )?;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(raw)
                .context("ENCRYPTION_KEY must be base64")?;
            let key: [u8; 32] = bytes
                .try_into()
                .map_err(|_| anyhow::anyhow!("ENCRYPTION_KEY must decode to exactly 32 bytes"))?;
            key
        };

        let mut oidc = Vec::new();
        if let (Some(client_id), Some(client_secret)) =
            (var("GOOGLE_CLIENT_ID"), var("GOOGLE_CLIENT_SECRET"))
        {
            oidc.push(OidcProviderConfig {
                id: "google",
                issuer: "https://accounts.google.com".into(),
                client_id,
                client_secret,
            });
        }
        if let (Some(client_id), Some(client_secret)) =
            (var("MICROSOFT_CLIENT_ID"), var("MICROSOFT_CLIENT_SECRET"))
        {
            // A specific tenant is required: the multi-tenant "common" endpoint
            // doesn't publish a fixed issuer, so ID tokens can't be validated.
            let tenant = var("MICROSOFT_TENANT_ID")
                .context("MICROSOFT_TENANT_ID is required when Microsoft SSO is enabled")?;
            oidc.push(OidcProviderConfig {
                id: "microsoft",
                issuer: format!("https://login.microsoftonline.com/{tenant}/v2.0"),
                client_id,
                client_secret,
            });
        }

        let livekit = match (var("LIVEKIT_API_KEY"), var("LIVEKIT_API_SECRET")) {
            (Some(api_key), Some(api_secret)) => {
                let public_url = var("LIVEKIT_URL").context("LIVEKIT_URL is required")?;
                let api_url = var("LIVEKIT_API_URL").unwrap_or_else(|| {
                    public_url
                        .replacen("wss://", "https://", 1)
                        .replacen("ws://", "http://", 1)
                });
                Some(LiveKitConfig {
                    public_url,
                    api_url,
                    api_key,
                    api_secret,
                    token_ttl_secs: var("LIVEKIT_TOKEN_TTL_SECONDS")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(6 * 60 * 60),
                    egress_template_url: var("EGRESS_TEMPLATE_URL"),
                })
            }
            (None, None) => None,
            _ => bail!("Set both LIVEKIT_API_KEY and LIVEKIT_API_SECRET, or neither"),
        };

        Ok(Self {
            bind,
            public_url,
            database_url,
            web_dist: var("WEB_DIST").map(PathBuf::from),
            cors_origins: list("CORS_ORIGINS"),
            allowed_email_domains: list("ALLOWED_EMAIL_DOMAINS"),
            admin_emails: list("ADMIN_EMAILS"),
            session_ttl_days: var("SESSION_TTL_DAYS")
                .and_then(|v| v.parse().ok())
                .unwrap_or(30),
            encryption_key,
            oidc,
            livekit,
            desktop_redirect: var("DESKTOP_REDIRECT")
                .unwrap_or_else(|| "casatune://auth/callback".into()),
        })
    }

    pub fn secure_cookies(&self) -> bool {
        self.public_url.starts_with("https://")
    }
}
