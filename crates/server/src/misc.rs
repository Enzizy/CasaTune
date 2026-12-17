//! Small routes: health, usage/entitlements (unmetered in-house), LiveKit webhook.

use axum::{
    Json, Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    routing::{get, post},
};
use serde_json::{Value, json};

use crate::{
    auth::Auth,
    error::{ApiResult, ok},
    state::AppState,
    streams,
};

pub fn usage_routes() -> Router<AppState> {
    Router::new()
        .route("/", get(usage))
        .route("/entitlements", get(entitlements))
        .route("/heartbeat", post(heartbeat))
}

/// In-house: no plans, no metering. The web app still reads these shapes.
async fn usage(Auth(_): Auth) -> Json<Value> {
    ok(
        json!({
            "plan": "selfhost", "subscribed": true, "used": 0, "limit": null,
            "remaining": null, "resets_at": null, "exhausted": false, "warning": false
        }),
        "OK",
    )
}

async fn entitlements(Auth(_): Auth) -> Json<Value> {
    ok(
        json!({
            "plan": "selfhost",
            "metered": false,
            "recordingSecondsLimit": null,
            "resetsAt": null,
            "watermark": false,
            "cloudBackupAllowed": true,
            "maxVideoHeight": 2160,
            "maxFps": 60,
            "maxAudioSampleRate": 48000,
            "multitrack": true,
            "videoUpload": true,
            "maxUploadBytes": 10u64 * 1024 * 1024 * 1024,
            "retentionHours": null,
        }),
        "OK",
    )
}

async fn heartbeat(Auth(_): Auth) -> Json<Value> {
    ok(Value::Null, "Not metered")
}

pub async fn health(State(st): State<AppState>) -> (StatusCode, Json<Value>) {
    let db = sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(&st.db).await.is_ok();
    let code = if db { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE };
    (
        code,
        Json(json!({
            "ok": db,
            "database": db,
            "livekit": st.livekit.is_some(),
            "sso": st.cfg.oidc.iter().map(|p| p.id).collect::<Vec<_>>(),
            "version": env!("CARGO_PKG_VERSION"),
        })),
    )
}

/// LiveKit posts room/egress events here, signed with our API secret.
pub async fn livekit_webhook(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<StatusCode> {
    let Some(lk) = st.livekit.as_deref() else {
        return Ok(StatusCode::NOT_FOUND);
    };
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let body = String::from_utf8_lossy(&body);
    let event = match lk.webhook_receiver().receive(&body, auth) {
        Ok(e) => e,
        Err(e) => {
            tracing::warn!(error = %e, "rejected LiveKit webhook");
            return Ok(StatusCode::UNAUTHORIZED);
        }
    };
    tracing::debug!(event = %event.event, "LiveKit webhook");
    if let Some(info) = &event.egress_info {
        streams::on_egress_update(&st, info).await?;
    }
    if event.event == "participant_joined"
        && let (Some(room), Some(p)) = (&event.room, &event.participant)
    {
        crate::webinars::on_joined(&st, &room.name, &p.identity).await?;
    }
    // TODO(recordings): participant_joined/left, room_finished → port of
    // livekit-webhook-service (connection state, abandoned-take recovery).
    Ok(StatusCode::OK)
}
