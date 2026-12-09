use std::sync::Arc;

use sqlx::PgPool;

use crate::{config::Config, livekit::LiveKit, realtime::Realtime, storage::Storage};

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub cfg: Arc<Config>,
    /// HTTP client for SSO providers. Redirects off: following them would open
    /// the token exchange to SSRF.
    pub oidc_http: openidconnect::reqwest::Client,
    pub livekit: Option<Arc<LiveKit>>,
    /// Object storage for recordings; `None` disables recording uploads.
    pub storage: Option<Arc<Storage>>,
    /// SMTP for email invites; `None` hides them in the app.
    pub mailer: Option<Arc<crate::mailer::Mailer>>,
    pub realtime: Realtime,
    /// Nudges the background worker when a job is queued.
    pub worker_wake: Arc<tokio::sync::Notify>,
}

impl AppState {
    pub fn livekit(&self) -> Result<&LiveKit, crate::error::ApiError> {
        self.livekit.as_deref().ok_or_else(|| {
            crate::error::ApiError::Unavailable("LiveKit is not configured on the server!".into())
        })
    }
}

/// New opaque id (UUIDv7: time-ordered).
pub fn new_id() -> String {
    uuid::Uuid::now_v7().simple().to_string()
}
