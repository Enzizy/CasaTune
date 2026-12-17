//! Planned social posts: they sit on the calendar with their platforms and
//! caption. CasaTune doesn't publish them. When it's time it emails the person
//! who planned the post, who posts it and marks it as posted.

use std::time::Duration;

use anyhow::Result;
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, patch},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::MissedTickBehavior;

use crate::{
    auth::Auth,
    error::{ApiError, ApiResult, ok},
    mailer::Mailer,
    state::{AppState, new_id},
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(list).post(create))
        .route("/{id}", patch(update).delete(delete))
}

/// Id, name, and where you post on it (linked in the reminder email).
const PLATFORMS: &[(&str, &str, &str)] = &[
    ("YOUTUBE", "YouTube", "https://studio.youtube.com"),
    ("FACEBOOK", "Facebook", "https://www.facebook.com"),
    ("INSTAGRAM", "Instagram", "https://www.instagram.com"),
    ("TIKTOK", "TikTok", "https://www.tiktok.com/upload"),
    ("X", "X", "https://x.com/compose/post"),
    ("LINKEDIN", "LinkedIn", "https://www.linkedin.com/feed"),
];

const MAX_TITLE: usize = 200;
const MAX_CAPTION: usize = 5000;

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct Post {
    id: String,
    title: String,
    caption: String,
    platforms: Vec<String>,
    post_at: DateTime<Utc>,
    posted_at: Option<DateTime<Utc>>,
    reminded_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

const POST_COLS: &str =
    "id, title, caption, platforms, post_at, posted_at, reminded_at, created_at";

async fn list(State(st): State<AppState>, Auth(user): Auth) -> ApiResult<Json<Value>> {
    let posts = sqlx::query_as::<_, Post>(sqlf!(
        "SELECT {POST_COLS} FROM planned_posts WHERE user_id = $1 ORDER BY post_at"
    ))
    .bind(&user.id)
    .fetch_all(&st.db)
    .await?;
    Ok(ok(posts, "Planned posts"))
}

/// Every field is optional when updating; a missing one stays as it is.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PostBody {
    title: Option<String>,
    caption: Option<String>,
    platforms: Option<Vec<String>>,
    post_at: Option<DateTime<Utc>>,
    posted: Option<bool>,
}

impl PostBody {
    fn clean(mut self) -> ApiResult<Self> {
        if let Some(title) = &mut self.title {
            *title = title.trim().to_string();
            if title.is_empty() || title.chars().count() > MAX_TITLE {
                return Err(ApiError::BadRequest(format!(
                    "The title must be 1-{MAX_TITLE} characters."
                )));
            }
        }
        if let Some(caption) = &mut self.caption {
            *caption = caption.trim().to_string();
            // Refused, not cut: a silently shortened caption would get posted.
            if caption.chars().count() > MAX_CAPTION {
                return Err(ApiError::BadRequest(format!(
                    "The caption can be up to {MAX_CAPTION} characters."
                )));
            }
        }
        if let Some(platforms) = &mut self.platforms {
            if let Some(bad) = platforms
                .iter()
                .find(|p| !PLATFORMS.iter().any(|(id, ..)| id == p))
            {
                return Err(ApiError::BadRequest(format!("Unknown platform \"{bad}\".")));
            }
            platforms.sort();
            platforms.dedup();
            if platforms.is_empty() {
                return Err(ApiError::BadRequest("Pick at least one platform.".into()));
            }
        }
        if self
            .post_at
            .is_some_and(|at| at < Utc::now() - chrono::Duration::minutes(5))
        {
            return Err(ApiError::BadRequest("Pick a time in the future.".into()));
        }
        Ok(self)
    }
}

async fn create(
    State(st): State<AppState>,
    Auth(user): Auth,
    Json(body): Json<PostBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let body = body.clean()?;
    let (Some(title), Some(platforms), Some(post_at)) = (body.title, body.platforms, body.post_at)
    else {
        return Err(ApiError::BadRequest(
            "A post needs a title, a platform and a time.".into(),
        ));
    };
    let post = sqlx::query_as::<_, Post>(sqlf!(
        "INSERT INTO planned_posts (id, user_id, title, caption, platforms, post_at)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING {POST_COLS}"
    ))
    .bind(new_id())
    .bind(&user.id)
    .bind(title)
    .bind(body.caption.unwrap_or_default())
    .bind(platforms)
    .bind(post_at)
    .fetch_one(&st.db)
    .await?;
    Ok((StatusCode::CREATED, ok(post, "Post planned")))
}

async fn update(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(id): Path<String>,
    Json(body): Json<PostBody>,
) -> ApiResult<Json<Value>> {
    let body = body.clean()?;
    // Moving a post to another time earns it a new reminder.
    let post = sqlx::query_as::<_, Post>(sqlf!(
        "UPDATE planned_posts SET
            title = COALESCE($3, title),
            caption = COALESCE($4, caption),
            platforms = COALESCE($5, platforms),
            post_at = COALESCE($6, post_at),
            reminded_at = CASE WHEN $6 <> post_at THEN NULL ELSE reminded_at END,
            reminder_tries = CASE WHEN $6 <> post_at THEN 0 ELSE reminder_tries END,
            posted_at = CASE WHEN $7 THEN COALESCE(posted_at, now())
                             WHEN NOT $7 THEN NULL
                             ELSE posted_at END,
            updated_at = now()
          WHERE id = $1 AND user_id = $2 RETURNING {POST_COLS}"
    ))
    .bind(&id)
    .bind(&user.id)
    .bind(body.title)
    .bind(body.caption)
    .bind(body.platforms)
    .bind(body.post_at)
    .bind(body.posted)
    .fetch_optional(&st.db)
    .await?
    .ok_or_else(not_found)?;
    Ok(ok(post, "Post updated"))
}

async fn delete(
    State(st): State<AppState>,
    Auth(user): Auth,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let deleted = sqlx::query("DELETE FROM planned_posts WHERE id = $1 AND user_id = $2")
        .bind(&id)
        .bind(&user.id)
        .execute(&st.db)
        .await?
        .rows_affected();
    if deleted == 0 {
        return Err(not_found());
    }
    Ok(ok(json!({ "id": id }), "Post deleted"))
}

fn not_found() -> ApiError {
    ApiError::NotFound("This post doesn't exist anymore.".into())
}

// ── Reminders ────────────────────────────────────────────────────────────

/// Email reminders for due posts, checked every minute. Does nothing without
/// email set up; the posts still show on the calendar.
pub fn spawn_reminders(st: AppState) {
    let Some(mailer) = st.mailer.clone() else {
        return;
    };
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            if let Err(e) = send_due(&st, &mailer).await {
                tracing::error!(error = ?e, "post reminders failed");
            }
        }
    });
}

#[derive(sqlx::FromRow)]
struct Due {
    id: String,
    email: String,
    title: String,
    caption: String,
    platforms: Vec<String>,
    post_at: DateTime<Utc>,
}

async fn send_due(st: &AppState, mailer: &Mailer) -> Result<()> {
    // A failed reminder waits 10 more minutes after each try. After a day it's
    // too late to be useful (and switching email on later mustn't send a pile).
    let due: Vec<Due> = sqlx::query_as(
        "SELECT p.id, u.email, p.title, p.caption, p.platforms, p.post_at
           FROM planned_posts p JOIN users u ON u.id = p.user_id
          WHERE p.posted_at IS NULL AND p.reminded_at IS NULL
            AND p.post_at > now() - interval '1 day'
            AND p.post_at + make_interval(mins => p.reminder_tries * 10) <= now()
          ORDER BY p.reminder_tries, p.post_at LIMIT 20",
    )
    .fetch_all(&st.db)
    .await?;
    for post in due {
        let (subject, text) = reminder(&post, &st.cfg.public_url);
        let sent = mailer.send(&post.email, &subject, &text, None).await;
        if let Err(e) = &sent {
            tracing::warn!(post = %post.id, error = %format!("{e:#}"), "post reminder failed");
        }
        // Marked after sending, so a restart in between repeats a reminder
        // rather than losing it. The time check keeps a post that was moved
        // meanwhile due for its new reminder.
        sqlx::query(
            "UPDATE planned_posts SET
                reminded_at = CASE WHEN $3 THEN now() END,
                reminder_tries = reminder_tries + 1
              WHERE id = $1 AND post_at = $2",
        )
        .bind(&post.id)
        .bind(post.post_at)
        .bind(sent.is_ok())
        .execute(&st.db)
        .await?;
    }
    Ok(())
}

fn reminder(post: &Due, public_url: &str) -> (String, String) {
    let links: Vec<String> = PLATFORMS
        .iter()
        .filter(|(id, ..)| post.platforms.iter().any(|p| p == id))
        .map(|(_, name, url)| format!("{name}: {url}"))
        .collect();
    let caption = if post.caption.is_empty() {
        String::new()
    } else {
        format!("Caption:\n\n{}\n\n", post.caption)
    };
    (
        format!("Time to post: \u{201c}{}\u{201d}", post.title),
        format!(
            "It's time to post \u{201c}{}\u{201d}.\n\n{}\n\n{caption}\
             Done? Mark it as posted on the calendar: {public_url}/dashboard/calendar\n",
            post.title,
            links.join("\n"),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body() -> PostBody {
        PostBody {
            title: Some("  Ep 1  ".into()),
            caption: Some("New episode!\n".into()),
            platforms: Some(vec!["YOUTUBE".into(), "FACEBOOK".into(), "YOUTUBE".into()]),
            post_at: Some(Utc::now() + chrono::Duration::hours(1)),
            posted: None,
        }
    }

    #[test]
    fn input_is_tidied_and_checked() {
        let Ok(b) = body().clean() else { panic!("a good post was refused") };
        assert_eq!(b.title.as_deref(), Some("Ep 1"));
        assert_eq!(b.platforms.unwrap(), ["FACEBOOK", "YOUTUBE"]);

        let refused = |change: fn(&mut PostBody)| {
            let mut b = body();
            change(&mut b);
            b.clean().is_err()
        };
        assert!(refused(|b| b.title = Some("   ".into())));
        assert!(refused(|b| b.caption = Some("x".repeat(MAX_CAPTION + 1))));
        assert!(refused(|b| b.platforms = Some(vec![])));
        assert!(refused(|b| b.platforms = Some(vec!["MYSPACE".into()])));
        assert!(refused(|b| b.post_at = Some(Utc::now() - chrono::Duration::hours(1))));
    }

    #[test]
    fn reminder_has_what_you_need_to_post() {
        let post = Due {
            id: "p1".into(),
            email: "me@example.com".into(),
            title: "Ep 1".into(),
            caption: "New episode!".into(),
            platforms: vec!["FACEBOOK".into(), "YOUTUBE".into()],
            post_at: Utc::now(),
        };
        let (subject, text) = reminder(&post, "https://studio.example.com");
        assert_eq!(subject, "Time to post: \u{201c}Ep 1\u{201d}");
        assert!(text.contains("YouTube: https://studio.youtube.com\nFacebook: "));
        assert!(text.contains("Caption:\n\nNew episode!\n\n"));
        assert!(text.contains("https://studio.example.com/dashboard/calendar"));
        assert!(!text.contains("TikTok"));
    }
}
