//! User records and the `/auth/me` profile.

use serde::Serialize;

use crate::{
    error::ApiResult,
    state::{AppState, new_id},
};

/// Creates the user on first sign-in, refreshes name/avatar on later ones
/// (unless they customised their profile in-app). Returns the user id.
pub async fn upsert_from_sso(
    st: &AppState,
    provider: &str,
    subject: &str,
    email: &str,
    name: &str,
    avatar: Option<&str>,
) -> ApiResult<String> {
    let is_admin = st.cfg.admin_emails.iter().any(|a| a == email);
    // Match on the SSO identity first; fall back to email so an account keeps
    // its data if the company moves from Google to Microsoft.
    let id: String = sqlx::query_scalar(
        r#"
        INSERT INTO users (id, sso_provider, sso_subject, name, email, avatar, is_admin)
        VALUES ($1, $2, $3, $4, $5, $6, $7)
        ON CONFLICT (email) DO UPDATE SET
            sso_provider = EXCLUDED.sso_provider,
            sso_subject  = EXCLUDED.sso_subject,
            name   = CASE WHEN users.profile_customized THEN users.name ELSE EXCLUDED.name END,
            avatar = CASE WHEN users.profile_customized THEN users.avatar ELSE EXCLUDED.avatar END,
            is_admin = users.is_admin OR EXCLUDED.is_admin,
            updated_at = now()
        RETURNING id
        "#,
    )
    .bind(new_id())
    .bind(provider)
    .bind(subject)
    .bind(name)
    .bind(email)
    .bind(avatar)
    .bind(is_admin)
    .fetch_one(&st.db)
    .await?;
    Ok(id)
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Me {
    pub id: String,
    pub name: String,
    pub email: String,
    pub avatar: Option<String>,
    /// An uploaded picture; replaces `avatar` with a signed URL in `me`.
    #[serde(skip)]
    pub avatar_key: Option<String>,
    pub is_admin: bool,
    /// The web app still reads a plan; everyone in-house gets everything.
    #[sqlx(skip)]
    pub plan: &'static str,
    pub cloud_backup_enabled: bool,
    pub target_fps: i32,
    pub video_resolution: i32,
    pub audio_sample_rate: i32,
    pub noise_suppression: bool,
    pub auto_gain_control: bool,
    pub echo_cancellation: bool,
    pub recording_mode: String,
    #[sqlx(skip)]
    pub needs_onboarding: bool,
}

pub async fn me(st: &AppState, user_id: &str) -> ApiResult<Me> {
    let mut me = sqlx::query_as::<_, Me>(
        "SELECT id, name, email, avatar, avatar_key, is_admin, cloud_backup_enabled, target_fps,
                video_resolution, audio_sample_rate, noise_suppression, auto_gain_control,
                echo_cancellation, recording_mode
         FROM users WHERE id = $1",
    )
    .bind(user_id)
    .fetch_one(&st.db)
    .await?;
    me.avatar = avatar_url(st, me.avatar.take(), me.avatar_key.as_deref());
    me.plan = "PRO";
    me.needs_onboarding = false;
    Ok(me)
}

/// Signed links to uploaded pictures last this long (S3 allows up to 7 days).
const AVATAR_URL_TTL: std::time::Duration = std::time::Duration::from_secs(6 * 24 * 3600);

/// What to show as someone's picture: their upload if any, else the SSO one.
pub fn avatar_url(
    st: &AppState,
    avatar: Option<String>,
    avatar_key: Option<&str>,
) -> Option<String> {
    match (avatar_key, &st.storage) {
        (Some(key), Some(storage)) => Some(storage.presign_get_for(key, AVATAR_URL_TTL)),
        _ => avatar,
    }
}

/// `avatar_url` for a user id (None for guests).
pub async fn avatar_for(st: &AppState, user_id: &str) -> ApiResult<Option<String>> {
    let row: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT avatar, avatar_key FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_optional(&st.db)
            .await?;
    Ok(row.and_then(|(avatar, key)| avatar_url(st, avatar, key.as_deref())))
}
