//! Livestreaming: saved destinations (YouTube, Facebook, Twitch, any RTMP)
//! and going live from a space through LiveKit Egress.
//!
//! One egress per live stream mixes the room and pushes it to every selected
//! destination at once. Destinations can be added or dropped while live.

use axum::{
    Json, Router,
    extract::{Path, State},
    routing::{get, patch, post},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    auth::{Auth, CurrentUser},
    crypto,
    error::{ApiError, ApiResult, ok},
    livekit::{LiveKit, StreamQuality},
    spaces::{ensure_can_manage, load_space},
    state::{AppState, new_id},
};

pub fn destination_routes() -> Router<AppState> {
    Router::new()
        .route("/destinations", get(list_destinations).post(create_destination))
        .route(
            "/destinations/{id}",
            patch(update_destination).delete(delete_destination),
        )
        .route("/platforms", get(platforms))
}

/// Mounted under /api/space/{space_id}/stream
pub fn space_stream_routes() -> Router<AppState> {
    Router::new()
        .route("/{space_id}/stream", get(status))
        .route("/{space_id}/stream/start", post(start))
        .route("/{space_id}/stream/stop", post(stop))
        .route("/{space_id}/stream/destinations", post(change_destinations))
        .route("/{space_id}/stream/layout", patch(change_layout))
}

// ── Platforms ────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Platform {
    Youtube,
    Facebook,
    Twitch,
    Custom,
}

impl Platform {
    fn as_db(self) -> &'static str {
        match self {
            Platform::Youtube => "YOUTUBE",
            Platform::Facebook => "FACEBOOK",
            Platform::Twitch => "TWITCH",
            Platform::Custom => "CUSTOM",
        }
    }

    /// Default ingest server. Facebook only accepts RTMPS.
    pub fn default_ingest(self) -> Option<&'static str> {
        match self {
            Platform::Youtube => Some("rtmps://a.rtmps.youtube.com/live2"),
            Platform::Facebook => Some("rtmps://live-api-s.facebook.com:443/rtmp"),
            Platform::Twitch => Some("rtmp://live.twitch.tv/app"),
            Platform::Custom => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Platform::Youtube => "YouTube",
            Platform::Facebook => "Facebook",
            Platform::Twitch => "Twitch",
            Platform::Custom => "Custom RTMP",
        }
    }
}

async fn platforms() -> Json<Value> {
    let list: Vec<Value> = [Platform::Youtube, Platform::Facebook, Platform::Twitch, Platform::Custom]
        .into_iter()
        .map(|p| json!({ "id": p, "label": p.label(), "defaultIngestUrl": p.default_ingest() }))
        .collect();
    ok(list, "OK")
}

fn validate_ingest(url: &str) -> ApiResult<String> {
    let url = url.trim().trim_end_matches('/').to_string();
    let parsed = url::Url::parse(&url)
        .map_err(|_| ApiError::BadRequest("Ingest URL isn't a valid URL.".into()))?;
    if !matches!(parsed.scheme(), "rtmp" | "rtmps") || parsed.host_str().is_none() {
        return Err(ApiError::BadRequest(
            "Ingest URL must start with rtmp:// or rtmps://".into(),
        ));
    }
    Ok(url)
}

fn validate_key(key: &str) -> ApiResult<String> {
    let key = key.trim().to_string();
    if key.is_empty() || key.len() > 512 || key.chars().any(char::is_whitespace) {
        return Err(ApiError::BadRequest("Stream key looks wrong (empty or has spaces).".into()));
    }
    Ok(key)
}

/// Full publish URL: ingest + "/" + key.
pub fn publish_url(ingest: &str, key: &str) -> String {
    format!("{}/{}", ingest.trim_end_matches('/'), key)
}

fn last4(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    chars[chars.len().saturating_sub(4)..].iter().collect()
}

// ── Destinations ─────────────────────────────────────────────────────────

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct DestinationView {
    id: String,
    platform: String,
    name: String,
    ingest_url: String,
    /// Never the key itself: "••••abcd".
    #[sqlx(rename = "stream_key_last4")]
    stream_key_hint: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const DEST_COLS: &str = "id, platform, name, ingest_url, stream_key_last4, created_at, updated_at";

fn mask(mut d: DestinationView) -> DestinationView {
    d.stream_key_hint = format!("••••{}", d.stream_key_hint);
    d
}

async fn list_destinations(State(st): State<AppState>, Auth(user): Auth) -> ApiResult<Json<Value>> {
    let rows = sqlx::query_as::<_, DestinationView>(sqlf!(
        "SELECT {DEST_COLS} FROM stream_destinations WHERE user_id = $1 ORDER BY created_at"
    ))
    .bind(&user.id)
    .fetch_all(&st.db)
    .await?;
    Ok(ok(rows.into_iter().map(mask).collect::<Vec<_>>(), "OK"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateDestination {
    platform: Platform,
    name: Option<String>,
    ingest_url: Option<String>,
    stream_key: String,
}

async fn create_destination(
    State(st): State<AppState>,
    Auth(user): Auth,
    Json(body): Json<CreateDestination>,
) -> ApiResult<Json<Value>> {
    let ingest = match (body.ingest_url.as_deref(), body.platform.default_ingest()) {
        (Some(u), _) if !u.trim().is_empty() => validate_ingest(u)?,
        (_, Some(default)) => default.to_string(),
        _ => return Err(ApiError::BadRequest("Custom destinations need an ingest URL.".into())),
    };
    let key = validate_key(&body.stream_key)?;
    let name = body
        .name
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| body.platform.label().to_string());
    let row = sqlx::query_as::<_, DestinationView>(sqlf!(
        "INSERT INTO stream_destinations
           (id, user_id, platform, name, ingest_url, stream_key_enc, stream_key_last4)
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING {DEST_COLS}"
    ))
    .bind(new_id())
    .bind(&user.id)
    .bind(body.platform.as_db())
    .bind(&name)
    .bind(&ingest)
    .bind(crypto::encrypt(&st.cfg.encryption_key, &key)?)
    .bind(last4(&key))
    .fetch_one(&st.db)
    .await?;
    Ok(ok(mask(row), "Destination saved"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateDestination {
    name: Option<String>,
    ingest_url: Option<String>,
    stream_key: Option<String>,
}

async fn update_destination(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(id): Path<String>,
    Json(body): Json<UpdateDestination>,
) -> ApiResult<Json<Value>> {
    let ingest = body.ingest_url.as_deref().map(validate_ingest).transpose()?;
    let key = body.stream_key.as_deref().map(validate_key).transpose()?;
    let enc = key
        .as_deref()
        .map(|k| crypto::encrypt(&st.cfg.encryption_key, k))
        .transpose()?;
    let row = sqlx::query_as::<_, DestinationView>(sqlf!(
        "UPDATE stream_destinations SET
            name = COALESCE($3, name),
            ingest_url = COALESCE($4, ingest_url),
            stream_key_enc = COALESCE($5, stream_key_enc),
            stream_key_last4 = COALESCE($6, stream_key_last4),
            updated_at = now()
         WHERE id = $1 AND user_id = $2 RETURNING {DEST_COLS}"
    ))
    .bind(&id)
    .bind(&user.id)
    .bind(body.name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()))
    .bind(ingest)
    .bind(enc)
    .bind(key.as_deref().map(last4))
    .fetch_optional(&st.db)
    .await?
    .ok_or_else(|| ApiError::NotFound("Destination not found.".into()))?;
    Ok(ok(mask(row), "Destination updated"))
}

async fn delete_destination(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let in_use: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM live_stream_targets t JOIN live_streams s ON s.id = t.live_stream_id
          WHERE t.destination_id = $1 AND t.status = 'ACTIVE' AND s.status IN ('STARTING','LIVE','ENDING'))",
    )
    .bind(&id)
    .fetch_one(&st.db)
    .await?;
    if in_use {
        return Err(ApiError::Conflict("That destination is live right now. Remove it from the stream first.".into()));
    }
    let n = sqlx::query("DELETE FROM stream_destinations WHERE id = $1 AND user_id = $2")
        .bind(&id)
        .bind(&user.id)
        .execute(&st.db)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ApiError::NotFound("Destination not found.".into()));
    }
    Ok(ok((), "Destination deleted"))
}

// ── Live streams ─────────────────────────────────────────────────────────

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct LiveStream {
    id: String,
    space_id: String,
    started_by: String,
    #[serde(skip)]
    egress_id: Option<String>,
    layout: String,
    show_camera_off: bool,
    status: String,
    error: Option<String>,
    started_at: DateTime<Utc>,
    ended_at: Option<DateTime<Utc>>,
}

const STREAM_COLS: &str =
    "id, space_id, started_by, egress_id, layout, show_camera_off, status, error, started_at, ended_at";

/// What goes in room metadata while live (see `LiveKit::set_live_metadata`).
fn live_meta(started_at: DateTime<Utc>, layout: &str, show_camera_off: bool) -> Value {
    json!({ "startedAt": started_at, "layout": layout, "showCameraOff": show_camera_off })
}

/// Tells everyone in the room whether it's on air: as a livestream, as a
/// webinar, or not at all.
pub async fn refresh_live_metadata(st: &AppState, space_id: &str) -> ApiResult<()> {
    let Some(lk) = st.livekit.as_deref() else {
        return Ok(());
    };
    let live = match active_stream(st, space_id).await? {
        Some(s) => Some(live_meta(s.started_at, &s.layout, s.show_camera_off)),
        // Webinar viewers see people with their camera off as a picture and
        // name, or an audio-only talk would be a blank screen.
        None => crate::webinars::on_air(st, space_id)
            .await?
            .map(|(at, layout)| live_meta(at, &layout, true)),
    };
    lk.set_live_metadata(&LiveKit::room_name(space_id), live).await;
    Ok(())
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct TargetView {
    destination_id: String,
    platform: String,
    name: String,
    status: String,
    error: Option<String>,
    added_at: DateTime<Utc>,
}

async fn active_stream(st: &AppState, space_id: &str) -> ApiResult<Option<LiveStream>> {
    Ok(sqlx::query_as::<_, LiveStream>(sqlf!(
        "SELECT {STREAM_COLS} FROM live_streams
         WHERE space_id = $1 AND status IN ('STARTING', 'LIVE', 'ENDING')"
    ))
    .bind(space_id)
    .fetch_optional(&st.db)
    .await?)
}

async fn stream_view(st: &AppState, s: LiveStream) -> ApiResult<Value> {
    let targets = sqlx::query_as::<_, TargetView>(
        "SELECT t.destination_id, d.platform, d.name, t.status, t.error, t.added_at
         FROM live_stream_targets t JOIN stream_destinations d ON d.id = t.destination_id
         WHERE t.live_stream_id = $1 ORDER BY t.added_at",
    )
    .bind(&s.id)
    .fetch_all(&st.db)
    .await?;
    let mut v = serde_json::to_value(&s).map_err(anyhow::Error::from)?;
    v["targets"] = serde_json::to_value(targets).map_err(anyhow::Error::from)?;
    Ok(v)
}

async fn status(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(space_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let space = load_space(&st, &space_id).await?;
    ensure_can_manage(&st, &space, &user).await?;
    let current = match active_stream(&st, &space_id).await? {
        Some(s) => Some(stream_view(&st, s).await?),
        None => None,
    };
    Ok(ok(json!({ "live": current.is_some(), "stream": current }), "OK"))
}

/// Destinations by id, owned by `user`, with decrypted publish URLs.
async fn resolve_destinations(
    st: &AppState,
    user: &CurrentUser,
    ids: &[String],
) -> ApiResult<Vec<(String, String)>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: String,
        ingest_url: String,
        stream_key_enc: String,
    }
    let rows = sqlx::query_as::<_, Row>(
        "SELECT id, ingest_url, stream_key_enc FROM stream_destinations
         WHERE user_id = $1 AND id = ANY($2)",
    )
    .bind(&user.id)
    .bind(ids)
    .fetch_all(&st.db)
    .await?;
    if rows.len() != ids.len() {
        return Err(ApiError::BadRequest("One or more destinations weren't found.".into()));
    }
    rows.into_iter()
        .map(|r| {
            let key = crypto::decrypt(&st.cfg.encryption_key, &r.stream_key_enc)?;
            Ok((r.id, publish_url(&r.ingest_url, &key)))
        })
        .collect()
}

pub fn valid_layout(layout: &str) -> bool {
    // LiveKit's built-in composite templates.
    matches!(layout, "speaker" | "speaker-light" | "speaker-dark" | "grid" | "grid-light" | "grid-dark" | "single-speaker")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartBody {
    destination_ids: Vec<String>,
    layout: Option<String>,
    #[serde(default)]
    quality: StreamQuality,
    /// Picture-and-name tiles for people with their camera off.
    #[serde(default)]
    show_camera_off: bool,
}

async fn start(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(space_id): Path<String>,
    Json(body): Json<StartBody>,
) -> ApiResult<Json<Value>> {
    let lk = st.livekit()?;
    let space = load_space(&st, &space_id).await?;
    ensure_can_manage(&st, &space, &user).await?;
    if space.status != "LIVE" {
        return Err(ApiError::BadRequest("The studio has to be live to stream.".into()));
    }
    let mut ids = body.destination_ids;
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Err(ApiError::BadRequest("Pick at least one destination.".into()));
    }
    let layout = body.layout.unwrap_or_else(|| "speaker".into());
    if !valid_layout(&layout) {
        return Err(ApiError::BadRequest("Unknown layout.".into()));
    }
    let targets = resolve_destinations(&st, &user, &ids).await?;

    // Claim the space first; the partial unique index stops a double start.
    let stream_id = new_id();
    let claimed = sqlx::query(
        "INSERT INTO live_streams (id, space_id, started_by, layout, show_camera_off, quality)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT DO NOTHING",
    )
    .bind(&stream_id)
    .bind(&space_id)
    .bind(&user.id)
    .bind(&layout)
    .bind(body.show_camera_off)
    .bind(body.quality.as_db())
    .execute(&st.db)
    .await?
    .rows_affected();
    if claimed == 0 {
        return Err(ApiError::Conflict("This studio is already live.".into()));
    }

    let room = space
        .livekit_room_name
        .clone()
        .unwrap_or_else(|| LiveKit::room_name(&space.id));
    let urls = targets.iter().map(|(_, u)| u.clone()).collect();
    // Before starting: the layout page reads its options from this as it loads.
    lk.set_live_metadata(&room, Some(live_meta(Utc::now(), &layout, body.show_camera_off)))
        .await;
    match lk.start_stream(&room, urls, &layout, body.quality).await {
        Ok(info) => {
            let mut tx = st.db.begin().await?;
            sqlx::query("UPDATE live_streams SET egress_id = $2 WHERE id = $1")
                .bind(&stream_id)
                .bind(&info.egress_id)
                .execute(&mut *tx)
                .await?;
            for (dest_id, _) in &targets {
                sqlx::query("INSERT INTO live_stream_targets (live_stream_id, destination_id) VALUES ($1, $2)")
                    .bind(&stream_id)
                    .bind(dest_id)
                    .execute(&mut *tx)
                    .await?;
            }
            tx.commit().await?;
        }
        Err(e) => {
            tracing::error!(error = ?e, space_id, "failed to start livestream");
            sqlx::query("UPDATE live_streams SET status = 'FAILED', error = $2, ended_at = now() WHERE id = $1")
                .bind(&stream_id)
                .bind(e.to_string())
                .execute(&st.db)
                .await?;
            refresh_live_metadata(&st, &space_id).await?;
            return Err(ApiError::Unavailable(
                "Couldn't start the stream. Check that LiveKit Egress is running.".into(),
            ));
        }
    }

    let s = active_stream(&st, &space_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("stream vanished after start"))?;
    Ok(ok(stream_view(&st, s).await?, "Going live"))
}

/// Stops whatever is streaming from a space. Used by "end call" too.
pub async fn stop_active_stream(st: &AppState, space_id: &str) -> ApiResult<bool> {
    let Some(s) = active_stream(st, space_id).await? else {
        return Ok(false);
    };
    if let Some(lk) = st.livekit.as_deref()
        && let Some(egress_id) = &s.egress_id
        && let Err(e) = lk.stop_egress(egress_id).await
    {
        // Already gone on LiveKit's side is fine; we still close our record.
        tracing::warn!(error = ?e, egress_id, "stop_egress failed");
    }
    sqlx::query("UPDATE live_streams SET status = 'ENDED', ended_at = now() WHERE id = $1")
        .bind(&s.id)
        .execute(&st.db)
        .await?;
    refresh_live_metadata(st, space_id).await?;
    Ok(true)
}

async fn stop(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(space_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let space = load_space(&st, &space_id).await?;
    ensure_can_manage(&st, &space, &user).await?;
    let stopped = stop_active_stream(&st, &space_id).await?;
    Ok(ok(json!({ "stopped": stopped }), if stopped { "Stream ended" } else { "Not live" }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangeDestinations {
    #[serde(default)]
    add: Vec<String>,
    #[serde(default)]
    remove: Vec<String>,
}

async fn change_destinations(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(space_id): Path<String>,
    Json(body): Json<ChangeDestinations>,
) -> ApiResult<Json<Value>> {
    let lk = st.livekit()?;
    let space = load_space(&st, &space_id).await?;
    ensure_can_manage(&st, &space, &user).await?;
    let s = active_stream(&st, &space_id)
        .await?
        .ok_or_else(|| ApiError::BadRequest("This studio isn't live.".into()))?;
    let egress_id = s
        .egress_id
        .clone()
        .ok_or_else(|| ApiError::Conflict("Stream is still starting, try again in a moment.".into()))?;

    // Destinations to remove may belong to whoever started the stream, so
    // look their URLs up by stream membership rather than by the caller.
    let add = if body.add.is_empty() { vec![] } else { resolve_destinations(&st, &user, &body.add).await? };
    let remove = {
        #[derive(sqlx::FromRow)]
        struct Row {
            destination_id: String,
            ingest_url: String,
            stream_key_enc: String,
            status: String,
        }
        // FAILED targets can be removed too: that's how "Retry" clears them
        // before adding them back.
        let rows = sqlx::query_as::<_, Row>(
            "SELECT t.destination_id, d.ingest_url, d.stream_key_enc, t.status
             FROM live_stream_targets t JOIN stream_destinations d ON d.id = t.destination_id
             WHERE t.live_stream_id = $1 AND t.status IN ('ACTIVE', 'FAILED')
               AND t.destination_id = ANY($2)",
        )
        .bind(&s.id)
        .bind(&body.remove)
        .fetch_all(&st.db)
        .await?;
        rows.into_iter()
            .map(|r| {
                let key = crypto::decrypt(&st.cfg.encryption_key, &r.stream_key_enc)?;
                Ok((r.destination_id, publish_url(&r.ingest_url, &key), r.status == "FAILED"))
            })
            .collect::<ApiResult<Vec<_>>>()?
    };

    if !add.is_empty() || !remove.is_empty() {
        let result = lk
            .update_stream(
                &egress_id,
                add.iter().map(|(_, u)| u.clone()).collect(),
                remove.iter().map(|(_, u, _)| u.clone()).collect(),
            )
            .await;
        // Egress may already have dropped a failed URL; removing only those
        // is allowed to "fail" on LiveKit's side.
        let only_failed_removals = add.is_empty() && remove.iter().all(|(_, _, failed)| *failed);
        if let Err(e) = result
            && !only_failed_removals
        {
            return Err(ApiError::Unavailable(format!("LiveKit refused the change: {e}")));
        }
    }

    for (dest_id, _) in &add {
        sqlx::query(
            "INSERT INTO live_stream_targets (live_stream_id, destination_id) VALUES ($1, $2)
             ON CONFLICT (live_stream_id, destination_id)
             DO UPDATE SET status = 'ACTIVE', removed_at = NULL, error = NULL",
        )
        .bind(&s.id)
        .bind(dest_id)
        .execute(&st.db)
        .await?;
    }
    for (dest_id, _, _) in &remove {
        sqlx::query(
            "UPDATE live_stream_targets SET status = 'REMOVED', removed_at = now()
             WHERE live_stream_id = $1 AND destination_id = $2",
        )
        .bind(&s.id)
        .bind(dest_id)
        .execute(&st.db)
        .await?;
    }
    Ok(ok(stream_view(&st, s).await?, "Destinations updated"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LayoutBody {
    layout: Option<String>,
    show_camera_off: Option<bool>,
}

async fn change_layout(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(space_id): Path<String>,
    Json(body): Json<LayoutBody>,
) -> ApiResult<Json<Value>> {
    let lk = st.livekit()?;
    if let Some(layout) = &body.layout
        && !valid_layout(layout)
    {
        return Err(ApiError::BadRequest("Unknown layout.".into()));
    }
    let space = load_space(&st, &space_id).await?;
    ensure_can_manage(&st, &space, &user).await?;
    let s = active_stream(&st, &space_id)
        .await?
        .ok_or_else(|| ApiError::BadRequest("This studio isn't live.".into()))?;
    let layout = body.layout.unwrap_or_else(|| s.layout.clone());
    let show_camera_off = body.show_camera_off.unwrap_or(s.show_camera_off);

    // LiveKit's built-in layouts switch through Egress. Our own layout page
    // follows room metadata instead, so the stream isn't reloaded.
    if lk.cfg.egress_template_url.is_none()
        && layout != s.layout
        && let Some(egress_id) = &s.egress_id
    {
        lk.update_layout(egress_id, &layout)
            .await
            .map_err(|e| ApiError::Unavailable(format!("LiveKit refused the change: {e}")))?;
    }
    sqlx::query("UPDATE live_streams SET layout = $2, show_camera_off = $3 WHERE id = $1")
        .bind(&s.id)
        .bind(&layout)
        .bind(show_camera_off)
        .execute(&st.db)
        .await?;
    let room = space
        .livekit_room_name
        .clone()
        .unwrap_or_else(|| LiveKit::room_name(&space.id));
    lk.set_live_metadata(&room, Some(live_meta(s.started_at, &layout, show_camera_off))).await;
    Ok(ok(json!({ "layout": layout, "showCameraOff": show_camera_off }), "Stream updated"))
}

/// Egress sometimes can't open its browser in time, typically the first stream
/// after the server has been idle ("page load error: websocket url timeout").
/// If a stream fails like that before it ever went live, start it once more
/// with the same destinations and options. Returns true if it was restarted.
async fn retry_failed_start(st: &AppState, info: &livekit_protocol::EgressInfo) -> ApiResult<bool> {
    let Some(lk) = st.livekit.as_deref() else {
        return Ok(false);
    };
    // Claim the one retry atomically, so a repeated webhook can't start two.
    #[derive(sqlx::FromRow)]
    struct Claimed {
        id: String,
        layout: String,
        quality: String,
    }
    let Some(s) = sqlx::query_as::<_, Claimed>(
        "UPDATE live_streams SET start_retries = start_retries + 1
         WHERE egress_id = $1 AND status = 'STARTING' AND start_retries = 0
         RETURNING id, layout, quality",
    )
    .bind(&info.egress_id)
    .fetch_optional(&st.db)
    .await?
    else {
        return Ok(false);
    };

    #[derive(sqlx::FromRow)]
    struct Target {
        ingest_url: String,
        stream_key_enc: String,
    }
    let targets = sqlx::query_as::<_, Target>(
        "SELECT d.ingest_url, d.stream_key_enc
         FROM live_stream_targets t JOIN stream_destinations d ON d.id = t.destination_id
         WHERE t.live_stream_id = $1 AND t.status = 'ACTIVE'",
    )
    .bind(&s.id)
    .fetch_all(&st.db)
    .await?;
    let urls = targets
        .iter()
        .map(|t| Ok(publish_url(&t.ingest_url, &crypto::decrypt(&st.cfg.encryption_key, &t.stream_key_enc)?)))
        .collect::<ApiResult<Vec<_>>>()?;
    if urls.is_empty() {
        return Ok(false);
    }

    tracing::warn!(egress_id = info.egress_id, error = info.error, "stream failed to start, retrying once");
    match lk
        .start_stream(&info.room_name, urls, &s.layout, StreamQuality::from_db(&s.quality))
        .await
    {
        Ok(new) => {
            sqlx::query("UPDATE live_streams SET egress_id = $2 WHERE id = $1")
                .bind(&s.id)
                .bind(&new.egress_id)
                .execute(&st.db)
                .await?;
            Ok(true)
        }
        Err(e) => {
            tracing::error!(error = ?e, "retrying the stream failed too");
            Ok(false)
        }
    }
}

/// Called from the LiveKit webhook with egress status changes.
pub async fn on_egress_update(st: &AppState, info: &livekit_protocol::EgressInfo) -> ApiResult<()> {
    use livekit_protocol::EgressStatus as S;
    let status = match S::try_from(info.status).unwrap_or(S::EgressStarting) {
        S::EgressStarting => "STARTING",
        S::EgressActive => "LIVE",
        S::EgressEnding => "ENDING",
        S::EgressComplete | S::EgressAborted => "ENDED",
        S::EgressFailed | S::EgressLimitReached => "FAILED",
    };
    if status == "FAILED" && retry_failed_start(st, info).await? {
        return Ok(());
    }
    let ended = matches!(status, "ENDED" | "FAILED");
    let matched = sqlx::query(
        "UPDATE live_streams SET status = $2,
            error = NULLIF($3, ''),
            ended_at = CASE WHEN $4 THEN COALESCE(ended_at, now()) ELSE ended_at END
         WHERE egress_id = $1",
    )
    .bind(&info.egress_id)
    .bind(status)
    .bind(&info.error)
    .bind(ended)
    .execute(&st.db)
    .await?
    .rows_affected();
    // Not one of ours any more (e.g. the egress a retry replaced): leave the
    // room's live status alone.
    if matched == 0 {
        return Ok(());
    }

    // Per-destination results come back keyed by publish URL (which embeds
    // the stream key), so match them by rebuilding each target's URL.
    let failed: Vec<&livekit_protocol::StreamInfo> = info
        .stream_results
        .iter()
        .filter(|r| r.status == livekit_protocol::stream_info::Status::Failed as i32)
        .collect();
    if !failed.is_empty() {
        #[derive(sqlx::FromRow)]
        struct Row {
            live_stream_id: String,
            destination_id: String,
            ingest_url: String,
            stream_key_enc: String,
        }
        let rows = sqlx::query_as::<_, Row>(
            "SELECT t.live_stream_id, t.destination_id, d.ingest_url, d.stream_key_enc
             FROM live_stream_targets t
             JOIN live_streams s ON s.id = t.live_stream_id
             JOIN stream_destinations d ON d.id = t.destination_id
             WHERE s.egress_id = $1 AND t.status = 'ACTIVE'",
        )
        .bind(&info.egress_id)
        .fetch_all(&st.db)
        .await?;
        for row in rows {
            let Ok(key) = crypto::decrypt(&st.cfg.encryption_key, &row.stream_key_enc) else {
                continue;
            };
            let url = publish_url(&row.ingest_url, &key);
            if let Some(result) = failed.iter().find(|r| r.url == url) {
                sqlx::query(
                    "UPDATE live_stream_targets SET status = 'FAILED', error = NULLIF($3, '')
                     WHERE live_stream_id = $1 AND destination_id = $2",
                )
                .bind(&row.live_stream_id)
                .bind(&row.destination_id)
                .bind(&result.error)
                .execute(&st.db)
                .await?;
            }
        }
    }

    if ended && let Some(space_id) = info.room_name.strip_prefix("space:") {
        refresh_live_metadata(st, space_id).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publish_url_joins_cleanly() {
        assert_eq!(
            publish_url("rtmp://live.twitch.tv/app/", "live_123"),
            "rtmp://live.twitch.tv/app/live_123"
        );
    }

    #[test]
    fn ingest_must_be_rtmp() {
        assert!(validate_ingest("rtmps://a.rtmps.youtube.com/live2").is_ok());
        assert!(validate_ingest("https://example.com").is_err());
        assert!(validate_ingest("not a url").is_err());
    }

    #[test]
    fn quality_round_trips_through_db() {
        for q in [StreamQuality::P720, StreamQuality::P1080] {
            assert_eq!(StreamQuality::from_db(q.as_db()).as_db(), q.as_db());
        }
        // Rows from before the column existed default to 1080p.
        assert_eq!(StreamQuality::from_db("p1080").as_db(), "p1080");
    }

    #[test]
    fn key_hint_is_last_four() {
        assert_eq!(last4("abcd-efgh-1234"), "1234");
        assert_eq!(last4("ab"), "ab");
    }

    #[test]
    fn keys_with_spaces_rejected() {
        assert!(validate_key("abc def").is_err());
        assert!(validate_key("  abc ").is_ok());
    }
}
