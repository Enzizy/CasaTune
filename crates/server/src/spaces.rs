//! Spaces (studio rooms) and joining them.
//!
//! Response shapes follow the web app's existing contract (camelCase,
//! `{ success, data, message }`).

use std::collections::HashMap;

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, patch, post},
};
use chrono::{DateTime, Utc};
use rand::RngExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    auth::{Auth, CurrentUser, MaybeAuth},
    error::{ApiError, ApiResult, ok},
    livekit::LiveKit,
    state::{AppState, new_id},
};

pub fn space_routes() -> Router<AppState> {
    Router::new()
        .route("/create", post(create))
        .route("/schedule", post(schedule))
        .route("/user", get(list_mine))
        .route("/code/{join_code}", get(by_code))
        .route("/{space_id}", get(by_id).patch(update).delete(delete_space))
        .route("/{space_id}/end", post(end))
        .route("/{space_id}/invite", post(invite))
}

pub fn participant_routes() -> Router<AppState> {
    Router::new()
        .route("/{space_id}/join", post(join))
        .route("/{space_id}/name", patch(rename_self))
        .route(
            "/{space_id}/participant/{participant_id}/role",
            patch(set_role),
        )
        .route("/{space_id}/participant/{participant_id}/kick", post(kick))
        .route(
            "/{space_id}/participant/{participant_id}/stop-track",
            post(stop_track),
        )
        .route(
            "/{space_id}/participant/{participant_id}/backstage",
            patch(set_backstage),
        )
}

#[derive(Serialize, sqlx::FromRow, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Space {
    pub id: String,
    pub host_id: String,
    pub title: String,
    pub description: Option<String>,
    pub join_code: String,
    pub livekit_room_name: Option<String>,
    pub status: String,
    pub recording_status: String,
    pub scheduled_for: Option<DateTime<Utc>>,
    pub invitees: Vec<String>,
    pub start_time: Option<DateTime<Utc>>,
    pub end_time: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub ended_reason: Option<String>,
    pub duration: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const SPACE_COLS: &str = "id, host_id, title, description, join_code, livekit_room_name, status,
    recording_status, scheduled_for, invitees, start_time, end_time, expires_at, ended_reason,
    duration, created_at, updated_at";

#[derive(Serialize, sqlx::FromRow, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Participant {
    pub id: String,
    pub space_id: String,
    #[serde(skip)]
    pub user_id: Option<String>,
    #[serde(skip)]
    #[allow(dead_code)]
    pub participant_session_id: String,
    pub livekit_identity: Option<String>,
    pub display_name: Option<String>,
    pub role: String,
    pub is_active: bool,
    pub is_guest: bool,
    pub joined_at: DateTime<Utc>,
    /// In the call but left out of the livestream.
    pub backstage: bool,
}

const PARTICIPANT_COLS: &str = "id, space_id, user_id, participant_session_id, livekit_identity,
    display_name, role, is_active, is_guest, joined_at, backstage";

pub async fn load_space(st: &AppState, space_id: &str) -> ApiResult<Space> {
    sqlx::query_as::<_, Space>(sqlf!("SELECT {SPACE_COLS} FROM spaces WHERE id = $1"))
        .bind(space_id)
        .fetch_optional(&st.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("Space not found!".into()))
}

/// Host, co-host, or admin: may end the call, go live, manage people.
pub async fn ensure_can_manage(st: &AppState, space: &Space, user: &CurrentUser) -> ApiResult<()> {
    if space.host_id == user.id || user.is_admin {
        return Ok(());
    }
    let co_host: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM space_participants
          WHERE space_id = $1 AND user_id = $2 AND role IN ('HOST', 'CO_HOST'))",
    )
    .bind(&space.id)
    .bind(&user.id)
    .fetch_one(&st.db)
    .await?;
    if co_host {
        Ok(())
    } else {
        Err(ApiError::Forbidden(
            "Only the host or a co-host can do that.".into(),
        ))
    }
}

/// Short, readable, unambiguous: "kpz-wqhm-tra".
fn generate_join_code() -> String {
    const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz";
    let mut rng = rand::rng();
    let mut part = |n: usize| -> String {
        (0..n)
            .map(|_| ALPHABET[rng.random_range(0..ALPHABET.len())] as char)
            .collect()
    };
    format!("{}-{}-{}", part(3), part(4), part(3))
}

fn valid_join_code(code: &str) -> bool {
    (3..=64).contains(&code.len())
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateBody {
    title: Option<String>,
    description: Option<String>,
    join_code: Option<String>,
    participant_session_id: String,
}

async fn create(
    State(st): State<AppState>,
    Auth(user): Auth,
    Json(body): Json<CreateBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let session_id = body.participant_session_id.trim().to_string();
    if session_id.is_empty() {
        return Err(ApiError::BadRequest(
            "Participant session ID is required!".into(),
        ));
    }
    let requested = body.join_code.map(|c| c.trim().to_string());
    if let Some(code) = &requested
        && !valid_join_code(code)
    {
        return Err(ApiError::BadRequest(
            "Join code must be 3-64 letters, digits, - or _.".into(),
        ));
    }

    // The client may retry a create with its own room id: if this host already
    // owns that live space, hand it back instead of failing.
    if let Some(code) = &requested
        && let Some(existing) = sqlx::query_as::<_, Space>(sqlf!(
            "SELECT {SPACE_COLS} FROM spaces WHERE join_code = $1"
        ))
        .bind(code)
        .fetch_optional(&st.db)
        .await?
    {
        if existing.host_id == user.id && existing.status == "LIVE" {
            return Ok((StatusCode::CREATED, ok(existing, "Space resumed")));
        }
        return Err(ApiError::Conflict(
            "A space with this join code already exists!".into(),
        ));
    }

    let title = body
        .title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| format!("{}'s Studio", user.name));
    let description = body
        .description
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty());

    for _ in 0..5 {
        let id = new_id();
        let code = requested.clone().unwrap_or_else(generate_join_code);
        let mut tx = st.db.begin().await?;
        let inserted = sqlx::query_as::<_, Space>(sqlf!(
            "INSERT INTO spaces (id, host_id, title, description, join_code, livekit_room_name,
                                 status, start_time)
             VALUES ($1, $2, $3, $4, $5, $6, 'LIVE', now())
             ON CONFLICT (join_code) DO NOTHING
             RETURNING {SPACE_COLS}"
        ))
        .bind(&id)
        .bind(&user.id)
        .bind(&title)
        .bind(&description)
        .bind(&code)
        .bind(LiveKit::room_name(&id))
        .fetch_optional(&mut *tx)
        .await?;
        let Some(space) = inserted else {
            if requested.is_some() {
                return Err(ApiError::Conflict(
                    "A space with this join code already exists!".into(),
                ));
            }
            continue;
        };
        let participant_id = new_id();
        sqlx::query(
            "INSERT INTO space_participants
               (id, space_id, user_id, participant_session_id, livekit_identity, display_name, role)
             VALUES ($1, $2, $3, $4, $5, $6, 'HOST')",
        )
        .bind(&participant_id)
        .bind(&space.id)
        .bind(&user.id)
        .bind(&session_id)
        .bind(format!("participant:{participant_id}"))
        .bind(&user.name)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok((
            StatusCode::CREATED,
            ok(space, "Space created and started successfully!"),
        ));
    }
    Err(ApiError::Conflict(
        "Couldn't allocate a join code, please retry.".into(),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScheduleBody {
    title: Option<String>,
    description: Option<String>,
    scheduled_for: DateTime<Utc>,
    duration_minutes: Option<i64>,
    #[serde(default)]
    invitees: Vec<String>,
}

const MAX_INVITEES: usize = 50;

pub fn looks_like_email(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !s
            .chars()
            .any(|c| c.is_whitespace() || c == ',' || c == ';' || c == '<' || c == '>')
}

/// A session that starts when the first person joins.
pub async fn insert_scheduled(
    st: &AppState,
    host_id: &str,
    title: &str,
    description: Option<&str>,
    scheduled_for: DateTime<Utc>,
    invitees: &[String],
) -> ApiResult<Space> {
    for _ in 0..5 {
        let id = new_id();
        let space = sqlx::query_as::<_, Space>(sqlf!(
            "INSERT INTO spaces (id, host_id, title, description, join_code, livekit_room_name,
                                 status, scheduled_for, invitees)
             VALUES ($1, $2, $3, $4, $5, $6, 'SCHEDULED', $7, $8)
             ON CONFLICT (join_code) DO NOTHING
             RETURNING {SPACE_COLS}"
        ))
        .bind(&id)
        .bind(host_id)
        .bind(title)
        .bind(description)
        .bind(generate_join_code())
        .bind(LiveKit::room_name(&id))
        .bind(scheduled_for)
        .bind(invitees)
        .fetch_optional(&st.db)
        .await?;
        if let Some(space) = space {
            return Ok(space);
        }
    }
    Err(ApiError::Conflict(
        "Couldn't allocate a join code, please retry.".into(),
    ))
}

/// A session for later: it shows on the calendar, invitees get an email with a
/// calendar invite (when SMTP is set up), and it starts when someone joins.
async fn schedule(
    State(st): State<AppState>,
    Auth(user): Auth,
    Json(body): Json<ScheduleBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    if body.scheduled_for < Utc::now() - chrono::Duration::minutes(5) {
        return Err(ApiError::BadRequest("Pick a time in the future.".into()));
    }
    let minutes = body.duration_minutes.unwrap_or(60).clamp(5, 12 * 60);
    let title = body
        .title
        .map(|t| t.trim().chars().take(200).collect::<String>())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| format!("{}'s Studio", user.name));
    let description = body
        .description
        .map(|d| d.trim().chars().take(2000).collect::<String>())
        .filter(|d| !d.is_empty());
    let mut invitees: Vec<String> = Vec::new();
    for email in body.invitees {
        let email = email.trim().to_lowercase();
        if !looks_like_email(&email) {
            return Err(ApiError::BadRequest(format!(
                "\"{email}\" isn't an email address."
            )));
        }
        if !invitees.contains(&email) {
            invitees.push(email);
        }
    }
    if invitees.len() > MAX_INVITEES {
        return Err(ApiError::BadRequest(format!(
            "Invite up to {MAX_INVITEES} people at a time."
        )));
    }

    let space = insert_scheduled(
        &st,
        &user.id,
        &title,
        description.as_deref(),
        body.scheduled_for,
        &invitees,
    )
    .await?;

    // Send in the background: the host shouldn't wait on the mail server.
    let emailed = st.mailer.is_some() && !invitees.is_empty();
    if let Some(mailer) = st.mailer.clone()
        && !invitees.is_empty()
    {
        let invite = crate::mailer::Invite {
            uid: space.id.clone(),
            title: title.clone(),
            about: description.clone().unwrap_or_default(),
            link: format!("{}/{}", st.cfg.public_url, space.join_code),
            start: body.scheduled_for,
            end: body.scheduled_for + chrono::Duration::minutes(minutes),
            host_name: user.name.clone(),
            host_email: user.email.clone(),
        };
        let db = st.db.clone();
        tokio::spawn(async move {
            match mailer.invite(&invite, &invitees).await {
                Ok(Some(event_id)) => {
                    let saved =
                        sqlx::query("UPDATE spaces SET calendar_event_id = $2 WHERE id = $1")
                            .bind(&invite.uid)
                            .bind(&event_id)
                            .execute(&db)
                            .await;
                    if let Err(e) = saved {
                        tracing::warn!(space = %invite.uid, error = %e, "saving calendar event id failed");
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!(space = %invite.uid, error = %format!("{e:#}"), "schedule invites failed")
                }
            }
        });
    }
    let message = if emailed {
        "Session scheduled and invites sent"
    } else {
        "Session scheduled"
    };
    // The space itself, plus whether invites went out by email.
    let mut v = serde_json::to_value(&space).map_err(anyhow::Error::from)?;
    v["emailed"] = json!(emailed);
    Ok((StatusCode::CREATED, ok(v, message)))
}

#[derive(Deserialize)]
struct InviteBody {
    email: String,
}

/// Email someone the link to a session (from the call's invite panel).
async fn invite(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(space_id): Path<String>,
    Json(body): Json<InviteBody>,
) -> ApiResult<Json<Value>> {
    let mailer = st.mailer.clone().ok_or_else(|| {
        ApiError::Unavailable("Email isn't set up on this server. Copy the link instead.".into())
    })?;
    let email = body.email.trim().to_lowercase();
    if !looks_like_email(&email) {
        return Err(ApiError::BadRequest("That isn't an email address.".into()));
    }
    let space = load_space(&st, &space_id).await?;
    ensure_can_manage(&st, &space, &user).await?;
    if space.status == "ENDED" {
        return Err(ApiError::BadRequest("This session has ended.".into()));
    }
    let link = format!("{}/{}", st.cfg.public_url, space.join_code);
    let subject = format!(
        "{} invited you to join \u{201c}{}\u{201d}",
        user.name, space.title
    );
    let text = format!(
        "{} invited you to join \u{201c}{}\u{201d} on CasaTune.\n\nJoin: {link}\n\n\
         No account needed: open the link, allow your camera and microphone, and type your name.\n",
        user.name, space.title,
    );
    // In the background: with retries, Google can take longer than the app waits.
    let (space_id, reply_to) = (space.id.clone(), user.email.clone());
    let to = email.clone();
    tokio::spawn(async move {
        if let Err(e) = mailer.send(&to, &subject, &text, Some(&reply_to)).await {
            tracing::warn!(space = %space_id, error = %format!("{e:#}"), "invite email failed");
        }
    });
    sqlx::query(
        "UPDATE spaces SET invitees = array_append(invitees, $2), updated_at = now()
         WHERE id = $1 AND NOT ($2 = ANY(invitees))",
    )
    .bind(&space.id)
    .bind(&email)
    .execute(&st.db)
    .await?;
    Ok(ok(json!({ "sent": true }), "Invite on its way"))
}

#[derive(Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    q: String,
}

#[derive(Serialize, sqlx::FromRow)]
struct SearchHit {
    id: String,
    kind: String,
    title: String,
    at: DateTime<Utc>,
    #[sqlx(rename = "match_text")]
    #[serde(rename = "match")]
    match_text: Option<String>,
}

/// Command-menu search over your sessions: by title, a take's title, or
/// someone who was in it. An empty query gives the most recent few.
pub async fn search(
    State(st): State<AppState>,
    Auth(user): Auth,
    axum::extract::Query(query): axum::extract::Query<SearchQuery>,
) -> ApiResult<Json<Value>> {
    let q: String = query.q.trim().chars().take(100).collect();
    let pattern = format!(
        "%{}%",
        q.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    );
    let hits = sqlx::query_as::<_, SearchHit>(
        "WITH mine AS (
           SELECT s.* FROM spaces s
           WHERE s.host_id = $1
              OR EXISTS (SELECT 1 FROM space_participants p WHERE p.space_id = s.id AND p.user_id = $1)
         )
         SELECT m.id, 'space' AS kind, m.title, COALESCE(m.start_time, m.scheduled_for, m.created_at) AS at,
                CASE
                  WHEN $2 = '' OR m.title ILIKE $3 THEN NULL
                  ELSE COALESCE(
                    (SELECT r.title FROM recording_sessions r
                      WHERE r.space_id = m.id AND r.title ILIKE $3 LIMIT 1),
                    (SELECT p.display_name FROM space_participants p
                      WHERE p.space_id = m.id AND p.display_name ILIKE $3 LIMIT 1))
                END AS match_text
         FROM mine m
         WHERE $2 = ''
            OR m.title ILIKE $3
            OR EXISTS (SELECT 1 FROM recording_sessions r WHERE r.space_id = m.id AND r.title ILIKE $3)
            OR EXISTS (SELECT 1 FROM space_participants p WHERE p.space_id = m.id AND p.display_name ILIKE $3)
         ORDER BY at DESC
         LIMIT CASE WHEN $2 = '' THEN 8 ELSE 30 END",
    )
    .bind(&user.id)
    .bind(&q)
    .bind(&pattern)
    .fetch_all(&st.db)
    .await?;
    Ok(ok(json!({ "results": hits }), "OK"))
}

async fn list_mine(State(st): State<AppState>, Auth(user): Auth) -> ApiResult<Json<Value>> {
    let spaces = sqlx::query_as::<_, Space>(sqlf!(
        "SELECT {SPACE_COLS} FROM spaces s
         WHERE s.host_id = $1
            OR EXISTS (SELECT 1 FROM space_participants p WHERE p.space_id = s.id AND p.user_id = $1)
         ORDER BY s.created_at DESC
         LIMIT 200"
    ))
    .bind(&user.id)
    .fetch_all(&st.db)
    .await?;
    let count = spaces.len();
    Ok(ok(json!({ "spaces": spaces, "count": count }), "OK"))
}

/// Public: the pre-join screen looks a room up before anyone signs in.
async fn by_code(
    State(st): State<AppState>,
    Path(join_code): Path<String>,
) -> ApiResult<Json<Value>> {
    let space = sqlx::query_as::<_, Space>(sqlf!(
        "SELECT {SPACE_COLS} FROM spaces WHERE join_code = $1"
    ))
    .bind(&join_code)
    .fetch_optional(&st.db)
    .await?
    .ok_or_else(|| ApiError::NotFound("Space not found!".into()))?;
    #[derive(Serialize, sqlx::FromRow)]
    struct Host {
        id: String,
        name: String,
        avatar: Option<String>,
    }
    let mut host = sqlx::query_as::<_, Host>("SELECT id, name, avatar FROM users WHERE id = $1")
        .bind(&space.host_id)
        .fetch_optional(&st.db)
        .await?;
    if let Some(h) = host.as_mut() {
        h.avatar = crate::users::avatar_for(&st, &h.id).await?;
    }
    // Public lookup: the space plus who hosts it (the client compares
    // `host.id` with the signed-in user to know if it's the host).
    let mut v = serde_json::to_value(&space).map_err(anyhow::Error::from)?;
    v["host"] = serde_json::to_value(host).map_err(anyhow::Error::from)?;
    if let Some(obj) = v.as_object_mut() {
        obj.remove("invitees");
    }
    Ok(ok(v, "OK"))
}

async fn by_id(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(space_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let space = load_space(&st, &space_id).await?;
    let participants = sqlx::query_as::<_, Participant>(sqlf!(
        "SELECT {PARTICIPANT_COLS} FROM space_participants WHERE space_id = $1 ORDER BY joined_at"
    ))
    .bind(&space_id)
    .fetch_all(&st.db)
    .await?;
    let member = space.host_id == user.id
        || user.is_admin
        || participants
            .iter()
            .any(|p| p.user_id.as_deref() == Some(&user.id));
    if !member {
        return Err(ApiError::NotFound("Space not found!".into()));
    }
    let mut v = serde_json::to_value(&space).map_err(anyhow::Error::from)?;
    v["participants"] = serde_json::to_value(&participants).map_err(anyhow::Error::from)?;
    Ok(ok(v, "OK"))
}

#[derive(Deserialize)]
struct UpdateBody {
    title: Option<String>,
    description: Option<String>,
}

async fn update(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(space_id): Path<String>,
    Json(body): Json<UpdateBody>,
) -> ApiResult<Json<Value>> {
    let space = load_space(&st, &space_id).await?;
    ensure_can_manage(&st, &space, &user).await?;
    let space = sqlx::query_as::<_, Space>(sqlf!(
        "UPDATE spaces SET title = COALESCE($2, title), description = COALESCE($3, description),
                updated_at = now()
         WHERE id = $1 RETURNING {SPACE_COLS}"
    ))
    .bind(&space_id)
    .bind(
        body.title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty()),
    )
    .bind(body.description.map(|d| d.trim().to_string()))
    .fetch_one(&st.db)
    .await?;
    Ok(ok(space, "Space updated"))
}

async fn delete_space(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(space_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let space = load_space(&st, &space_id).await?;
    if space.host_id != user.id && !user.is_admin {
        return Err(ApiError::Forbidden(
            "Only the host can delete a space.".into(),
        ));
    }
    if crate::webinars::needs_space(&st, &space_id).await? {
        return Err(ApiError::Conflict(
            "This session belongs to a webinar. Delete the webinar instead.".into(),
        ));
    }
    let calendar_event_id: Option<String> =
        sqlx::query_scalar("SELECT calendar_event_id FROM spaces WHERE id = $1")
            .bind(&space_id)
            .fetch_one(&st.db)
            .await?;
    // TODO(recordings): also delete stored media once the storage service lands.
    sqlx::query("DELETE FROM spaces WHERE id = $1")
        .bind(&space_id)
        .execute(&st.db)
        .await?;
    // A session still to come: tell the people invited that it's off.
    if space.status == "SCHEDULED"
        && !space.invitees.is_empty()
        && let (Some(mailer), Some(start)) = (st.mailer.clone(), space.scheduled_for)
    {
        let (host_name, host_email): (String, String) =
            sqlx::query_as("SELECT name, email FROM users WHERE id = $1")
                .bind(&space.host_id)
                .fetch_one(&st.db)
                .await?;
        let invite = crate::mailer::Invite {
            uid: space.id.clone(),
            title: space.title.clone(),
            about: space.description.clone().unwrap_or_default(),
            link: format!("{}/{}", st.cfg.public_url, space.join_code),
            start,
            end: start + chrono::Duration::hours(1),
            host_name,
            host_email,
        };
        tokio::spawn(async move {
            if let Err(e) = mailer
                .cancel(&invite, calendar_event_id.as_deref(), &space.invitees)
                .await
            {
                tracing::warn!(space = %invite.uid, error = %format!("{e:#}"), "cancelling invites failed");
            }
        });
    }
    Ok(ok((), "Space deleted"))
}

async fn end(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(space_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let space = load_space(&st, &space_id).await?;
    ensure_can_manage(&st, &space, &user).await?;
    // Neither a webinar nor a livestream can outlive its room.
    crate::webinars::end_for_space(&st, &space_id).await?;
    crate::streams::stop_active_stream(&st, &space_id).await?;
    // So does a take: everyone's recorder stops and uploads what it has.
    crate::recordings::stop_active_for_space(&st, &space_id).await?;
    let space = sqlx::query_as::<_, Space>(sqlf!(
        "UPDATE spaces SET status = 'ENDED', end_time = now(), ended_reason = 'host_ended',
                duration = (EXTRACT(EPOCH FROM (now() - COALESCE(start_time, created_at))) * 1000)::bigint,
                updated_at = now()
         WHERE id = $1 RETURNING {SPACE_COLS}"
    ))
    .bind(&space_id)
    .fetch_one(&st.db)
    .await?;
    sqlx::query("UPDATE space_participants SET is_active = FALSE, left_at = now() WHERE space_id = $1 AND is_active")
        .bind(&space_id)
        .execute(&st.db)
        .await?;
    crate::webinars::renew_session(&st, &space_id).await?;
    Ok(ok(space, "Space ended"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JoinBody {
    display_name: Option<String>,
    participant_session_id: String,
}

async fn join(
    State(st): State<AppState>,
    MaybeAuth(user): MaybeAuth,
    Path(space_id): Path<String>,
    Json(body): Json<JoinBody>,
) -> ApiResult<Json<Value>> {
    let lk = st.livekit()?;
    let session_id = body.participant_session_id.trim().to_string();
    if session_id.is_empty() {
        return Err(ApiError::BadRequest(
            "Participant session ID is required!".into(),
        ));
    }
    let requested_name = body
        .display_name
        .map(|n| n.trim().chars().take(80).collect::<String>())
        .filter(|n| !n.is_empty());
    let (user_id, display_name, is_guest) = match &user {
        Some(u) => (
            Some(u.id.clone()),
            requested_name.unwrap_or_else(|| u.name.clone()),
            false,
        ),
        None => (
            None,
            requested_name.ok_or_else(|| {
                ApiError::BadRequest("Display name is required for guest users!".into())
            })?,
            true,
        ),
    };

    let mut space = load_space(&st, &space_id).await?;
    // A scheduled session starts when the first person comes in.
    if space.status == "SCHEDULED" {
        if let Some(started) = sqlx::query_as::<_, Space>(sqlf!(
            "UPDATE spaces SET status = 'LIVE', start_time = now(),
                    livekit_room_name = COALESCE(livekit_room_name, $2), updated_at = now()
             WHERE id = $1 AND status = 'SCHEDULED' RETURNING {SPACE_COLS}"
        ))
        .bind(&space.id)
        .bind(LiveKit::room_name(&space.id))
        .fetch_optional(&st.db)
        .await?
        {
            space = started;
        } else {
            space = load_space(&st, &space_id).await?;
        }
    }
    if space.status != "LIVE" {
        return Err(ApiError::BadRequest("Space is not currently live!".into()));
    }
    if space.expires_at.is_some_and(|e| e < Utc::now()) {
        return Err(ApiError::Gone("Space has expired!".into()));
    }

    // Same browser tab (participant session) rejoining = same participant.
    let existing = sqlx::query_as::<_, Participant>(sqlf!(
        "SELECT {PARTICIPANT_COLS} FROM space_participants
         WHERE space_id = $1 AND participant_session_id = $2
         ORDER BY joined_at DESC LIMIT 1"
    ))
    .bind(&space_id)
    .bind(&session_id)
    .fetch_optional(&st.db)
    .await?;

    let is_rejoin = existing.is_some();
    let participant = match existing {
        Some(p) => {
            sqlx::query_as::<_, Participant>(sqlf!(
                "UPDATE space_participants
                 SET is_active = TRUE, left_at = NULL, last_connected_at = now(), display_name = $2
                 WHERE id = $1 RETURNING {PARTICIPANT_COLS}"
            ))
            .bind(&p.id)
            .bind(&display_name)
            .fetch_one(&st.db)
            .await?
        }
        None => {
            let id = new_id();
            let role = if user_id.as_deref() == Some(space.host_id.as_str()) {
                "HOST"
            } else {
                "GUEST"
            };
            sqlx::query_as::<_, Participant>(sqlf!(
                "INSERT INTO space_participants
                   (id, space_id, user_id, participant_session_id, livekit_identity, display_name,
                    is_guest, role, last_connected_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, now())
                 RETURNING {PARTICIPANT_COLS}"
            ))
            .bind(&id)
            .bind(&space_id)
            .bind(&user_id)
            .bind(&session_id)
            .bind(format!("participant:{id}"))
            .bind(&display_name)
            .bind(is_guest)
            .bind(role)
            .fetch_one(&st.db)
            .await?
        }
    };

    let avatar = match &user_id {
        Some(uid) => crate::users::avatar_for(&st, uid).await?,
        None => None,
    };
    let is_admin = participant.role == "HOST" || participant.role == "CO_HOST";
    let room = space
        .livekit_room_name
        .clone()
        .unwrap_or_else(|| LiveKit::room_name(&space.id));
    let identity = participant
        .livekit_identity
        .clone()
        .unwrap_or_else(|| format!("participant:{}", participant.id));
    let attributes = HashMap::from([
        ("spaceId".to_string(), space.id.clone()),
        ("spaceParticipantId".to_string(), participant.id.clone()),
        ("role".to_string(), participant.role.clone()),
        ("isGuest".to_string(), participant.is_guest.to_string()),
        ("room_admin".to_string(), is_admin.to_string()),
        ("avatar".to_string(), avatar.unwrap_or_default()),
        ("deafened".to_string(), "false".to_string()),
        ("backstage".to_string(), participant.backstage.to_string()),
    ]);
    let token = lk.join_token(&room, &identity, &display_name, is_admin, attributes)?;

    Ok(ok(
        json!({
            "participant": participant,
            "space": space,
            "livekit": {
                "url": token.url,
                "room": token.room,
                "token": token.token,
                "expiresAt": token.expires_at,
            },
            "isRejoin": is_rejoin,
        }),
        if is_rejoin {
            "Rejoined space successfully!"
        } else {
            "Joined space successfully!"
        },
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RenameBody {
    display_name: String,
    participant_session_id: String,
}

async fn rename_self(
    State(st): State<AppState>,
    Path(space_id): Path<String>,
    Json(body): Json<RenameBody>,
) -> ApiResult<Json<Value>> {
    let name: String = body.display_name.trim().chars().take(80).collect();
    if name.is_empty() {
        return Err(ApiError::BadRequest("Display name is required!".into()));
    }
    let p = sqlx::query_as::<_, Participant>(sqlf!(
        "UPDATE space_participants SET display_name = $3
         WHERE space_id = $1 AND participant_session_id = $2 RETURNING {PARTICIPANT_COLS}"
    ))
    .bind(&space_id)
    .bind(body.participant_session_id.trim())
    .bind(&name)
    .fetch_optional(&st.db)
    .await?
    .ok_or_else(|| ApiError::NotFound("Participant not found!".into()))?;
    Ok(ok(p, "Name updated"))
}

// ── Moderation (host / co-host) ──────────────────────────────────────────

struct Target {
    participant: Participant,
    room: String,
    identity: String,
}

/// The participant a moderator is acting on, with its LiveKit room/identity.
/// Nobody but the host (or an admin) can act on the host.
async fn moderation_target(
    st: &AppState,
    user: &CurrentUser,
    space_id: &str,
    participant_id: &str,
) -> ApiResult<Target> {
    let space = load_space(st, space_id).await?;
    ensure_can_manage(st, &space, user).await?;
    let participant = sqlx::query_as::<_, Participant>(sqlf!(
        "SELECT {PARTICIPANT_COLS} FROM space_participants WHERE id = $1 AND space_id = $2"
    ))
    .bind(participant_id)
    .bind(space_id)
    .fetch_optional(&st.db)
    .await?
    .ok_or_else(|| ApiError::NotFound("Participant not found!".into()))?;
    if participant.role == "HOST" && space.host_id != user.id && !user.is_admin {
        return Err(ApiError::Forbidden("The host can't be moderated!".into()));
    }
    let room = space
        .livekit_room_name
        .clone()
        .unwrap_or_else(|| LiveKit::room_name(&space.id));
    let identity = participant
        .livekit_identity
        .clone()
        .unwrap_or_else(|| format!("participant:{}", participant.id));
    Ok(Target {
        participant,
        room,
        identity,
    })
}

#[derive(Deserialize)]
struct RoleBody {
    role: String,
}

/// Make someone co-host or back to guest. Only the space's host (or an admin).
async fn set_role(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path((space_id, participant_id)): Path<(String, String)>,
    Json(body): Json<RoleBody>,
) -> ApiResult<Json<Value>> {
    if body.role != "CO_HOST" && body.role != "GUEST" {
        return Err(ApiError::BadRequest(
            "Role must be CO_HOST or GUEST!".into(),
        ));
    }
    let space = load_space(&st, &space_id).await?;
    if space.host_id != user.id && !user.is_admin {
        return Err(ApiError::Forbidden(
            "Only the host can change roles!".into(),
        ));
    }
    let t = moderation_target(&st, &user, &space_id, &participant_id).await?;
    if t.participant.role == "HOST" {
        return Err(ApiError::BadRequest(
            "The host's role can't be changed!".into(),
        ));
    }
    // Host actions (record, go live, moderate) need a signed-in account, so a
    // guest made co-host would see buttons that all fail.
    if body.role == "CO_HOST" && t.participant.user_id.is_none() {
        return Err(ApiError::BadRequest(
            "Only people signed in with a company account can be co-hosts.".into(),
        ));
    }
    let p = sqlx::query_as::<_, Participant>(sqlf!(
        "UPDATE space_participants SET role = $2 WHERE id = $1 RETURNING {PARTICIPANT_COLS}"
    ))
    .bind(&participant_id)
    .bind(&body.role)
    .fetch_one(&st.db)
    .await?;
    let lk = st.livekit()?;
    let is_admin = (body.role == "CO_HOST").to_string();
    lk.set_attributes(
        &t.room,
        &t.identity,
        HashMap::from([
            ("role".into(), body.role.clone()),
            ("room_admin".into(), is_admin),
        ]),
    )
    .await;
    Ok(ok(p, "Role updated"))
}

/// Remove someone from the call. They can come back with the link, like
/// in Meet or Zoom; ending the space is how to close it for good.
async fn kick(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path((space_id, participant_id)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let t = moderation_target(&st, &user, &space_id, &participant_id).await?;
    if t.participant.role == "HOST" {
        return Err(ApiError::BadRequest("The host can't be removed!".into()));
    }
    let p = sqlx::query_as::<_, Participant>(sqlf!(
        "UPDATE space_participants SET is_active = FALSE, left_at = now(), connection_state = 'removed'
          WHERE id = $1 RETURNING {PARTICIPANT_COLS}"
    ))
    .bind(&participant_id)
    .fetch_one(&st.db)
    .await?;
    st.livekit()?.remove(&t.room, &t.identity).await;
    Ok(ok(p, "Participant removed"))
}

#[derive(Deserialize)]
struct StopTrackBody {
    source: String,
    muted: Option<bool>,
}

/// Turn a guest's mic or camera off.
async fn stop_track(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path((space_id, participant_id)): Path<(String, String)>,
    Json(body): Json<StopTrackBody>,
) -> ApiResult<Json<Value>> {
    let source = match body.source.as_str() {
        "camera" => livekit_protocol::TrackSource::Camera,
        "microphone" => livekit_protocol::TrackSource::Microphone,
        _ => {
            return Err(ApiError::BadRequest(
                "Source must be camera or microphone!".into(),
            ));
        }
    };
    let muted = body.muted.unwrap_or(true);
    let t = moderation_target(&st, &user, &space_id, &participant_id).await?;
    if t.participant.role == "HOST" {
        return Err(ApiError::BadRequest("The host can't be moderated!".into()));
    }
    st.livekit()?
        .mute_source(&t.room, &t.identity, source, muted)
        .await
        .map_err(|e| ApiError::BadRequest(format!("{e}")))?;
    Ok(ok(
        json!({ "participantId": participant_id, "source": body.source, "muted": muted }),
        if muted { "Turned off" } else { "Turned on" },
    ))
}

#[derive(Deserialize)]
struct BackstageBody {
    backstage: bool,
}

/// Backstage: keep someone in the call but out of the livestream's picture
/// and sound (the host can put themself backstage too, to produce).
async fn set_backstage(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path((space_id, participant_id)): Path<(String, String)>,
    Json(body): Json<BackstageBody>,
) -> ApiResult<Json<Value>> {
    let t = moderation_target(&st, &user, &space_id, &participant_id).await?;
    let p = sqlx::query_as::<_, Participant>(sqlf!(
        "UPDATE space_participants SET backstage = $2 WHERE id = $1 RETURNING {PARTICIPANT_COLS}"
    ))
    .bind(&participant_id)
    .bind(body.backstage)
    .fetch_one(&st.db)
    .await?;
    st.livekit()?
        .set_attributes(
            &t.room,
            &t.identity,
            HashMap::from([("backstage".into(), body.backstage.to_string())]),
        )
        .await;
    Ok(ok(
        p,
        if body.backstage {
            "Moved backstage"
        } else {
            "Back on stream"
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_codes_look_right() {
        let c = generate_join_code();
        assert_eq!(c.len(), 12);
        assert!(valid_join_code(&c));
        assert!(!valid_join_code("../etc"));
        assert!(!valid_join_code("ab"));
    }
}
