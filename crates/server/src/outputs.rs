//! Finished recordings ("final outputs") and their download links.
//! Shapes follow `apps/web/src/types/outputTypes.ts`.

use std::collections::HashMap;

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};

use crate::{
    auth::Auth,
    composite,
    error::{ApiError, ApiResult, ok},
    spaces::{ensure_can_manage, load_space},
    state::{AppState, new_id},
    worker,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/space/{space_id}", get(list_for_space))
        .route("/{id}/download", get(download))
        .route("/composite", post(combine))
}

fn opt_i64_string<S: Serializer>(v: &Option<i64>, s: S) -> Result<S::Ok, S::Error> {
    match v {
        Some(n) => s.serialize_str(&n.to_string()),
        None => s.serialize_none(),
    }
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Output {
    id: String,
    recording_session_id: String,
    space_id: Option<String>,
    #[sqlx(rename = "type")]
    #[serde(rename = "type")]
    kind: String,
    mode: String,
    variant: String,
    target_participant_id: Option<String>,
    source_recording_id: Option<String>,
    width: Option<i32>,
    height: Option<i32>,
    fps: Option<i32>,
    has_audio: Option<bool>,
    has_video: Option<bool>,
    video_label: Option<String>,
    audio_label: Option<String>,
    thumbnail_key: Option<String>,
    master_key: Option<String>,
    #[serde(skip)]
    audio_wav_key: Option<String>,
    mime_type: Option<String>,
    duration_ms: Option<i64>,
    #[serde(serialize_with = "opt_i64_string")]
    file_size: Option<i64>,
    status: String,
    error_message: Option<String>,
    /// 0-100 while a combined video is being made (again).
    progress: Option<i32>,
    options: Option<Value>,
    created_at: DateTime<Utc>,
}

const OUTPUT_COLS: &str = "id, recording_session_id, space_id, type, mode, variant, target_participant_id,
    source_recording_id, width, height, fps, has_audio, has_video, video_label, audio_label,
    thumbnail_key, master_key, audio_wav_key, mime_type, duration_ms, file_size, status,
    error_message, progress, options, created_at";

async fn list_for_space(State(st): State<AppState>, Auth(user): Auth, Path(space_id): Path<String>) -> ApiResult<Json<Value>> {
    let space = load_space(&st, &space_id).await?;
    ensure_can_manage(&st, &space, &user).await?;
    let outputs = sqlx::query_as::<_, Output>(sqlf!(
        "SELECT {OUTPUT_COLS} FROM final_outputs WHERE space_id = $1 ORDER BY created_at DESC"
    ))
    .bind(&space_id)
    .fetch_all(&st.db)
    .await?;

    type SessionRow = (String, Option<String>, String, DateTime<Utc>, Option<DateTime<Utc>>);
    let sessions: HashMap<String, Value> = sqlx::query_as::<_, SessionRow>(
        "SELECT id, title, space_recording_session_id, started_at, stopped_at
           FROM recording_sessions WHERE space_id = $1",
    )
    .bind(&space_id)
    .fetch_all(&st.db)
    .await?
    .into_iter()
    .map(|(id, title, take, started, stopped)| {
        let v = json!({ "id": id, "title": title, "spaceRecordingSessionId": take, "startedAt": started, "stoppedAt": stopped });
        (id, v)
    })
    .collect();

    type SourceRow = (String, String, bool, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>);
    let source_ids: Vec<String> = outputs.iter().filter_map(|o| o.source_recording_id.clone()).collect();
    let sources: HashMap<String, Value> = sqlx::query_as::<_, SourceRow>(
        "SELECT r.id, r.type, r.is_screen_share, p.id, p.display_name, p.role, u.name, u.avatar
           FROM participant_recordings r
           LEFT JOIN space_participants p ON p.id = r.participant_id
           LEFT JOIN users u ON u.id = p.user_id
          WHERE r.id = ANY($1)",
    )
    .bind(&source_ids)
    .fetch_all(&st.db)
    .await?
    .into_iter()
    .map(|(id, kind, screen, pid, display, role, name, avatar)| {
        let participant = pid.map(|pid| {
            json!({
                "id": pid, "displayName": display, "role": role,
                "user": name.map(|n| json!({ "name": n, "avatar": avatar })),
            })
        });
        let v = json!({ "id": id, "type": kind, "isScreenShare": screen, "participant": participant });
        (id, v)
    })
    .collect();

    let list: Vec<Value> = outputs
        .into_iter()
        .map(|o| {
            let mut v = serde_json::to_value(&o).unwrap_or_default();
            v["thumbnailUrl"] = match (&st.storage, &o.thumbnail_key) {
                (Some(s), Some(k)) => json!(s.presign_get(k, None)),
                _ => Value::Null,
            };
            v["recordingSession"] = sessions.get(&o.recording_session_id).cloned().unwrap_or(Value::Null);
            v["sourceRecording"] = o
                .source_recording_id
                .as_ref()
                .and_then(|id| sources.get(id))
                .cloned()
                .unwrap_or(Value::Null);
            v
        })
        .collect();
    let count = list.len();
    Ok(ok(json!({ "outputs": list, "count": count }), "Outputs retrieved successfully!"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CombineBody {
    recording_session_id: String,
    #[serde(flatten)]
    options: composite::Options,
}

/// Put everyone of a take in one video (or make it again with other options).
async fn combine(State(st): State<AppState>, Auth(user): Auth, Json(b): Json<CombineBody>) -> ApiResult<Json<Value>> {
    let (space_id, status): (Option<String>, String) =
        sqlx::query_as("SELECT space_id, status FROM recording_sessions WHERE id = $1")
            .bind(&b.recording_session_id)
            .fetch_optional(&st.db)
            .await?
            .ok_or_else(|| ApiError::NotFound("Recording not found!".into()))?;
    let space_id = space_id.unwrap_or_default();
    ensure_can_manage(&st, &load_space(&st, &space_id).await?, &user).await?;
    if status != "READY" {
        return Err(ApiError::BadRequest("Wait until everyone's recording has finished processing.".into()));
    }
    if !composite::can_combine(&st, &b.recording_session_id).await? {
        return Err(ApiError::BadRequest("This recording has only one track, so there's nothing to combine.".into()));
    }
    // Nothing changes while one is being made.
    let started: Option<String> = sqlx::query_scalar(
        "INSERT INTO final_outputs (id, recording_session_id, space_id, type, variant, status, options, progress)
         VALUES ($1, $2, $3, 'COMPOSITE', 'RAW', 'QUEUED', $4, 0)
         ON CONFLICT (recording_session_id) WHERE type = 'COMPOSITE' AND variant = 'RAW' DO UPDATE SET
            options = EXCLUDED.options, progress = 0, error_message = NULL, updated_at = now(),
            status = CASE WHEN final_outputs.status = 'READY' THEN 'READY' ELSE 'QUEUED' END
          WHERE final_outputs.progress IS NULL
         RETURNING id",
    )
    .bind(new_id())
    .bind(&b.recording_session_id)
    .bind(&space_id)
    .bind(sqlx::types::Json(b.options))
    .fetch_optional(&st.db)
    .await?;
    if let Some(id) = &started {
        worker::enqueue_composite(&st, id).await?;
    }
    Ok(ok(json!({ "started": started.is_some() }), "Making the combined video"))
}

#[derive(Deserialize)]
struct DownloadQuery {
    format: Option<String>,
    disposition: Option<String>,
}

fn ext_of(key: &str) -> &str {
    key.rsplit_once('.').map(|(_, e)| e).unwrap_or_default()
}

fn derived_key(key: &str, format: &str) -> String {
    match key.rsplit_once('.') {
        Some((stem, _)) => format!("{stem}.{format}"),
        None => format!("{key}.{format}"),
    }
}

/// A download URL in the requested format. The stored format is immediate;
/// another one is made on first request (202 `ready: false` until then; the
/// client polls).
async fn download(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(id): Path<String>,
    Query(q): Query<DownloadQuery>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let storage = st
        .storage
        .clone()
        .ok_or_else(|| ApiError::Unavailable("File storage is not configured on the server!".into()))?;
    let format = q.format.unwrap_or_else(|| "mp4".into()).to_lowercase();
    if !["webm", "mp4", "mp3", "wav"].contains(&format.as_str()) {
        return Err(ApiError::BadRequest("Unsupported format!".into()));
    }
    let output = sqlx::query_as::<_, Output>(sqlf!("SELECT {OUTPUT_COLS} FROM final_outputs WHERE id = $1"))
        .bind(&id)
        .fetch_optional(&st.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("Output not found!".into()))?;
    let space = load_space(&st, output.space_id.as_deref().unwrap_or_default()).await?;
    ensure_can_manage(&st, &space, &user).await?;
    let master = match (&output.master_key, output.status.as_str()) {
        (Some(k), "READY") => k.clone(),
        _ => return Err(ApiError::BadRequest("Recording is still processing!".into())),
    };
    let has_video = output.has_video == Some(true);
    if format == "mp4" && !has_video {
        return Err(ApiError::BadRequest("This recording has no video.".into()));
    }
    if (format == "mp3" || format == "wav") && output.has_audio == Some(false) {
        return Err(ApiError::BadRequest("This recording has no audio.".into()));
    }

    // The lossless WAV, when there is one, is the source for audio downloads.
    let source = match (&output.audio_wav_key, format.as_str()) {
        (Some(wav), "wav" | "mp3") => wav.clone(),
        _ => master,
    };
    let name = q.disposition.as_deref() != Some("inline");
    let download_name = format!(
        "casatune-{}-{}.{format}",
        if has_video { "video-audio" } else { "audio" },
        &output.id[output.id.len().saturating_sub(6)..]
    );
    let url_for = |key: &str| storage.presign_get(key, name.then_some(download_name.as_str()));

    let target = if ext_of(&source) == format {
        source.clone()
    } else if format == "webm" {
        return Err(ApiError::BadRequest("This recording downloads as MP4.".into()));
    } else {
        derived_key(&source, &format)
    };
    if target == source || storage.exists(&target).await.map_err(ApiError::Internal)? {
        return Ok((
            StatusCode::OK,
            ok(json!({ "ready": true, "format": format, "url": url_for(&target) }), "Download URL ready!"),
        ));
    }
    worker::enqueue_transcode(&st, &source, &target, &format).await?;
    Ok((
        StatusCode::ACCEPTED,
        ok(json!({ "ready": false, "format": format }), "Preparing download, try again shortly!"),
    ))
}
