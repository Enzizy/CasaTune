//! Webinars: a public page where people sign up, then watch.
//!
//! A LIVE one is made in a normal studio session. Viewers join that session's
//! LiveKit room hidden and receive-only, and see the same layout a livestream
//! has, so it needs no Egress. An ON_DEMAND one (and a LIVE one's replay) plays
//! a video: an uploaded file or one of the studio's finished recordings.
//!
//! The public routes know people by the token in their own watch link. They
//! never reveal the studio's join code, who else signed up, or whether an email
//! address already has.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use anyhow::Result;
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::MissedTickBehavior;

use crate::{
    auth::{Auth, CurrentUser},
    crypto,
    error::{ApiError, ApiResult, ok},
    livekit::LiveKit,
    mailer::Mailer,
    spaces::{ensure_can_manage, insert_scheduled, load_space, looks_like_email},
    state::{AppState, new_id},
    storage::Storage,
    streams,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/recordings", get(recordings))
        .route("/space/{space_id}", get(for_space))
        .route("/{id}", get(detail).patch(update).delete(delete))
        .route("/{id}/start", post(start))
        .route("/{id}/end", post(end))
        .route("/{id}/video", post(set_video))
        .route("/{id}/video/upload", post(presign_upload))
        .route("/public/{slug}", get(public_page))
        .route("/public/{slug}/register", post(register))
        .route("/public/{slug}/watch", post(watch))
}

const MAX_TITLE: usize = 200;
const MAX_DESCRIPTION: usize = 5000;
const MAX_REGISTRATIONS: i64 = 1000;
/// The most S3 takes in a single upload.
const MAX_VIDEO_BYTES: u64 = 5 * 1024 * 1024 * 1024;
/// A video link has to outlast someone pausing halfway: every seek uses it.
const VIDEO_URL_TTL: Duration = Duration::from_secs(12 * 3600);
/// Watching pages check in every 15 s; this long without one means they left.
const WATCHING: &str = "interval '45 seconds'";
/// One left running (the host closed the browser) ends by itself.
const MAX_LIVE_HOURS: i32 = 12;

/// Viewers at once. Each one gets the cameras from this server directly, so
/// the limit protects its upload and the other apps on it.
fn max_viewers() -> i64 {
    static MAX: LazyLock<i64> = LazyLock::new(|| {
        std::env::var("WEBINAR_MAX_VIEWERS")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .filter(|n| *n > 0)
            .unwrap_or(50)
    });
    *MAX
}

#[derive(Serialize, sqlx::FromRow, Clone)]
#[serde(rename_all = "camelCase")]
struct Webinar {
    id: String,
    #[serde(skip)]
    user_id: String,
    kind: String,
    title: String,
    description: String,
    slug: String,
    space_id: Option<String>,
    starts_at: Option<DateTime<Utc>>,
    duration_minutes: i32,
    layout: String,
    live_at: Option<DateTime<Utc>>,
    ended_at: Option<DateTime<Utc>>,
    #[serde(skip)]
    cancelled_at: Option<DateTime<Utc>>,
    #[serde(skip)]
    video_key: Option<String>,
    video_output_id: Option<String>,
    created_at: DateTime<Utc>,
}

const COLS: &str = "id, user_id, kind, title, description, slug, space_id, starts_at,
    duration_minutes, layout, live_at, ended_at, cancelled_at, video_key, video_output_id, created_at";

impl Webinar {
    fn has_video(&self) -> bool {
        self.video_key.is_some() || self.video_output_id.is_some()
    }

    /// What the public page shows: sign up and wait (UPCOMING), watch LIVE,
    /// WATCH the video, or nothing to watch (DRAFT, ENDED, CANCELLED).
    fn state(&self) -> &'static str {
        if self.cancelled_at.is_some() {
            "CANCELLED"
        } else if self.kind == "ON_DEMAND" {
            if self.has_video() { "WATCH" } else { "DRAFT" }
        } else if self.ended_at.is_some() {
            if self.has_video() { "WATCH" } else { "ENDED" }
        } else if self.live_at.is_some() {
            "LIVE"
        } else {
            "UPCOMING"
        }
    }
}

fn not_found() -> ApiError {
    ApiError::NotFound("This webinar doesn't exist.".into())
}

async fn load(st: &AppState, id: &str) -> ApiResult<Webinar> {
    sqlx::query_as::<_, Webinar>(sqlf!("SELECT {COLS} FROM webinars WHERE id = $1"))
        .bind(id)
        .fetch_optional(&st.db)
        .await?
        .ok_or_else(not_found)
}

/// Only whoever made it (or an admin) sees or changes a webinar and its sign-ups.
async fn load_owned(st: &AppState, id: &str, user: &CurrentUser) -> ApiResult<Webinar> {
    let w = load(st, id).await?;
    if (w.user_id == user.id || user.is_admin) && w.cancelled_at.is_none() {
        Ok(w)
    } else {
        Err(not_found())
    }
}

/// Starting and ending is also for co-hosts of its studio session.
async fn load_runnable(st: &AppState, id: &str, user: &CurrentUser) -> ApiResult<Webinar> {
    let w = load(st, id).await?;
    if w.cancelled_at.is_some() {
        return Err(not_found());
    }
    if w.user_id == user.id || user.is_admin {
        return Ok(w);
    }
    let Some(space_id) = &w.space_id else {
        return Err(not_found());
    };
    ensure_can_manage(st, &load_space(st, space_id).await?, user).await?;
    Ok(w)
}

/// The host's view: the webinar, its numbers, and its studio session.
async fn views(st: &AppState, webinars: Vec<Webinar>) -> ApiResult<Vec<Value>> {
    let ids: Vec<String> = webinars.iter().map(|w| w.id.clone()).collect();
    type Counts = (String, i64, i64, i64);
    let counts: HashMap<String, Counts> = sqlx::query_as::<_, Counts>(sqlf!(
        "SELECT webinar_id, count(*), count(joined_at),
                count(*) FILTER (WHERE last_seen_at > now() - {WATCHING})
           FROM webinar_registrations WHERE webinar_id = ANY($1) GROUP BY webinar_id"
    ))
    .bind(&ids)
    .fetch_all(&st.db)
    .await?
    .into_iter()
    .map(|c| (c.0.clone(), c))
    .collect();
    let spaces: Vec<String> = webinars.iter().filter_map(|w| w.space_id.clone()).collect();
    let studios: HashMap<String, Value> = sqlx::query_as::<_, (String, String, String)>(
        "SELECT id, join_code, status FROM spaces WHERE id = ANY($1)",
    )
    .bind(&spaces)
    .fetch_all(&st.db)
    .await?
    .into_iter()
    .map(|(id, code, status)| (id, json!({ "joinCode": code, "status": status })))
    .collect();
    webinars
        .into_iter()
        .map(|w| {
            let mut v = serde_json::to_value(&w).map_err(anyhow::Error::from)?;
            let (_, registered, attended, watching) =
                counts.get(&w.id).cloned().unwrap_or_default();
            v["state"] = json!(w.state());
            v["hasVideo"] = json!(w.has_video());
            v["registered"] = json!(registered);
            v["attended"] = json!(attended);
            v["watching"] = json!(watching);
            v["maxViewers"] = json!(max_viewers());
            v["url"] = json!(format!("{}/webinar/{}", st.cfg.public_url, w.slug));
            v["studio"] = w
                .space_id
                .as_ref()
                .and_then(|id| studios.get(id))
                .cloned()
                .unwrap_or(Value::Null);
            Ok(v)
        })
        .collect()
}

async fn view(st: &AppState, w: Webinar) -> ApiResult<Value> {
    Ok(views(st, vec![w]).await?.pop().unwrap_or_default())
}

async fn list(State(st): State<AppState>, Auth(user): Auth) -> ApiResult<Json<Value>> {
    let all = sqlx::query_as::<_, Webinar>(sqlf!(
        "SELECT {COLS} FROM webinars WHERE user_id = $1 AND cancelled_at IS NULL
         ORDER BY COALESCE(starts_at, created_at) DESC LIMIT 200"
    ))
    .bind(&user.id)
    .fetch_all(&st.db)
    .await?;
    Ok(ok(views(&st, all).await?, "Webinars"))
}

/// The webinar made in a studio session, for the studio's Livestream panel.
async fn for_space(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(space_id): Path<String>,
) -> ApiResult<Json<Value>> {
    ensure_can_manage(&st, &load_space(&st, &space_id).await?, &user).await?;
    let w = sqlx::query_as::<_, Webinar>(sqlf!(
        "SELECT {COLS} FROM webinars WHERE space_id = $1 AND cancelled_at IS NULL"
    ))
    .bind(&space_id)
    .fetch_optional(&st.db)
    .await?;
    let v = match w {
        Some(w) => view(&st, w).await?,
        None => Value::Null,
    };
    Ok(ok(v, "OK"))
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Registration {
    id: String,
    name: String,
    email: String,
    joined_at: Option<DateTime<Utc>>,
    emailed_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

async fn detail(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let w = load_owned(&st, &id, &user).await?;
    let people = sqlx::query_as::<_, Registration>(
        "SELECT id, name, email, joined_at, emailed_at, created_at
           FROM webinar_registrations WHERE webinar_id = $1 ORDER BY created_at DESC",
    )
    .bind(&id)
    .fetch_all(&st.db)
    .await?;
    let video_url = video_url(&st, &w).await?;
    let mut v = view(&st, w).await?;
    v["registrations"] = serde_json::to_value(people).map_err(anyhow::Error::from)?;
    v["videoUrl"] = json!(video_url);
    Ok(ok(v, "OK"))
}

/// Every field is optional when updating; a missing one stays as it is.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WebinarBody {
    kind: Option<String>,
    title: Option<String>,
    description: Option<String>,
    starts_at: Option<DateTime<Utc>>,
    duration_minutes: Option<i32>,
    layout: Option<String>,
}

impl WebinarBody {
    fn clean(mut self) -> ApiResult<Self> {
        if let Some(title) = &mut self.title {
            *title = title.trim().to_string();
            if title.is_empty() || title.chars().count() > MAX_TITLE {
                return Err(ApiError::BadRequest(format!(
                    "The title must be 1-{MAX_TITLE} characters."
                )));
            }
        }
        if let Some(description) = &mut self.description {
            *description = description.trim().to_string();
            if description.chars().count() > MAX_DESCRIPTION {
                return Err(ApiError::BadRequest(format!(
                    "The description can be up to {MAX_DESCRIPTION} characters."
                )));
            }
        }
        self.duration_minutes = self.duration_minutes.map(|m| m.clamp(5, 12 * 60));
        if self
            .layout
            .as_deref()
            .is_some_and(|l| !streams::valid_layout(l))
        {
            return Err(ApiError::BadRequest("Unknown layout.".into()));
        }
        Ok(self)
    }
}

fn check_time(at: DateTime<Utc>) -> ApiResult<()> {
    if at < Utc::now() - chrono::Duration::minutes(5) {
        return Err(ApiError::BadRequest("Pick a time in the future.".into()));
    }
    Ok(())
}

/// Not guessable, so an unannounced webinar stays unannounced.
fn new_slug() -> String {
    crypto::random_token()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(12)
        .collect::<String>()
        .to_lowercase()
}

async fn create(
    State(st): State<AppState>,
    Auth(user): Auth,
    Json(body): Json<WebinarBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let body = body.clean()?;
    let title = body
        .title
        .ok_or_else(|| ApiError::BadRequest("A webinar needs a title.".into()))?;
    let live = match body.kind.as_deref() {
        Some("LIVE") => true,
        Some("ON_DEMAND") => false,
        _ => return Err(ApiError::BadRequest("Unknown kind of webinar.".into())),
    };
    let (space_id, starts_at) = if live {
        let at = body
            .starts_at
            .ok_or_else(|| ApiError::BadRequest("Pick when it starts.".into()))?;
        check_time(at)?;
        let space = insert_scheduled(&st, &user.id, &title, None, at, &[]).await?;
        (Some(space.id), Some(at))
    } else {
        (None, None)
    };
    let w = sqlx::query_as::<_, Webinar>(sqlf!(
        "INSERT INTO webinars (id, user_id, kind, title, description, slug, space_id, starts_at,
                               duration_minutes, layout)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING {COLS}"
    ))
    .bind(new_id())
    .bind(&user.id)
    .bind(if live { "LIVE" } else { "ON_DEMAND" })
    .bind(title)
    .bind(body.description.unwrap_or_default())
    .bind(new_slug())
    .bind(space_id)
    .bind(starts_at)
    .bind(body.duration_minutes.unwrap_or(60))
    .bind(body.layout.unwrap_or_else(|| "speaker".into()))
    .fetch_one(&st.db)
    .await?;
    Ok((
        StatusCode::CREATED,
        ok(view(&st, w).await?, "Webinar created"),
    ))
}

async fn update(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(id): Path<String>,
    Json(body): Json<WebinarBody>,
) -> ApiResult<Json<Value>> {
    let body = body.clean()?;
    // Co-hosts can change the layout (they run the show), nothing else.
    let only_layout = body.title.is_none()
        && body.description.is_none()
        && body.starts_at.is_none()
        && body.duration_minutes.is_none();
    let before = if only_layout {
        load_runnable(&st, &id, &user).await?
    } else {
        load_owned(&st, &id, &user).await?
    };
    let moved = body.starts_at.filter(|at| Some(*at) != before.starts_at);
    if let Some(at) = moved {
        if before.state() != "UPCOMING" {
            return Err(ApiError::BadRequest(
                "Only a webinar that hasn't started can be moved.".into(),
            ));
        }
        check_time(at)?;
    }
    let mut tx = st.db.begin().await?;
    let w = sqlx::query_as::<_, Webinar>(sqlf!(
        "UPDATE webinars SET
            title = COALESCE($2, title),
            description = COALESCE($3, description),
            starts_at = COALESCE($4, starts_at),
            duration_minutes = COALESCE($5, duration_minutes),
            layout = COALESCE($6, layout),
            updated_at = now()
          WHERE id = $1 RETURNING {COLS}"
    ))
    .bind(&id)
    .bind(&body.title)
    .bind(&body.description)
    .bind(moved)
    .bind(body.duration_minutes)
    .bind(&body.layout)
    .fetch_one(&mut *tx)
    .await?;
    if let Some(space_id) = &w.space_id {
        sqlx::query(
            "UPDATE spaces SET title = COALESCE($2, title),
                    scheduled_for = COALESCE($3, scheduled_for), updated_at = now()
              WHERE id = $1",
        )
        .bind(space_id)
        .bind(&body.title)
        .bind(moved)
        .execute(&mut *tx)
        .await?;
    }
    if moved.is_some() {
        // Tell everyone, and remind them again. Someone whose confirmation is
        // still waiting just gets it with the new time.
        sqlx::query(
            "UPDATE webinar_registrations SET
                email_due = CASE WHEN email_due = 'CONFIRM' THEN 'CONFIRM' ELSE 'MOVED' END,
                email_after = now(), email_tries = 0, reminder_queued = FALSE
              WHERE webinar_id = $1",
        )
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    if body.layout.is_some()
        && w.state() == "LIVE"
        && let Some(space_id) = &w.space_id
    {
        streams::refresh_live_metadata(&st, space_id).await?;
    }
    Ok(ok(view(&st, w).await?, "Webinar saved"))
}

/// Deleting one people are waiting for cancels it: they get an email, and the
/// page says so. It's removed for good a week later (see `tidy`).
async fn delete(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let w = load_owned(&st, &id, &user).await?;
    if w.state() == "LIVE" {
        return Err(ApiError::BadRequest("End the webinar first.".into()));
    }
    let mut tx = st.db.begin().await?;
    let waiting = if w.state() == "UPCOMING" {
        // Someone who never got an email doesn't need one saying it's off.
        sqlx::query(
            "UPDATE webinar_registrations SET
                email_due = CASE WHEN emailed_at IS NULL THEN NULL ELSE 'CANCELLED' END,
                email_after = now(), email_tries = 0
              WHERE webinar_id = $1",
        )
        .bind(&id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
    } else {
        0
    };
    let cancelled = waiting > 0;
    sqlx::query(if cancelled {
        "UPDATE webinars SET cancelled_at = now(), space_id = NULL, video_key = NULL WHERE id = $1"
    } else {
        "DELETE FROM webinars WHERE id = $1"
    })
    .bind(&id)
    .execute(&mut *tx)
    .await?;
    // Its studio session, unless it was used: that one may hold recordings.
    if let Some(space_id) = &w.space_id {
        sqlx::query("DELETE FROM spaces WHERE id = $1 AND status = 'SCHEDULED'")
            .bind(space_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    if let Some(storage) = st.storage.clone() {
        tokio::spawn(async move {
            if let Err(e) = storage.delete_prefix(&video_prefix(&w.id)).await {
                tracing::warn!(webinar = %w.id, error = %format!("{e:#}"), "deleting webinar video failed");
            }
        });
    }
    Ok(ok(
        json!({ "cancelled": cancelled }),
        if cancelled {
            "Webinar cancelled"
        } else {
            "Webinar deleted"
        },
    ))
}

// ── On air ───────────────────────────────────────────────────────────────

async fn start(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    st.livekit()?;
    let w = load_runnable(&st, &id, &user).await?;
    let Some(space_id) = w.space_id.clone().filter(|_| w.kind == "LIVE") else {
        return Err(ApiError::BadRequest("This webinar has no studio.".into()));
    };
    if load_space(&st, &space_id).await?.status != "LIVE" {
        return Err(ApiError::BadRequest(
            "Open the studio first, then start the webinar.".into(),
        ));
    }
    let w = sqlx::query_as::<_, Webinar>(sqlf!(
        "UPDATE webinars SET
            live_at = CASE WHEN ended_at IS NULL THEN COALESCE(live_at, now()) ELSE now() END,
            ended_at = NULL, updated_at = now()
          WHERE id = $1 RETURNING {COLS}"
    ))
    .bind(&id)
    .fetch_one(&st.db)
    .await?;
    streams::refresh_live_metadata(&st, &space_id).await?;
    Ok(ok(view(&st, w).await?, "The webinar is live"))
}

async fn end(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let w = load_runnable(&st, &id, &user).await?;
    if let Some(space_id) = &w.space_id {
        end_for_space(&st, space_id).await?;
    }
    Ok(ok(
        view(&st, load(&st, &id).await?).await?,
        "The webinar has ended",
    ))
}

/// Takes a session's webinar off air and its viewers out of the room, so they
/// don't hear what the speakers say afterwards. Nothing to do if it isn't live.
pub async fn end_for_space(st: &AppState, space_id: &str) -> ApiResult<()> {
    let ended: Option<String> = sqlx::query_scalar(
        "UPDATE webinars SET ended_at = now(), updated_at = now()
          WHERE space_id = $1 AND live_at IS NOT NULL AND ended_at IS NULL RETURNING id",
    )
    .bind(space_id)
    .fetch_optional(&st.db)
    .await?;
    if ended.is_none() {
        return Ok(());
    }
    if let Some(lk) = st.livekit.as_deref() {
        lk.remove_viewers(&LiveKit::room_name(space_id)).await;
    }
    streams::refresh_live_metadata(st, space_id).await
}

/// The host ended the call without going on air (a rehearsal): the webinar
/// gets a fresh session, as an ended one can't be reopened.
pub async fn renew_session(st: &AppState, space_id: &str) -> ApiResult<()> {
    let w = sqlx::query_as::<_, Webinar>(sqlf!(
        "SELECT {COLS} FROM webinars
          WHERE space_id = $1 AND live_at IS NULL AND cancelled_at IS NULL"
    ))
    .bind(space_id)
    .fetch_optional(&st.db)
    .await?;
    if let Some(w) = w
        && let Some(at) = w.starts_at
    {
        let space = insert_scheduled(st, &w.user_id, &w.title, None, at, &[]).await?;
        sqlx::query("UPDATE webinars SET space_id = $2 WHERE id = $1")
            .bind(&w.id)
            .bind(&space.id)
            .execute(&st.db)
            .await?;
    }
    Ok(())
}

/// Whether a session still has a webinar to run (so it can't be deleted alone).
pub async fn needs_space(st: &AppState, space_id: &str) -> ApiResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM webinars
          WHERE space_id = $1 AND ended_at IS NULL AND cancelled_at IS NULL)",
    )
    .bind(space_id)
    .fetch_one(&st.db)
    .await?)
}

/// When a session's webinar went live, and its layout; `None` when off air.
pub async fn on_air(st: &AppState, space_id: &str) -> ApiResult<Option<(DateTime<Utc>, String)>> {
    Ok(sqlx::query_as(
        "SELECT live_at, layout FROM webinars
          WHERE space_id = $1 AND live_at IS NOT NULL AND ended_at IS NULL",
    )
    .bind(space_id)
    .fetch_optional(&st.db)
    .await?)
}

/// A viewer's token outlives the webinar by a few minutes: turn away anyone
/// using it to come back after the end. Called from the LiveKit webhook.
pub async fn on_joined(st: &AppState, room: &str, identity: &str) -> ApiResult<()> {
    if let Some(space_id) = room.strip_prefix("space:")
        && identity.starts_with(VIEWER_PREFIX)
        && on_air(st, space_id).await?.is_none()
        && let Some(lk) = st.livekit.as_deref()
    {
        lk.remove(room, identity).await;
    }
    Ok(())
}

pub const VIEWER_PREFIX: &str = "viewer:";

// ── The video ────────────────────────────────────────────────────────────

fn video_prefix(id: &str) -> String {
    format!("webinars/{id}/")
}

fn storage(st: &AppState) -> ApiResult<&Storage> {
    st.storage.as_deref().ok_or_else(|| {
        ApiError::Unavailable("File storage is not configured on the server!".into())
    })
}

async fn video_url(st: &AppState, w: &Webinar) -> ApiResult<Option<String>> {
    let key = match (&w.video_key, &w.video_output_id) {
        (Some(key), _) => Some(key.clone()),
        (None, Some(output)) => sqlx::query_scalar::<_, Option<String>>(
            "SELECT master_key FROM final_outputs WHERE id = $1 AND status = 'READY'",
        )
        .bind(output)
        .fetch_optional(&st.db)
        .await?
        .flatten(),
        (None, None) => None,
    };
    Ok(match (key, st.storage.as_deref()) {
        (Some(key), Some(storage)) => Some(storage.presign_get_for(&key, VIDEO_URL_TTL)),
        _ => None,
    })
}

/// Finished videos from the host's own sessions.
async fn recordings(State(st): State<AppState>, Auth(user): Auth) -> ApiResult<Json<Value>> {
    #[derive(Serialize, sqlx::FromRow)]
    #[serde(rename_all = "camelCase")]
    struct Recording {
        id: String,
        title: String,
        person: Option<String>,
        is_screen_share: bool,
        /// Everyone in one video.
        is_combined: bool,
        duration_ms: Option<i64>,
        created_at: DateTime<Utc>,
    }
    let all = sqlx::query_as::<_, Recording>(
        "SELECT o.id, COALESCE(rs.title, s.title) AS title, p.display_name AS person,
                COALESCE(r.is_screen_share, FALSE) AS is_screen_share,
                o.type = 'COMPOSITE' AS is_combined, o.duration_ms, o.created_at
           FROM final_outputs o
           JOIN spaces s ON s.id = o.space_id
           JOIN recording_sessions rs ON rs.id = o.recording_session_id
           LEFT JOIN participant_recordings r ON r.id = o.source_recording_id
           LEFT JOIN space_participants p ON p.id = r.participant_id
          WHERE s.host_id = $1 AND o.status = 'READY' AND o.has_video AND o.master_key IS NOT NULL
          ORDER BY o.created_at DESC LIMIT 100",
    )
    .bind(&user.id)
    .fetch_all(&st.db)
    .await?;
    Ok(ok(all, "Recordings"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadBody {
    content_type: String,
    size: u64,
}

async fn presign_upload(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(id): Path<String>,
    Json(body): Json<UploadBody>,
) -> ApiResult<Json<Value>> {
    let w = load_owned(&st, &id, &user).await?;
    let ext = match body.content_type.as_str() {
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        // Others often don't play in every browser.
        _ => return Err(ApiError::BadRequest("Use an MP4 or WebM video.".into())),
    };
    if body.size == 0 || body.size > MAX_VIDEO_BYTES {
        return Err(ApiError::BadRequest("The video can be up to 5 GB.".into()));
    }
    let key = format!("{}{}.{ext}", video_prefix(&w.id), new_id());
    let url = storage(&st)?.presign_put(&key, &body.content_type, body.size);
    Ok(ok(json!({ "key": key, "url": url }), "Ready to upload"))
}

/// An uploaded file (`key`), a recording (`outputId`), or neither to take the
/// video off.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VideoBody {
    key: Option<String>,
    output_id: Option<String>,
}

async fn set_video(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(id): Path<String>,
    Json(body): Json<VideoBody>,
) -> ApiResult<Json<Value>> {
    let w = load_owned(&st, &id, &user).await?;
    if let Some(key) = &body.key
        && (!key.starts_with(&video_prefix(&w.id)) || !storage(&st)?.exists(key).await?)
    {
        return Err(ApiError::BadRequest(
            "The upload didn't arrive. Try again.".into(),
        ));
    }
    if let Some(output) = &body.output_id {
        let space_id: Option<String> = sqlx::query_scalar(
            "SELECT space_id FROM final_outputs
              WHERE id = $1 AND status = 'READY' AND has_video AND space_id IS NOT NULL",
        )
        .bind(output)
        .fetch_optional(&st.db)
        .await?;
        let space_id = space_id
            .ok_or_else(|| ApiError::BadRequest("That recording isn't available.".into()))?;
        ensure_can_manage(&st, &load_space(&st, &space_id).await?, &user).await?;
    }
    let after = sqlx::query_as::<_, Webinar>(sqlf!(
        "UPDATE webinars SET video_key = $2, video_output_id = $3, updated_at = now()
          WHERE id = $1 RETURNING {COLS}"
    ))
    .bind(&id)
    .bind(&body.key)
    .bind(body.output_id.as_ref().filter(|_| body.key.is_none()))
    .fetch_one(&st.db)
    .await?;
    if let Some(old) = w.video_key.filter(|old| Some(old) != body.key.as_ref())
        && let Some(storage) = &st.storage
        && let Err(e) = storage.delete(&old).await
    {
        tracing::warn!(webinar = %id, error = %format!("{e:#}"), "deleting the old video failed");
    }
    Ok(ok(view(&st, after).await?, "Video saved"))
}

// ── Public page ──────────────────────────────────────────────────────────

async fn by_slug(st: &AppState, slug: &str) -> ApiResult<Webinar> {
    sqlx::query_as::<_, Webinar>(sqlf!("SELECT {COLS} FROM webinars WHERE slug = $1"))
        .bind(slug)
        .fetch_optional(&st.db)
        .await?
        .ok_or_else(not_found)
}

async fn public_page(
    State(st): State<AppState>,
    Path(slug): Path<String>,
) -> ApiResult<Json<Value>> {
    let w = by_slug(&st, &slug).await?;
    let host: String = sqlx::query_scalar("SELECT name FROM users WHERE id = $1")
        .bind(&w.user_id)
        .fetch_one(&st.db)
        .await?;
    Ok(ok(
        json!({
            "title": w.title,
            "description": w.description,
            "kind": w.kind,
            "state": w.state(),
            "startsAt": w.starts_at,
            "durationMinutes": w.duration_minutes,
            "host": {
                "name": host,
                "avatar": crate::users::avatar_for(&st, &w.user_id).await?,
            },
            "sendsEmail": st.mailer.is_some(),
        }),
        "OK",
    ))
}

#[derive(Deserialize)]
struct RegisterBody {
    name: String,
    email: String,
    /// Hidden in the form; only bots fill it in.
    #[serde(default)]
    website: String,
}

async fn register(
    State(st): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    Json(body): Json<RegisterBody>,
) -> ApiResult<Json<Value>> {
    let w = by_slug(&st, &slug).await?;
    if !matches!(w.state(), "UPCOMING" | "LIVE" | "WATCH") {
        return Err(ApiError::BadRequest(
            "Sign-up for this webinar is closed.".into(),
        ));
    }
    let name: String = body.name.trim().chars().take(80).collect();
    let email = body.email.trim().to_lowercase();
    if name.is_empty() {
        return Err(ApiError::BadRequest("Enter your name.".into()));
    }
    if !looks_like_email(&email) || email.len() > 254 {
        return Err(ApiError::BadRequest("That isn't an email address.".into()));
    }
    if !body.website.is_empty() || !allow_sign_up(&client_ip(&headers)) {
        return Err(ApiError::Conflict(
            "Too many sign-ups. Try again in a few minutes.".into(),
        ));
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM webinar_registrations WHERE webinar_id = $1")
            .bind(&w.id)
            .fetch_one(&st.db)
            .await?;
    if count >= MAX_REGISTRATIONS {
        return Err(ApiError::Conflict("This webinar is full.".into()));
    }
    // Signing up twice gives the same link again, and the same answer, so the
    // form doesn't tell anyone who is already on the list.
    let token: String = sqlx::query_scalar(
        "INSERT INTO webinar_registrations (id, webinar_id, name, email, token)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (webinar_id, email) DO UPDATE SET email = EXCLUDED.email
         RETURNING token",
    )
    .bind(new_id())
    .bind(&w.id)
    .bind(&name)
    .bind(&email)
    .bind(crypto::random_token())
    .fetch_one(&st.db)
    .await?;
    Ok(ok(json!({ "token": token }), "You're signed up"))
}

/// The address the reverse proxy saw: it appends that one, so only the last
/// entry can be trusted.
fn client_ip(headers: &HeaderMap) -> String {
    headers
        .get_all("x-forwarded-for")
        .iter()
        .next_back()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .unwrap_or("local")
        .trim()
        .to_string()
}

const SIGN_UP_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Enough for an office signing up together, too few to mail-bomb people.
const SIGN_UPS_PER_WINDOW: u32 = 20;

fn allow_sign_up(ip: &str) -> bool {
    static SEEN: LazyLock<Mutex<HashMap<String, (Instant, u32)>>> = LazyLock::new(Mutex::default);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    seen.retain(|_, (since, _)| since.elapsed() < SIGN_UP_WINDOW);
    let (_, count) = seen.entry(ip.to_string()).or_insert((Instant::now(), 0));
    *count += 1;
    *count <= SIGN_UPS_PER_WINDOW
}

#[derive(Deserialize)]
struct WatchBody {
    token: String,
}

/// What someone who signed up can watch right now. The page asks again every
/// few seconds while waiting or live, which is also how we know who's there.
async fn watch(
    State(st): State<AppState>,
    Path(slug): Path<String>,
    Json(body): Json<WatchBody>,
) -> ApiResult<Json<Value>> {
    let w = by_slug(&st, &slug).await?;
    let (reg_id, name): (String, String) = sqlx::query_as(
        "SELECT id, name FROM webinar_registrations WHERE webinar_id = $1 AND token = $2",
    )
    .bind(&w.id)
    .bind(&body.token)
    .fetch_optional(&st.db)
    .await?
    .ok_or_else(|| ApiError::NotFound("This watch link isn't valid. Sign up again.".into()))?;

    let mut v = json!({ "state": w.state(), "startsAt": w.starts_at });
    match w.state() {
        "LIVE" => {
            let space_id = w.space_id.as_deref().ok_or_else(not_found)?;
            let others: i64 = sqlx::query_scalar(sqlf!(
                "SELECT count(*) FROM webinar_registrations
                  WHERE webinar_id = $1 AND id <> $2 AND last_seen_at > now() - {WATCHING}"
            ))
            .bind(&w.id)
            .bind(&reg_id)
            .fetch_one(&st.db)
            .await?;
            if others >= max_viewers() {
                v["full"] = json!(true);
                return Ok(ok(v, "Full"));
            }
            let token = st.livekit()?.viewer_token(
                &LiveKit::room_name(space_id),
                &format!("{VIEWER_PREFIX}{reg_id}"),
                &name,
            )?;
            v["live"] = json!({ "url": token.url, "token": token.token });
        }
        "WATCH" => v["videoUrl"] = json!(video_url(&st, &w).await?),
        _ => return Ok(ok(v, "OK")),
    }
    sqlx::query(
        "UPDATE webinar_registrations
            SET joined_at = COALESCE(joined_at, now()), last_seen_at = now()
          WHERE id = $1",
    )
    .bind(&reg_id)
    .execute(&st.db)
    .await?;
    Ok(ok(v, "OK"))
}

// ── Emails and upkeep ────────────────────────────────────────────────────

/// Emails kept back for session invites and post reminders: webinar emails
/// share the mail account's daily limit, and anyone can sign up.
const KEEP_FOR_OTHERS: i64 = 15;
const MAX_EMAIL_TRIES: i32 = 6;

pub fn spawn(st: AppState) {
    let upkeep = st.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(300));
        loop {
            tick.tick().await;
            if let Err(e) = tidy(&upkeep).await {
                tracing::error!(error = ?e, "webinar upkeep failed");
            }
        }
    });
    let Some(mailer) = st.mailer.clone() else {
        return;
    };
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(20));
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            match send_due(&st, &mailer).await {
                Ok(true) => {}
                // Nearly out of emails for today: look again in a while.
                Ok(false) => tokio::time::sleep(Duration::from_secs(600)).await,
                Err(e) => tracing::error!(error = ?e, "webinar emails failed"),
            }
        }
    });
}

async fn tidy(st: &AppState) -> Result<()> {
    let left_running: Vec<String> = sqlx::query_scalar(
        "SELECT space_id FROM webinars
          WHERE live_at < now() - make_interval(hours => $1) AND ended_at IS NULL
            AND space_id IS NOT NULL",
    )
    .bind(MAX_LIVE_HOURS)
    .fetch_all(&st.db)
    .await?;
    for space_id in left_running {
        end_for_space(st, &space_id).await?;
    }
    // Cancelled ones stay a week so the page can say so; then they go, with
    // the names and addresses of who signed up.
    sqlx::query("DELETE FROM webinars WHERE cancelled_at < now() - interval '7 days'")
        .execute(&st.db)
        .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Due {
    id: String,
    email: String,
    token: String,
    email_due: String,
    email_after: DateTime<Utc>,
    title: String,
    slug: String,
    host: String,
    starts_at: Option<DateTime<Utc>>,
    duration_minutes: i32,
}

/// `Ok(false)` when the day's emails are nearly used up.
async fn send_due(st: &AppState, mailer: &Mailer) -> Result<bool> {
    // An hour before the start, unless they signed up shortly before that and
    // just had their confirmation.
    sqlx::query(
        "UPDATE webinar_registrations r
            SET email_due = 'REMIND', email_after = now(), email_tries = 0, reminder_queued = TRUE
           FROM webinars w
          WHERE w.id = r.webinar_id AND r.email_due IS NULL AND NOT r.reminder_queued
            AND w.live_at IS NULL AND w.cancelled_at IS NULL
            AND w.starts_at BETWEEN now() AND now() + interval '1 hour'
            AND r.created_at < w.starts_at - interval '90 minutes'",
    )
    .execute(&st.db)
    .await?;
    // Nothing older than a day: switching email on later mustn't send a pile.
    let due: Vec<Due> = sqlx::query_as(
        "SELECT r.id, r.email, r.token, r.email_due, r.email_after, w.title, w.slug,
                u.name AS host, w.starts_at, w.duration_minutes
           FROM webinar_registrations r
           JOIN webinars w ON w.id = r.webinar_id
           JOIN users u ON u.id = w.user_id
          WHERE r.email_due IS NOT NULL
            AND r.email_after BETWEEN now() - interval '1 day' AND now()
            AND (r.email_due <> 'REMIND' OR w.starts_at > now())
          ORDER BY r.email_due = 'REMIND', r.email_after LIMIT 10",
    )
    .fetch_all(&st.db)
    .await?;
    if due.is_empty() {
        return Ok(true);
    }
    let mut left = mailer.left_today().await.unwrap_or(i64::MAX);
    for d in due {
        if left <= KEEP_FOR_OTHERS {
            tracing::warn!(
                left,
                "webinar emails wait: the day's email limit is nearly reached"
            );
            return Ok(false);
        }
        left -= 1;
        let (subject, text) = email(&d, &st.cfg.public_url);
        let sent = mailer.send(&d.email, &subject, &text, None).await;
        if let Err(e) = &sent {
            tracing::warn!(registration = %d.id, error = %format!("{e:#}"), "webinar email failed");
        }
        // Only if nothing new (a moved time, a cancellation) came due meanwhile.
        sqlx::query(
            "UPDATE webinar_registrations SET
                emailed_at = CASE WHEN $4 THEN now() ELSE emailed_at END,
                email_due = CASE WHEN $4 OR email_tries + 1 >= $5 THEN NULL ELSE email_due END,
                email_after = CASE WHEN $4 THEN email_after
                                   ELSE now() + make_interval(mins => (email_tries + 1) * 10) END,
                email_tries = email_tries + 1
              WHERE id = $1 AND email_due = $2 AND email_after = $3",
        )
        .bind(&d.id)
        .bind(&d.email_due)
        .bind(d.email_after)
        .bind(sent.is_ok())
        .bind(MAX_EMAIL_TRIES)
        .execute(&st.db)
        .await?;
    }
    Ok(true)
}

/// Opens Google Calendar with the webinar filled in.
fn calendar_link(title: &str, page: &str, start: DateTime<Utc>, minutes: i32) -> String {
    let stamp = |t: DateTime<Utc>| t.format("%Y%m%dT%H%M%SZ").to_string();
    let end = start + chrono::Duration::minutes(minutes.into());
    url::Url::parse_with_params(
        "https://calendar.google.com/calendar/render",
        [
            ("action", "TEMPLATE"),
            ("text", title),
            ("dates", &format!("{}/{}", stamp(start), stamp(end))),
            ("details", &format!("Watch: {page}")),
        ],
    )
    .map(String::from)
    .unwrap_or_default()
}

/// Nothing the person typed goes in: anyone can enter anyone's address, so it
/// would be a way to send strangers a message.
fn email(d: &Due, public_url: &str) -> (String, String) {
    let title = format!("\u{201c}{}\u{201d}", d.title);
    let host = &d.host;
    let link = format!("{public_url}/webinar/{}?t={}", d.slug, d.token);
    let (when, calendar) = match d.starts_at {
        Some(at) => (
            format!(
                "When: {} (the page shows your local time)\n",
                at.format("%A %-d %B %Y, %H:%M UTC")
            ),
            format!(
                "Add it to Google Calendar: {}\n\n",
                calendar_link(&d.title, &link, at, d.duration_minutes)
            ),
        ),
        None => Default::default(),
    };
    let watch = format!("{when}Watch: {link}\n\n");
    let footer = "The link is yours: please don't share it.\n";
    match d.email_due.as_str() {
        "MOVED" => (
            format!("New time: {title}"),
            format!("{host} moved the webinar {title}.\n\n{watch}{calendar}{footer}"),
        ),
        "REMIND" => (
            format!("Starting soon: {title}"),
            format!("The webinar {title} with {host} starts within the hour.\n\n{watch}{footer}"),
        ),
        "CANCELLED" => (
            format!("Cancelled: {title}"),
            format!("{host} cancelled the webinar {title}.\n\n{when}"),
        ),
        _ => (
            format!("You're signed up: {title}"),
            format!(
                "You're signed up for the webinar {title} with {host}.\n\n{watch}{calendar}{footer}\
                 Didn't sign up? You can ignore this email.\n"
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn webinar(kind: &str) -> Webinar {
        Webinar {
            id: "w1".into(),
            user_id: "u1".into(),
            kind: kind.into(),
            title: "Launch".into(),
            description: String::new(),
            slug: "abc".into(),
            space_id: None,
            starts_at: None,
            duration_minutes: 60,
            layout: "speaker".into(),
            live_at: None,
            ended_at: None,
            cancelled_at: None,
            video_key: None,
            video_output_id: None,
            created_at: Utc::now(),
        }
    }

    #[test]
    fn state_follows_the_show() {
        let mut w = webinar("LIVE");
        assert_eq!(w.state(), "UPCOMING");
        w.live_at = Some(Utc::now());
        assert_eq!(w.state(), "LIVE");
        w.ended_at = Some(Utc::now());
        assert_eq!(w.state(), "ENDED");
        w.video_output_id = Some("o1".into());
        assert_eq!(w.state(), "WATCH");
        w.cancelled_at = Some(Utc::now());
        assert_eq!(w.state(), "CANCELLED");

        let mut w = webinar("ON_DEMAND");
        assert_eq!(w.state(), "DRAFT");
        w.video_key = Some("k".into());
        assert_eq!(w.state(), "WATCH");
    }

    #[test]
    fn sign_ups_are_limited_per_address() {
        for _ in 0..SIGN_UPS_PER_WINDOW {
            assert!(allow_sign_up("test-1"));
        }
        assert!(!allow_sign_up("test-1"));
        assert!(allow_sign_up("test-2"));
    }

    #[test]
    fn only_the_proxys_address_counts() {
        let mut h = HeaderMap::new();
        assert_eq!(client_ip(&h), "local");
        h.insert("x-forwarded-for", "1.2.3.4, 5.6.7.8".parse().unwrap());
        assert_eq!(client_ip(&h), "5.6.7.8");
    }

    #[test]
    fn emails_have_the_link_and_time() {
        let mut d = Due {
            id: "r1".into(),
            email: "me@example.com".into(),
            token: "tok".into(),
            email_due: "CONFIRM".into(),
            email_after: Utc::now(),
            title: "Q&A night".into(),
            slug: "abc".into(),
            host: "Mia".into(),
            starts_at: Some("2026-12-25T10:00:00Z".parse().unwrap()),
            duration_minutes: 90,
        };
        let (subject, text) = email(&d, "https://studio.example.com");
        assert_eq!(subject, "You're signed up: \u{201c}Q&A night\u{201d}");
        assert!(text.contains("Watch: https://studio.example.com/webinar/abc?t=tok\n"));
        assert!(text.contains("Friday 25 December 2026, 10:00 UTC"));
        assert!(text.contains("text=Q%26A+night&dates=20261225T100000Z%2F20261225T113000Z"));
        d.email_due = "CANCELLED".into();
        assert!(!email(&d, "https://studio.example.com").1.contains("?t=tok"));
    }
}
