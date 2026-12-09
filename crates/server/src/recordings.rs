//! Recording takes: sessions, per-participant tracks and their chunk uploads.
//!
//! Each participant records locally in their browser (up to 4K / 48 kHz) and
//! uploads short chunks straight to storage through presigned URLs, then
//! registers each chunk here. When every chunk of a track has landed, the
//! worker (`worker.rs`) stitches it into a finished file.
//!
//! Callers in a space are identified by their private participant session id
//! (guests have no account); the LiveKit identity is public, so it never
//! authorizes anything. Response shapes follow `apps/web/src/types/recordingTypes.ts`.

use std::collections::HashMap;

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};

use crate::{
    auth::{Auth, CurrentUser},
    error::{ApiError, ApiResult, ok},
    spaces::{ensure_can_manage, load_space},
    state::{AppState, new_id},
    worker,
};

/// Synced 3-2-1 lead-in every participant counts down before capturing.
const COUNTDOWN_MS: i64 = 3000;
/// A pause/resume takes effect this far ahead so every recorder flips at the
/// same server instant despite socket latency.
const PAUSE_LEAD_MS: i64 = 400;
/// A track whose creation kept failing may still register this long after stop.
const LATE_TRACK_GRACE_MS: i64 = 15 * 60 * 1000;
/// A chunk is a few seconds of media; even 4K stays far below this.
const MAX_SEGMENT_BYTES: i64 = 100 * 1024 * 1024;
const SEGMENT_EXTS: &[&str] = &["webm", "mp4", "mkv", "ogg", "pcm", "mov"];
const TRACK_TYPES: &[&str] = &["combined", "audio", "screen", "pcm"];
/// Re-finalizing a finished track waits this long for a burst of stragglers.
const STRAGGLER_DELAY_SECS: i64 = 30;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/session/start", post(start_session))
        .route("/session/{id}/stop", post(stop_session))
        .route("/session/{id}/pause", post(pause_session))
        .route("/session/{id}/resume", post(resume_session))
        .route(
            "/session/{id}",
            get(get_session).patch(rename_session).delete(delete_session),
        )
        .route("/space/{space_id}/active-session", get(get_active_session))
        .route("/space/{space_id}/sessions", get(list_sessions))
        .route("/participant", post(create_track))
        .route("/participant/{id}/complete", post(complete_track))
        .route("/segment/presign", post(presign_segment))
        .route("/segment", post(register_segment))
}

// ── Rows ─────────────────────────────────────────────────────────────────

#[derive(Serialize, sqlx::FromRow, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub source: String,
    pub space_id: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub space_recording_session_id: String,
    pub share_token: Option<String>,
    pub view_count: i32,
    pub started_at: DateTime<Utc>,
    pub stopped_at: Option<DateTime<Utc>>,
    pub status: String,
    pub paused_at: Option<DateTime<Utc>>,
    pub paused_ms: i64,
    pub cloud_backup: bool,
    pub target_fps: i32,
    pub video_resolution: i32,
    pub audio_sample_rate: i32,
    pub noise_suppression: bool,
    pub auto_gain_control: bool,
    pub echo_cancellation: bool,
    pub recording_mode: String,
    pub created_at: DateTime<Utc>,
}

pub const SESSION_COLS: &str = "id, source, space_id, title, description, space_recording_session_id,
    share_token, view_count, started_at, stopped_at, status, paused_at, paused_ms, cloud_backup,
    target_fps, video_resolution, audio_sample_rate, noise_suppression, auto_gain_control,
    echo_cancellation, recording_mode, created_at";

fn opt_i64_string<S: Serializer>(v: &Option<i64>, s: S) -> Result<S::Ok, S::Error> {
    match v {
        Some(n) => s.serialize_str(&n.to_string()),
        None => s.serialize_none(),
    }
}

#[derive(Serialize, sqlx::FromRow, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: String,
    pub recording_session_id: String,
    pub participant_id: Option<String>,
    #[sqlx(rename = "type")]
    #[serde(rename = "type")]
    pub kind: String,
    pub is_screen_share: bool,
    pub container: Option<String>,
    pub codec: Option<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub fps: Option<i32>,
    pub bitrate: Option<i32>,
    pub sample_rate: Option<i32>,
    pub channels: Option<i32>,
    pub has_audio: bool,
    pub has_video: bool,
    pub video_label: Option<String>,
    pub audio_label: Option<String>,
    pub start_offset_ms: Option<i64>,
    pub duration_ms: Option<i64>,
    pub last_chunk_at: Option<DateTime<Utc>>,
    pub merged_file_key: Option<String>,
    pub thumbnail_key: Option<String>,
    #[serde(serialize_with = "opt_i64_string")]
    pub file_size: Option<i64>,
    pub checksum: Option<String>,
    pub mime_type: Option<String>,
    pub status: String,
    pub processing_error: Option<String>,
    pub expected_segments: Option<i32>,
    pub uploaded_segments: i32,
    pub is_complete: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub const TRACK_COLS: &str = "id, recording_session_id, participant_id, type, is_screen_share,
    container, codec, width, height, fps, bitrate, sample_rate, channels, has_audio, has_video,
    video_label, audio_label, start_offset_ms, duration_ms, last_chunk_at, merged_file_key,
    thumbnail_key, file_size, checksum, mime_type, status, processing_error, expected_segments,
    uploaded_segments, is_complete, created_at, updated_at";

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Segment {
    id: String,
    participant_recording_id: String,
    sequence_number: i32,
    asset_key: String,
    start_ms: i64,
    duration_ms: i64,
    #[serde(serialize_with = "i64_string")]
    size_bytes: i64,
    checksum: Option<String>,
    sample_rate: Option<i32>,
    bit_depth: Option<i32>,
    channel_count: Option<i32>,
    status: String,
    uploaded_at: DateTime<Utc>,
}

fn i64_string<S: Serializer>(v: &i64, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&v.to_string())
}

const SEGMENT_COLS: &str = "id, participant_recording_id, sequence_number, asset_key, start_ms,
    duration_ms, size_bytes, checksum, sample_rate, bit_depth, channel_count, status, uploaded_at";

/// The `recording-started` payload. One formula everywhere (live broadcast,
/// join-room replay) so a late joiner lands on the same timeline.
pub fn started_payload(s: &Session) -> Value {
    json!({
        "sessionId": s.id,
        "spaceRecordingSessionId": s.space_recording_session_id,
        "startedAt": s.started_at.timestamp_millis() + COUNTDOWN_MS,
        "countdownMs": COUNTDOWN_MS,
        "videoResolution": s.video_resolution,
        "targetFps": s.target_fps,
        "audioSampleRate": s.audio_sample_rate,
        "noiseSuppression": s.noise_suppression,
        "autoGainControl": s.auto_gain_control,
        "echoCancellation": s.echo_cancellation,
        "recordingMode": if s.recording_mode == "AUDIO_ONLY" { "AUDIO_ONLY" } else { "VIDEO_AND_AUDIO" },
        "pausedMs": s.paused_ms,
        "pausedAt": s.paused_at.map(|t| t.timestamp_millis()),
    })
}

pub async fn active_session(st: &AppState, space_id: &str) -> ApiResult<Option<Session>> {
    Ok(sqlx::query_as::<_, Session>(sqlf!(
        "SELECT {SESSION_COLS} FROM recording_sessions
          WHERE space_id = $1 AND status = 'ACTIVE' ORDER BY started_at DESC LIMIT 1"
    ))
    .bind(space_id)
    .fetch_optional(&st.db)
    .await?)
}

async fn load_session(st: &AppState, id: &str) -> ApiResult<Session> {
    sqlx::query_as::<_, Session>(sqlf!("SELECT {SESSION_COLS} FROM recording_sessions WHERE id = $1"))
        .bind(id)
        .fetch_optional(&st.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("Recording session not found!".into()))
}

async fn load_track(st: &AppState, id: &str) -> ApiResult<Track> {
    sqlx::query_as::<_, Track>(sqlf!("SELECT {TRACK_COLS} FROM participant_recordings WHERE id = $1"))
        .bind(id)
        .fetch_optional(&st.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("Recording not found!".into()))
}

// ── Who is calling ───────────────────────────────────────────────────────

struct Caller {
    id: String,
    role: String,
}

/// The participant behind a private session id. `allow_inactive`: someone
/// who left must still finish uploading what they recorded while present.
async fn caller(st: &AppState, space_id: &str, session_id: &str, allow_inactive: bool) -> ApiResult<Option<Caller>> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT id, role FROM space_participants
          WHERE space_id = $1 AND participant_session_id = $2 AND (is_active OR $3)
          ORDER BY is_active DESC, joined_at DESC LIMIT 1",
    )
    .bind(space_id)
    .bind(session_id)
    .bind(allow_inactive)
    .fetch_optional(&st.db)
    .await?;
    Ok(row.map(|(id, role)| Caller { id, role }))
}

async fn active_caller(st: &AppState, space_id: &str, session_id: &str) -> ApiResult<Caller> {
    caller(st, space_id, session_id, false)
        .await?
        .ok_or_else(|| ApiError::Forbidden("You are not an active participant in this space!".into()))
}

async fn host_caller(st: &AppState, space_id: &str, session_id: &str, action: &str) -> ApiResult<Caller> {
    let c = active_caller(st, space_id, session_id).await?;
    if c.role != "HOST" && c.role != "CO_HOST" {
        return Err(ApiError::Forbidden(format!("Only host or co-host can {action} recording!")));
    }
    Ok(c)
}

/// The caller owns this track (and the track exists).
async fn owned_track(st: &AppState, track_id: &str, space_id: &str, session_id: &str) -> ApiResult<Track> {
    let c = caller(st, space_id, session_id, true)
        .await?
        .ok_or_else(|| ApiError::Forbidden("You are not a participant in this space!".into()))?;
    let track = load_track(st, track_id).await?;
    if track.participant_id.as_deref() != Some(c.id.as_str()) {
        return Err(ApiError::Forbidden("You can only upload to your own recordings!".into()));
    }
    Ok(track)
}

fn need(v: Option<String>, msg: &str) -> ApiResult<String> {
    v.map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::BadRequest(msg.into()))
}

/// Space host (or admin): may view, rename, delete and download recordings.
async fn ensure_space_owner(st: &AppState, space_id: &str, user: &CurrentUser) -> ApiResult<()> {
    let space = load_space(st, space_id).await?;
    ensure_can_manage(st, &space, user).await
}

// ── Sessions ─────────────────────────────────────────────────────────────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartBody {
    space_id: Option<String>,
    space_recording_session_id: Option<String>,
    participant_session_id: Option<String>,
}

fn pick<T: PartialEq + Copy>(value: T, allowed: &[T], default: T) -> T {
    if allowed.contains(&value) { value } else { default }
}

async fn start_session(State(st): State<AppState>, Auth(_user): Auth, Json(b): Json<StartBody>) -> ApiResult<Json<Value>> {
    let space_id = need(b.space_id, "Space ID is required!")?;
    let take_id = need(b.space_recording_session_id, "Space recording session ID is required!")?;
    let psid = need(b.participant_session_id, "Participant session ID is required!")?;
    host_caller(&st, &space_id, &psid, "start").await?;

    let space = load_space(&st, &space_id).await?;
    if space.status != "LIVE" {
        return Err(ApiError::BadRequest("Space is not currently live!".into()));
    }

    // Capture settings are chosen once per take from the host's preferences
    // and applied to every participant.
    let prefs: (i32, i32, i32, bool, bool, bool, String) = sqlx::query_as(
        "SELECT target_fps, video_resolution, audio_sample_rate, noise_suppression,
                auto_gain_control, echo_cancellation, recording_mode FROM users WHERE id = $1",
    )
    .bind(&space.host_id)
    .fetch_one(&st.db)
    .await?;
    let fps = pick(prefs.0, &[24, 30], 30);
    let resolution = pick(prefs.1, &[720, 1080, 2160], 2160);
    let rate = pick(prefs.2, &[44100, 48000], 48000);
    let mode = if prefs.6 == "AUDIO_ONLY" { "AUDIO_ONLY" } else { "VIDEO_AND_AUDIO" };

    // Claim the space atomically: a double click can't start two takes. A
    // stale RECORDING flag with no live take (a crash) doesn't block forever.
    let mut tx = st.db.begin().await?;
    let claimed = sqlx::query(
        "UPDATE spaces SET recording_status = 'RECORDING', updated_at = now()
          WHERE id = $1 AND status = 'LIVE'
            AND (recording_status <> 'RECORDING' OR NOT EXISTS
                 (SELECT 1 FROM recording_sessions WHERE space_id = $1 AND status = 'ACTIVE'))",
    )
    .bind(&space_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    let already = || ApiError::BadRequest("A recording session is already active!".into());
    if claimed == 0 {
        return Err(already());
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM recording_sessions WHERE space_id = $1")
        .bind(&space_id)
        .fetch_one(&mut *tx)
        .await?;
    let session = sqlx::query_as::<_, Session>(sqlf!(
        "INSERT INTO recording_sessions
           (id, space_id, space_recording_session_id, title, status, started_at, target_fps,
            video_resolution, audio_sample_rate, noise_suppression, auto_gain_control,
            echo_cancellation, recording_mode)
         VALUES ($1, $2, $3, $4, 'ACTIVE', now(), $5, $6, $7, $8, $9, $10, $11)
         RETURNING {SESSION_COLS}"
    ))
    .bind(new_id())
    .bind(&space_id)
    .bind(&take_id)
    .bind(format!("Recording {}", count + 1))
    .bind(fps)
    .bind(resolution)
    .bind(rate)
    .bind(prefs.3)
    .bind(prefs.4)
    .bind(prefs.5)
    .bind(mode)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => already(),
        _ => e.into(),
    })?;
    tx.commit().await?;

    // Tell everyone to start, from the server, the moment the take exists.
    st.realtime.recording_started(&space.join_code, started_payload(&session));

    let mut data = serde_json::to_value(&session).map_err(anyhow::Error::from)?;
    data["space"] = json!({ "id": space.id, "title": space.title, "joinCode": space.join_code });
    Ok(ok(data, "Recording session started successfully!"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostBody {
    space_id: Option<String>,
    participant_session_id: Option<String>,
}

async fn stop_session(
    State(st): State<AppState>,
    Auth(_user): Auth,
    Path(id): Path<String>,
    Json(b): Json<HostBody>,
) -> ApiResult<Json<Value>> {
    let space_id = need(b.space_id, "Space ID is required!")?;
    let psid = need(b.participant_session_id, "Participant session ID is required!")?;
    host_caller(&st, &space_id, &psid, "stop").await?;
    let session = load_session(&st, &id).await?;
    if session.space_id.as_deref() != Some(space_id.as_str()) {
        return Err(ApiError::NotFound("Recording session not found!".into()));
    }
    let session = stop(&st, session).await?;
    let space = load_space(&st, &space_id).await?;
    let mut data = serde_json::to_value(&session).map_err(anyhow::Error::from)?;
    data["space"] = json!({ "id": space.id, "title": space.title, "joinCode": space.join_code });
    Ok(ok(data, "Recording session stopped successfully!"))
}

/// Stop a take (idempotent: re-broadcasts the stop for one already stopped).
async fn stop(st: &AppState, session: Session) -> ApiResult<Session> {
    let space_id = session.space_id.clone().unwrap_or_default();
    let join_code: Option<String> = sqlx::query_scalar("SELECT join_code FROM spaces WHERE id = $1")
        .bind(&space_id)
        .fetch_optional(&st.db)
        .await?;
    if session.status != "ACTIVE" {
        if let Some(code) = &join_code {
            st.realtime.recording_stopped(code, &session.id);
        }
        return Ok(session);
    }
    let mut tx = st.db.begin().await?;
    // A take stopped while paused ends where the pause began.
    let updated = sqlx::query_as::<_, Session>(sqlf!(
        "UPDATE recording_sessions SET status = 'STOPPED', stopped_at = now()
          WHERE id = $1 AND status = 'ACTIVE' RETURNING {SESSION_COLS}"
    ))
    .bind(&session.id)
    .fetch_optional(&mut *tx)
    .await?;
    sqlx::query("UPDATE spaces SET recording_status = 'STOPPED', updated_at = now() WHERE id = $1")
        .bind(&space_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    if let Some(code) = &join_code {
        st.realtime.recording_stopped(code, &session.id);
    }
    worker::check_session(st, &session.id).await;
    Ok(updated.unwrap_or(session))
}

/// Every path that ends a space must stop its live take.
pub async fn stop_active_for_space(st: &AppState, space_id: &str) -> ApiResult<()> {
    while let Some(session) = active_session(st, space_id).await? {
        stop(st, session).await?;
    }
    Ok(())
}

async fn pause_session(
    State(st): State<AppState>,
    Auth(_u): Auth,
    Path(id): Path<String>,
    Json(b): Json<HostBody>,
) -> ApiResult<Json<Value>> {
    set_paused(st, id, b, true).await
}

async fn resume_session(
    State(st): State<AppState>,
    Auth(_u): Auth,
    Path(id): Path<String>,
    Json(b): Json<HostBody>,
) -> ApiResult<Json<Value>> {
    set_paused(st, id, b, false).await
}

/// Pause or resume a take for everyone, effective `PAUSE_LEAD_MS` from now.
/// Pausing a paused take (or resuming a running one) is a no-op.
async fn set_paused(st: AppState, id: String, b: HostBody, paused: bool) -> ApiResult<Json<Value>> {
    let space_id = need(b.space_id, "Space ID is required!")?;
    let psid = need(b.participant_session_id, "Participant session ID is required!")?;
    host_caller(&st, &space_id, &psid, if paused { "pause" } else { "resume" }).await?;
    let session = load_session(&st, &id).await?;
    if session.space_id.as_deref() != Some(space_id.as_str()) {
        return Err(ApiError::NotFound("Recording session not found!".into()));
    }
    if session.status != "ACTIVE" {
        return Err(ApiError::BadRequest("Recording session is not active!".into()));
    }
    let current = json!({
        "sessionId": session.id,
        "pausedMs": session.paused_ms,
        "pausedAt": session.paused_at.map(|t| t.timestamp_millis()),
        "resumedAt": null,
    });
    let message = if paused { "Recording paused!" } else { "Recording resumed!" };
    if paused == session.paused_at.is_some() {
        return Ok(ok(current, message));
    }
    let effective = Utc::now().timestamp_millis() + PAUSE_LEAD_MS;
    let payload = if paused {
        let at = DateTime::from_timestamp_millis(effective).unwrap_or_else(Utc::now);
        let n = sqlx::query(
            "UPDATE recording_sessions SET paused_at = $2
              WHERE id = $1 AND status = 'ACTIVE' AND paused_at IS NULL",
        )
        .bind(&session.id)
        .bind(at)
        .execute(&st.db)
        .await?
        .rows_affected();
        if n == 0 {
            return Ok(ok(current, message));
        }
        json!({ "sessionId": session.id, "pausedMs": session.paused_ms, "pausedAt": effective, "resumedAt": null })
    } else {
        let paused_at = session.paused_at.expect("checked above");
        let resumed_at = effective.max(paused_at.timestamp_millis());
        let length = resumed_at - paused_at.timestamp_millis();
        let n = sqlx::query(
            "UPDATE recording_sessions SET paused_at = NULL, paused_ms = paused_ms + $3
              WHERE id = $1 AND status = 'ACTIVE' AND paused_at = $2",
        )
        .bind(&session.id)
        .bind(paused_at)
        .bind(length)
        .execute(&st.db)
        .await?
        .rows_affected();
        if n == 0 {
            return Ok(ok(current, message));
        }
        json!({
            "sessionId": session.id,
            "pausedMs": session.paused_ms,
            "pausedAt": paused_at.timestamp_millis(),
            "resumedAt": resumed_at,
        })
    };
    if let Some(code) = sqlx::query_scalar::<_, String>("SELECT join_code FROM spaces WHERE id = $1")
        .bind(&space_id)
        .fetch_optional(&st.db)
        .await?
    {
        st.realtime.recording_pause_changed(&code, payload.clone());
    }
    Ok(ok(payload, message))
}

#[derive(Deserialize)]
struct RenameBody {
    title: Option<Value>,
    description: Option<Value>,
}

async fn rename_session(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(id): Path<String>,
    Json(b): Json<RenameBody>,
) -> ApiResult<Json<Value>> {
    let session = load_session(&st, &id).await?;
    ensure_space_owner(&st, session.space_id.as_deref().unwrap_or_default(), &user).await?;
    let title = match b.title {
        None => None,
        Some(v) => {
            let t = v.as_str().unwrap_or_default().trim().to_string();
            if t.is_empty() || t.chars().count() > 120 {
                return Err(ApiError::BadRequest("Recording title must be between 1 and 120 characters!".into()));
            }
            Some(t)
        }
    };
    let description = match b.description {
        None => None,
        Some(v) => {
            let d = v.as_str().unwrap_or_default().trim().to_string();
            if d.chars().count() > 2000 {
                return Err(ApiError::BadRequest("Description must be at most 2000 characters!".into()));
            }
            Some(d)
        }
    };
    if title.is_none() && description.is_none() {
        return Err(ApiError::BadRequest("Nothing to update!".into()));
    }
    let session = sqlx::query_as::<_, Session>(sqlf!(
        "UPDATE recording_sessions SET
            title = COALESCE($2, title),
            description = CASE WHEN $3::text IS NULL THEN description ELSE NULLIF($3, '') END
          WHERE id = $1 RETURNING {SESSION_COLS}"
    ))
    .bind(&id)
    .bind(title)
    .bind(description)
    .fetch_one(&st.db)
    .await?;
    Ok(ok(session, "Recording updated successfully!"))
}

async fn delete_session(State(st): State<AppState>, Auth(user): Auth, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let session = load_session(&st, &id).await?;
    let space_id = session.space_id.clone().unwrap_or_default();
    ensure_space_owner(&st, &space_id, &user).await?;
    if session.status == "ACTIVE" {
        return Err(ApiError::BadRequest("Stop the recording before deleting it!".into()));
    }
    sqlx::query("DELETE FROM recording_sessions WHERE id = $1").bind(&id).execute(&st.db).await?;
    if let Some(storage) = st.storage.clone() {
        let prefix = format!("spaces/{space_id}/sessions/{id}/");
        tokio::spawn(async move {
            if let Err(e) = storage.delete_prefix(&prefix).await {
                tracing::error!(error = %e, prefix, "deleting recording files failed");
            }
        });
    }
    Ok(ok(json!({ "id": id }), "Recording deleted permanently!"))
}

/// Participant info for tracks, keyed by participant id.
async fn participants_info(st: &AppState, ids: Vec<String>) -> ApiResult<HashMap<String, Value>> {
    type Row = (String, String, Option<String>, Option<String>, String, Option<String>, Option<String>, Option<String>);
    let rows: Vec<Row> =
        sqlx::query_as(
            "SELECT p.id, p.space_id, p.display_name, p.livekit_identity, p.role, u.id, u.name, u.avatar
               FROM space_participants p LEFT JOIN users u ON u.id = p.user_id
              WHERE p.id = ANY($1)",
        )
        .bind(&ids)
        .fetch_all(&st.db)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(id, space_id, display_name, identity, role, user_id, name, avatar)| {
            let user = user_id.map(|uid| json!({ "id": uid, "name": name, "avatar": avatar }));
            let v = json!({
                "id": id, "spaceId": space_id, "displayName": display_name,
                "livekitIdentity": identity, "role": role, "user": user,
            });
            (id, v)
        })
        .collect())
}

/// Tracks as JSON with their participant (and thumbnail URL when asked).
pub async fn tracks_json(st: &AppState, tracks: Vec<Track>, with_thumbnails: bool) -> ApiResult<Vec<Value>> {
    let ids: Vec<String> = tracks.iter().filter_map(|t| t.participant_id.clone()).collect();
    let people = participants_info(st, ids).await?;
    Ok(tracks
        .into_iter()
        .map(|t| {
            let mut v = serde_json::to_value(&t).unwrap_or_default();
            v["participant"] = t.participant_id.as_ref().and_then(|id| people.get(id)).cloned().unwrap_or(Value::Null);
            if with_thumbnails {
                v["thumbnailUrl"] = match (&st.storage, &t.thumbnail_key) {
                    (Some(s), Some(k)) => json!(s.presign_get(k, None)),
                    _ => Value::Null,
                };
            }
            v
        })
        .collect())
}

async fn session_tracks(st: &AppState, session_id: &str) -> ApiResult<Vec<Track>> {
    Ok(sqlx::query_as::<_, Track>(sqlf!(
        "SELECT {TRACK_COLS} FROM participant_recordings WHERE recording_session_id = $1 ORDER BY created_at"
    ))
    .bind(session_id)
    .fetch_all(&st.db)
    .await?)
}

async fn get_session(State(st): State<AppState>, Auth(user): Auth, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let session = load_session(&st, &id).await?;
    let space_id = session.space_id.clone().unwrap_or_default();
    let space = load_space(&st, &space_id).await?;
    let allowed = space.host_id == user.id
        || user.is_admin
        || sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM space_participants WHERE space_id = $1 AND user_id = $2)",
        )
        .bind(&space_id)
        .bind(&user.id)
        .fetch_one(&st.db)
        .await?;
    if !allowed {
        return Err(ApiError::Forbidden("You don't have access to this recording session!".into()));
    }
    let tracks = session_tracks(&st, &id).await?;
    let mut data = serde_json::to_value(&session).map_err(anyhow::Error::from)?;
    data["space"] = json!({ "id": space.id, "title": space.title, "joinCode": space.join_code, "hostId": space.host_id });
    data["participantRecordings"] = json!(tracks_json(&st, tracks, true).await?);
    Ok(ok(data, "Recording session retrieved successfully!"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActiveQuery {
    participant_session_id: Option<String>,
}

async fn get_active_session(
    State(st): State<AppState>,
    Path(space_id): Path<String>,
    Query(q): Query<ActiveQuery>,
) -> ApiResult<Json<Value>> {
    let psid = need(q.participant_session_id, "Participant session ID is required!")?;
    active_caller(&st, &space_id, &psid).await?;
    let session = active_session(&st, &space_id).await?;
    let message = if session.is_some() {
        "Active recording session retrieved successfully!"
    } else {
        "No active recording session."
    };
    Ok(ok(session, message))
}

async fn list_sessions(State(st): State<AppState>, Auth(user): Auth, Path(space_id): Path<String>) -> ApiResult<Json<Value>> {
    let space = load_space(&st, &space_id).await?;
    ensure_can_manage(&st, &space, &user).await?;
    let sessions = sqlx::query_as::<_, Session>(sqlf!(
        "SELECT {SESSION_COLS} FROM recording_sessions WHERE space_id = $1 ORDER BY started_at DESC"
    ))
    .bind(&space_id)
    .fetch_all(&st.db)
    .await?;
    let total = sessions.len();
    let mut out = Vec::with_capacity(total);
    for (i, session) in sessions.into_iter().enumerate() {
        let tracks = session_tracks(&st, &session.id).await?;
        let mut v = serde_json::to_value(&session).map_err(anyhow::Error::from)?;
        if session.title.is_none() || session.title.as_deref() == Some(space.title.as_str()) {
            v["title"] = json!(format!("Recording {}", total - i));
        }
        v["participantRecordings"] = json!(tracks_json(&st, tracks, true).await?);
        out.push(v);
    }
    Ok(ok(
        json!({ "sessions": out, "count": total }),
        "Recording sessions retrieved successfully!",
    ))
}

// ── Tracks ───────────────────────────────────────────────────────────────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateTrackBody {
    recording_session_id: Option<String>,
    participant_session_id: Option<String>,
    space_id: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    is_screen_share: Option<bool>,
    container: Option<String>,
    codec: Option<String>,
    width: Option<f64>,
    height: Option<f64>,
    fps: Option<f64>,
    bitrate: Option<f64>,
    sample_rate: Option<f64>,
    channels: Option<f64>,
    has_audio: Option<bool>,
    has_video: Option<bool>,
    video_label: Option<String>,
    audio_label: Option<String>,
    start_offset_ms: Option<f64>,
    resumable: Option<bool>,
}

fn int(v: Option<f64>) -> Option<i32> {
    v.filter(|n| n.is_finite()).map(|n| n.round().clamp(i32::MIN as f64, i32::MAX as f64) as i32)
}

async fn track_response(st: &AppState, track: Track, session: &Session, resume: Value) -> ApiResult<Value> {
    let mut v = tracks_json(st, vec![track], false).await?.remove(0);
    v["recordingSession"] = json!({
        "id": session.id,
        "spaceRecordingSessionId": session.space_recording_session_id,
        "spaceId": session.space_id,
        "status": session.status,
    });
    v["resume"] = resume;
    Ok(v)
}

async fn next_sequence(st: &AppState, track_id: &str) -> ApiResult<i32> {
    let max: Option<i32> =
        sqlx::query_scalar("SELECT max(sequence_number) FROM recording_segments WHERE participant_recording_id = $1")
            .bind(track_id)
            .fetch_one(&st.db)
            .await?;
    Ok(max.map_or(0, |m| m + 1))
}

async fn create_track(State(st): State<AppState>, Json(b): Json<CreateTrackBody>) -> ApiResult<Json<Value>> {
    let session_id = need(b.recording_session_id, "Recording session ID is required!")?;
    let space_id = need(b.space_id, "Space ID is required!")?;
    let kind = b.kind.filter(|k| k == "AUDIO" || k == "VIDEO")
        .ok_or_else(|| ApiError::BadRequest("Type must be AUDIO or VIDEO!".into()))?;
    let psid = need(b.participant_session_id, "Participant session ID is required!")?;
    let me = active_caller(&st, &space_id, &psid).await?;

    let session = load_session(&st, &session_id).await?;
    if session.space_id.as_deref() != Some(space_id.as_str()) {
        return Err(ApiError::NotFound("Participant not found!".into()));
    }
    let is_active = session.status == "ACTIVE";
    let in_grace = !is_active
        && session
            .stopped_at
            .is_some_and(|t| (Utc::now() - t).num_milliseconds() <= LATE_TRACK_GRACE_MS);
    if !is_active && !in_grace {
        return Err(ApiError::BadRequest("Recording session is not active!".into()));
    }
    let is_screen = b.is_screen_share.unwrap_or(false);
    let is_pcm = b.container.as_deref() == Some("pcm");

    // A refreshed tab or a rejoin continues the same camera/PCM track.
    if b.resumable == Some(true) && !is_screen {
        let existing = sqlx::query_as::<_, Track>(sqlf!(
            "SELECT {TRACK_COLS} FROM participant_recordings
              WHERE recording_session_id = $1 AND participant_id = $2 AND NOT is_screen_share
                AND type = $3 AND (COALESCE(container, '') = 'pcm') = $4
              ORDER BY created_at DESC LIMIT 1"
        ))
        .bind(&session_id)
        .bind(&me.id)
        .bind(&kind)
        .bind(is_pcm)
        .fetch_optional(&st.db)
        .await?;
        if let Some(mut track) = existing {
            if is_active && track.is_complete {
                track = sqlx::query_as::<_, Track>(sqlf!(
                    "UPDATE participant_recordings
                        SET is_complete = FALSE, status = 'UPLOADING', expected_segments = NULL, updated_at = now()
                      WHERE id = $1 RETURNING {TRACK_COLS}"
                ))
                .bind(&track.id)
                .fetch_one(&st.db)
                .await?;
            }
            let resume = json!({
                "nextSequenceNumber": next_sequence(&st, &track.id).await?,
                "startOffsetMs": track.start_offset_ms,
            });
            let data = track_response(&st, track, &session, resume).await?;
            return Ok(ok(data, "Participant recording created successfully!"));
        }
    }

    let start_offset = b.start_offset_ms.filter(|n| n.is_finite()).map(|n| n.max(0.0).round() as i64);
    let mut tx = st.db.begin().await?;
    let track = sqlx::query_as::<_, Track>(sqlf!(
        "INSERT INTO participant_recordings
           (id, recording_session_id, participant_id, type, is_screen_share, container, codec, width,
            height, fps, bitrate, sample_rate, channels, has_audio, has_video, video_label,
            audio_label, start_offset_ms, status)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,'UPLOADING')
         RETURNING {TRACK_COLS}"
    ))
    .bind(new_id())
    .bind(&session_id)
    .bind(&me.id)
    .bind(&kind)
    .bind(is_screen)
    .bind(&b.container)
    .bind(&b.codec)
    .bind(int(b.width))
    .bind(int(b.height))
    .bind(int(b.fps))
    .bind(int(b.bitrate))
    .bind(int(b.sample_rate))
    .bind(int(b.channels))
    .bind(b.has_audio.unwrap_or(false))
    .bind(b.has_video.unwrap_or(false))
    .bind(&b.video_label)
    .bind(&b.audio_label)
    .bind(start_offset)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("UPDATE space_participants SET has_recording = TRUE WHERE id = $1")
        .bind(&me.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    let resume = json!({ "nextSequenceNumber": 0, "startOffsetMs": track.start_offset_ms });
    let data = track_response(&st, track, &session, resume).await?;
    Ok(ok(data, "Participant recording created successfully!"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompleteBody {
    expected_segments: Option<f64>,
    participant_session_id: Option<String>,
    space_id: Option<String>,
    width: Option<f64>,
    height: Option<f64>,
}

/// The client reports how many chunks it RECORDED when it stops, without
/// waiting for uploads; the track completes once all of them have landed.
async fn complete_track(
    State(st): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<CompleteBody>,
) -> ApiResult<Json<Value>> {
    let expected = b
        .expected_segments
        .filter(|n| n.is_finite() && *n >= 0.0)
        .map(|n| n.round() as i32)
        .ok_or_else(|| {
            ApiError::BadRequest("Expected segments count is required and must be a non-negative number!".into())
        })?;
    let (Some(psid), Some(space_id)) = (b.participant_session_id, b.space_id) else {
        return Err(ApiError::BadRequest("Participant session ID and space ID are required!".into()));
    };
    let track = owned_track(&st, &id, &space_id, &psid).await?;

    let next_expected = track.expected_segments.unwrap_or(0).max(expected);
    let raised = track.expected_segments.is_some_and(|e| next_expected > e);
    // A shared screen can resize mid-capture: keep the largest frame seen.
    let (w, h) = (int(b.width).filter(|v| *v > 0), int(b.height).filter(|v| *v > 0));
    let grew = matches!((w, h), (Some(w), Some(h))
        if (w as i64) * (h as i64) > (track.width.unwrap_or(0) as i64) * (track.height.unwrap_or(0) as i64));
    let reopen = raised && track.is_complete && track.status == "UPLOADED";
    sqlx::query(
        "UPDATE participant_recordings SET
            expected_segments = $2,
            width = CASE WHEN $3 THEN $4 ELSE width END,
            height = CASE WHEN $3 THEN $5 ELSE height END,
            is_complete = CASE WHEN $6 THEN FALSE ELSE is_complete END,
            status = CASE WHEN $6 THEN 'UPLOADING' ELSE status END,
            updated_at = now()
          WHERE id = $1",
    )
    .bind(&id)
    .bind(next_expected)
    .bind(grew)
    .bind(w)
    .bind(h)
    .bind(reopen)
    .execute(&st.db)
    .await?;
    try_complete(&st, &id).await?;

    let track = load_track(&st, &id).await?;
    let segments: Vec<(String, i32, String)> = sqlx::query_as(
        "SELECT id, sequence_number, status FROM recording_segments
          WHERE participant_recording_id = $1 ORDER BY sequence_number",
    )
    .bind(&id)
    .fetch_all(&st.db)
    .await?;
    let message = if track.is_complete {
        "Recording marked as complete!"
    } else {
        "Recording completion tracked, still uploading segments!"
    };
    let mut v = tracks_json(&st, vec![track], false).await?.remove(0);
    v["segments"] = json!(
        segments
            .into_iter()
            .map(|(id, n, s)| json!({ "id": id, "sequenceNumber": n, "status": s }))
            .collect::<Vec<_>>()
    );
    Ok(ok(v, message))
}

/// Flip a track to complete once chunks 0..expected-1 are all registered,
/// whichever of /complete or the last chunk lands last. Exactly-once flip.
async fn try_complete(st: &AppState, track_id: &str) -> ApiResult<bool> {
    let flipped: Option<String> = sqlx::query_scalar(
        "UPDATE participant_recordings r SET
            is_complete = TRUE,
            uploaded_segments = (SELECT count(*) FROM recording_segments s WHERE s.participant_recording_id = r.id),
            status = CASE WHEN r.status = 'UPLOADING' THEN 'UPLOADED' ELSE r.status END,
            updated_at = now()
          WHERE r.id = $1 AND NOT r.is_complete AND r.expected_segments IS NOT NULL
            AND (SELECT count(DISTINCT s.sequence_number) FROM recording_segments s
                  WHERE s.participant_recording_id = r.id
                    AND s.sequence_number < r.expected_segments) = r.expected_segments
          RETURNING r.recording_session_id",
    )
    .bind(track_id)
    .fetch_optional(&st.db)
    .await?;
    if let Some(session_id) = flipped {
        worker::check_session(st, &session_id).await;
        return Ok(true);
    }
    Ok(false)
}

// ── Chunks ───────────────────────────────────────────────────────────────

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PresignBody {
    participant_recording_id: Option<String>,
    space_id: Option<String>,
    participant_session_id: Option<String>,
    track_type: Option<String>,
    sequence_number: Option<f64>,
    content_type: Option<String>,
    ext: Option<String>,
    size_bytes: Option<f64>,
}

/// A recorder mimeType, codecs included ("video/webm;codecs=vp9,opus").
fn valid_content_type(ct: &str) -> bool {
    let base = ct.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    let ok_base = matches!(
        base.as_str(),
        "video/webm" | "audio/webm" | "video/mp4" | "audio/mp4" | "video/x-matroska" | "audio/x-matroska"
            | "video/ogg" | "audio/ogg" | "audio/pcm-raw" | "application/octet-stream"
    );
    ok_base
        && ct.len() <= 200
        && ct.chars().all(|c| c.is_ascii_alphanumeric() || " ;=.,\"+-/_".contains(c))
}

async fn presign_segment(State(st): State<AppState>, Json(b): Json<PresignBody>) -> ApiResult<Json<Value>> {
    let storage = st
        .storage
        .clone()
        .ok_or_else(|| ApiError::Unavailable("File storage is not configured on the server!".into()))?;
    let track_id = need(b.participant_recording_id, "Participant recording ID is required!")?;
    let space_id = need(b.space_id, "Space ID is required!")?;
    let track_type = b
        .track_type
        .filter(|t| TRACK_TYPES.contains(&t.as_str()))
        .ok_or_else(|| ApiError::BadRequest("Valid track type is required!".into()))?;
    let ext = b.ext.unwrap_or_else(|| "webm".into());
    if !SEGMENT_EXTS.contains(&ext.as_str()) {
        return Err(ApiError::BadRequest("Unsupported file extension!".into()));
    }
    let content_type = b.content_type.unwrap_or_else(|| "application/octet-stream".into());
    if !valid_content_type(&content_type) {
        return Err(ApiError::BadRequest("Unsupported content type!".into()));
    }
    let size = b
        .size_bytes
        .filter(|n| n.fract() == 0.0 && *n > 0.0 && *n <= MAX_SEGMENT_BYTES as f64)
        .ok_or_else(|| ApiError::BadRequest("Chunk size is missing or too large!".into()))? as u64;
    let seq = b
        .sequence_number
        .filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n < i32::MAX as f64)
        .ok_or_else(|| ApiError::BadRequest("Sequence number is required and must be non-negative!".into()))?
        as i64;
    let psid = need(b.participant_session_id, "Participant session ID is required!")?;
    let track = owned_track(&st, &track_id, &space_id, &psid).await?;
    let participant = track.participant_id.clone().unwrap_or_default();
    let key = format!(
        "spaces/{space_id}/sessions/{}/{participant}/{track_id}/{track_type}/{seq}.{ext}",
        track.recording_session_id
    );
    let url = storage.presign_put(&key, &content_type, size);
    Ok(ok(json!({ "uploadUrl": url, "assetKey": key }), "Upload URL issued successfully!"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SegmentBody {
    participant_recording_id: Option<String>,
    space_recording_session_id: Option<String>,
    space_id: Option<String>,
    participant_session_id: Option<String>,
    sequence_number: Option<f64>,
    asset_key: Option<String>,
    start_ms: Option<f64>,
    duration_ms: Option<f64>,
    size_bytes: Option<f64>,
    checksum: Option<String>,
    sample_rate: Option<f64>,
    bit_depth: Option<f64>,
    channel_count: Option<f64>,
}

async fn register_segment(State(st): State<AppState>, Json(b): Json<SegmentBody>) -> ApiResult<Json<Value>> {
    let track_id = need(b.participant_recording_id, "Participant recording ID is required!")?;
    need(b.space_recording_session_id, "Space recording session ID is required!")?;
    let space_id = need(b.space_id, "Space ID is required!")?;
    let seq = b
        .sequence_number
        .filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n < i32::MAX as f64)
        .ok_or_else(|| ApiError::BadRequest("Sequence number is required and must be non-negative!".into()))?
        as i32;
    let key = need(b.asset_key, "Asset key is required!")?;
    let start_ms = b.start_ms.filter(|n| n.is_finite())
        .ok_or_else(|| ApiError::BadRequest("Start time (ms) is required!".into()))?;
    let duration_ms = b.duration_ms.filter(|n| n.is_finite())
        .ok_or_else(|| ApiError::BadRequest("Duration (ms) is required!".into()))?;
    let size = b.size_bytes.filter(|n| n.is_finite() && *n >= 0.0)
        .ok_or_else(|| ApiError::BadRequest("Size in bytes is required!".into()))?;
    let psid = need(b.participant_session_id, "Participant session ID is required!")?;
    owned_track(&st, &track_id, &space_id, &psid).await?;

    // The finalizer downloads whatever key is registered here: it must be a
    // chunk presigned for THIS track, never someone else's stored object.
    if !key.starts_with(&format!("spaces/{space_id}/")) || !key.contains(&format!("/{track_id}/")) || key.contains("..") {
        return Err(ApiError::BadRequest("Asset key does not belong to this recording!".into()));
    }

    let inserted = sqlx::query_as::<_, Segment>(sqlf!(
        "INSERT INTO recording_segments
           (id, participant_recording_id, sequence_number, asset_key, start_ms, duration_ms,
            size_bytes, checksum, sample_rate, bit_depth, channel_count, status)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,'UPLOADED')
         ON CONFLICT (participant_recording_id, sequence_number) DO NOTHING
         RETURNING {SEGMENT_COLS}"
    ))
    .bind(new_id())
    .bind(&track_id)
    .bind(seq)
    .bind(&key)
    .bind(start_ms.max(0.0).round() as i64)
    .bind(duration_ms.max(0.0).round() as i64)
    .bind(size.round() as i64)
    .bind(&b.checksum)
    .bind(int(b.sample_rate))
    .bind(int(b.bit_depth))
    .bind(int(b.channel_count))
    .fetch_optional(&st.db)
    .await?;

    let segment = match inserted {
        Some(segment) => {
            sqlx::query(
                "UPDATE participant_recordings
                    SET uploaded_segments = uploaded_segments + 1, last_chunk_at = now(), updated_at = now()
                  WHERE id = $1",
            )
            .bind(&track_id)
            .execute(&st.db)
            .await?;
            if let Err(e) = on_segment_arrived(&st, &track_id, seq).await {
                tracing::error!(error = %e, track_id, "post-chunk completion check failed");
            }
            segment
        }
        // A retried registration: the chunk is already in.
        None => sqlx::query_as::<_, Segment>(sqlf!(
            "SELECT {SEGMENT_COLS} FROM recording_segments
              WHERE participant_recording_id = $1 AND sequence_number = $2"
        ))
        .bind(&track_id)
        .bind(seq)
        .fetch_one(&st.db)
        .await?,
    };
    let mut v = serde_json::to_value(&segment).map_err(anyhow::Error::from)?;
    v["spaceId"] = json!(space_id);
    Ok(ok(v, "Segment created successfully!"))
}

/// Complete the track if this was the last missing chunk, or re-open a track
/// that already finalized so a straggler (a crashed tab's buffer uploaded
/// later) lands in the file instead of being ignored.
async fn on_segment_arrived(st: &AppState, track_id: &str, seq: i32) -> ApiResult<()> {
    let track = load_track(st, track_id).await?;
    if !track.is_complete {
        try_complete(st, track_id).await?;
        return Ok(());
    }
    if track.status != "READY" && track.status != "FAILED" {
        return Ok(());
    }
    let cleaned: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM recording_segments WHERE participant_recording_id = $1 AND status = 'PROCESSED')",
    )
    .bind(track_id)
    .fetch_one(&st.db)
    .await?;
    if cleaned {
        tracing::warn!(track_id, seq, "late chunk after chunk cleanup; keeping the existing file");
        return Ok(());
    }
    let reopened = sqlx::query(
        "UPDATE participant_recordings
            SET status = 'UPLOADED', expected_segments = GREATEST(COALESCE(expected_segments, 0), $2), updated_at = now()
          WHERE id = $1 AND status IN ('READY', 'FAILED')",
    )
    .bind(track_id)
    .bind(seq + 1)
    .execute(&st.db)
    .await?
    .rows_affected();
    if reopened == 1 {
        tracing::info!(track_id, seq, "late chunk for a finished track; rebuilding it");
        worker::enqueue_finalize(st, track_id, STRAGGLER_DELAY_SECS).await?;
    }
    Ok(())
}
