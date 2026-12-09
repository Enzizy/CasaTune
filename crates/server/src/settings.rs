//! The signed-in person's own settings: name, picture and recording preferences.

use axum::{
    Json, Router,
    extract::State,
    routing::{patch, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    auth::Auth,
    error::{ApiError, ApiResult, ok},
    state::{AppState, new_id},
    users,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/profile", patch(update_profile))
        .route("/recording", patch(update_recording))
        .route("/avatar/presign", post(presign_avatar))
}

const MAX_AVATAR_BYTES: u64 = 5 * 1024 * 1024;

/// `avatarKey`: absent = leave as is, null = remove the picture.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileBody {
    name: Option<String>,
    #[serde(default, deserialize_with = "serde_with_none::deserialize")]
    avatar_key: Option<Option<String>>,
}

/// Tells "field missing" (None) apart from "field: null" (Some(None)).
mod serde_with_none {
    use serde::{Deserialize, Deserializer};
    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<Option<String>>, D::Error> {
        Option::<String>::deserialize(d).map(Some)
    }
}

async fn update_profile(
    State(st): State<AppState>,
    Auth(user): Auth,
    Json(body): Json<ProfileBody>,
) -> ApiResult<Json<Value>> {
    if let Some(name) = &body.name {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err(ApiError::BadRequest("Name must be 1-80 characters.".into()));
        }
        sqlx::query("UPDATE users SET name = $2, profile_customized = TRUE, updated_at = now() WHERE id = $1")
            .bind(&user.id)
            .bind(name)
            .execute(&st.db)
            .await?;
    }
    match body.avatar_key {
        None => {}
        Some(None) => {
            // Back to initials. The SSO picture stays off too: the person chose this.
            sqlx::query(
                "UPDATE users SET avatar = NULL, avatar_key = NULL, profile_customized = TRUE,
                        updated_at = now() WHERE id = $1",
            )
            .bind(&user.id)
            .execute(&st.db)
            .await?;
        }
        Some(Some(key)) => {
            // Only a key we handed out for this person (see presign_avatar).
            if !key.starts_with(&format!("avatars/{}/", user.id)) || key.contains("..") {
                return Err(ApiError::BadRequest("Unknown picture.".into()));
            }
            let storage = st.storage.as_ref().ok_or_else(|| {
                ApiError::Unavailable("File storage isn't set up on this server.".into())
            })?;
            if !storage.exists(&key).await? {
                return Err(ApiError::BadRequest(
                    "The picture didn't finish uploading.".into(),
                ));
            }
            sqlx::query(
                "UPDATE users SET avatar_key = $2, profile_customized = TRUE, updated_at = now() WHERE id = $1",
            )
            .bind(&user.id)
            .bind(&key)
            .execute(&st.db)
            .await?;
        }
    }
    Ok(ok(users::me(&st, &user.id).await?, "Profile updated"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecordingBody {
    cloud_backup_enabled: Option<bool>,
    target_fps: Option<i32>,
    video_resolution: Option<i32>,
    audio_sample_rate: Option<i32>,
    noise_suppression: Option<bool>,
    auto_gain_control: Option<bool>,
    echo_cancellation: Option<bool>,
    recording_mode: Option<String>,
}

async fn update_recording(
    State(st): State<AppState>,
    Auth(user): Auth,
    Json(b): Json<RecordingBody>,
) -> ApiResult<Json<Value>> {
    if b.target_fps.is_some_and(|v| ![24, 25, 30, 60].contains(&v)) {
        return Err(ApiError::BadRequest(
            "Frame rate must be 24, 25, 30 or 60.".into(),
        ));
    }
    if b.video_resolution
        .is_some_and(|v| ![720, 1080, 2160].contains(&v))
    {
        return Err(ApiError::BadRequest(
            "Resolution must be 720, 1080 or 2160.".into(),
        ));
    }
    if b.audio_sample_rate
        .is_some_and(|v| ![44100, 48000].contains(&v))
    {
        return Err(ApiError::BadRequest(
            "Sample rate must be 44100 or 48000.".into(),
        ));
    }
    if b.recording_mode
        .as_deref()
        .is_some_and(|v| !["VIDEO_AND_AUDIO", "AUDIO_ONLY"].contains(&v))
    {
        return Err(ApiError::BadRequest(
            "Recording mode must be VIDEO_AND_AUDIO or AUDIO_ONLY.".into(),
        ));
    }
    sqlx::query(
        "UPDATE users SET
           cloud_backup_enabled = COALESCE($2, cloud_backup_enabled),
           target_fps           = COALESCE($3, target_fps),
           video_resolution     = COALESCE($4, video_resolution),
           audio_sample_rate    = COALESCE($5, audio_sample_rate),
           noise_suppression    = COALESCE($6, noise_suppression),
           auto_gain_control    = COALESCE($7, auto_gain_control),
           echo_cancellation    = COALESCE($8, echo_cancellation),
           recording_mode       = COALESCE($9, recording_mode),
           updated_at = now()
         WHERE id = $1",
    )
    .bind(&user.id)
    .bind(b.cloud_backup_enabled)
    .bind(b.target_fps)
    .bind(b.video_resolution)
    .bind(b.audio_sample_rate)
    .bind(b.noise_suppression)
    .bind(b.auto_gain_control)
    .bind(b.echo_cancellation)
    .bind(b.recording_mode)
    .execute(&st.db)
    .await?;
    Ok(ok(users::me(&st, &user.id).await?, "Settings saved"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PresignBody {
    content_type: String,
    size_bytes: u64,
}

/// Browser uploads the picture straight to storage, then saves the key with PATCH /profile.
async fn presign_avatar(
    State(st): State<AppState>,
    Auth(user): Auth,
    Json(b): Json<PresignBody>,
) -> ApiResult<Json<Value>> {
    let storage = st
        .storage
        .as_ref()
        .ok_or_else(|| ApiError::Unavailable("File storage isn't set up on this server.".into()))?;
    let ext = match b.content_type.as_str() {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => {
            return Err(ApiError::BadRequest(
                "Use a PNG, JPEG, WebP or GIF picture.".into(),
            ));
        }
    };
    if b.size_bytes == 0 || b.size_bytes > MAX_AVATAR_BYTES {
        return Err(ApiError::BadRequest("Pictures can be up to 5 MB.".into()));
    }
    let key = format!("avatars/{}/{}.{ext}", user.id, new_id());
    let url = storage.presign_put(&key, &b.content_type, b.size_bytes);
    Ok(ok(json!({ "url": url, "key": key }), "OK"))
}
