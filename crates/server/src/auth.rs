//! Who is calling: session cookie (web) or bearer token (desktop).

use axum::{
    extract::{FromRef, FromRequestParts},
    http::{header, request::Parts},
};
use axum_extra::extract::cookie::{Cookie, SameSite};
use chrono::{Duration, Utc};
use sqlx::PgPool;

use crate::{crypto, error::ApiError, state::AppState};

pub const SESSION_COOKIE: &str = "casatune_session";

#[derive(Clone, Debug, sqlx::FromRow)]
pub struct CurrentUser {
    pub id: String,
    pub name: String,
    #[allow(dead_code)] // used by upcoming invite/notification code
    pub email: String,
    pub is_admin: bool,
}

/// Required sign-in. Rejects with 401.
pub struct Auth(pub CurrentUser);

/// Optional sign-in (guests may call these routes).
pub struct MaybeAuth(pub Option<CurrentUser>);

fn token_from_parts(parts: &Parts) -> Option<String> {
    if let Some(value) = parts.headers.get(header::AUTHORIZATION)
        && let Ok(s) = value.to_str()
        && let Some(token) = s.strip_prefix("Bearer ")
    {
        return Some(token.trim().to_string());
    }
    parts
        .headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(';'))
        .filter_map(|c| Cookie::parse(c.trim().to_string()).ok())
        .find(|c| c.name() == SESSION_COOKIE)
        .map(|c| c.value().to_string())
}

pub async fn lookup_session(db: &PgPool, token: &str) -> Result<Option<CurrentUser>, ApiError> {
    let hash = crypto::hash_token(token);
    let user = sqlx::query_as::<_, CurrentUser>(
        r#"
        WITH touched AS (
            UPDATE auth_sessions SET last_seen_at = now()
            WHERE token_hash = $1 AND expires_at > now()
              AND last_seen_at < now() - interval '5 minutes'
        )
        SELECT u.id, u.name, u.email, u.is_admin
        FROM auth_sessions s JOIN users u ON u.id = s.user_id
        WHERE s.token_hash = $1 AND s.expires_at > now()
        "#,
    )
    .bind(&hash)
    .fetch_optional(db)
    .await?;
    Ok(user)
}

impl<S> FromRequestParts<S> for MaybeAuth
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let state = AppState::from_ref(state);
        match token_from_parts(parts) {
            Some(token) => Ok(MaybeAuth(lookup_session(&state.db, &token).await?)),
            None => Ok(MaybeAuth(None)),
        }
    }
}

impl<S> FromRequestParts<S> for Auth
where
    S: Send + Sync,
    AppState: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let MaybeAuth(user) = MaybeAuth::from_request_parts(parts, state).await?;
        user.map(Auth).ok_or(ApiError::Unauthorized)
    }
}

/// Creates a session and returns its raw token (only ever seen by the client).
pub async fn create_session(
    db: &PgPool,
    user_id: &str,
    client: &str,
    user_agent: Option<&str>,
    ttl_days: i64,
) -> Result<String, ApiError> {
    let token = crypto::random_token();
    sqlx::query(
        "INSERT INTO auth_sessions (token_hash, user_id, client, user_agent, expires_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(crypto::hash_token(&token))
    .bind(user_id)
    .bind(client)
    .bind(user_agent)
    .bind(Utc::now() + Duration::days(ttl_days))
    .execute(db)
    .await?;
    Ok(token)
}

pub async fn delete_session_for(db: &PgPool, parts_token: Option<String>) -> Result<(), ApiError> {
    if let Some(token) = parts_token {
        sqlx::query("DELETE FROM auth_sessions WHERE token_hash = $1")
            .bind(crypto::hash_token(&token))
            .execute(db)
            .await?;
    }
    Ok(())
}

pub fn request_token(headers: &axum::http::HeaderMap) -> Option<String> {
    let (mut parts, _) = axum::http::Request::new(()).into_parts();
    parts.headers = headers.clone();
    token_from_parts(&parts)
}

pub fn session_cookie(token: String, secure: bool, ttl_days: i64) -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, token))
        .path("/")
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Lax)
        .max_age(time_days(ttl_days))
        .build()
}

pub fn clear_cookie(secure: bool) -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, ""))
        .path("/")
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Lax)
        .max_age(time_days(0))
        .build()
}

fn time_days(days: i64) -> time::Duration {
    time::Duration::days(days)
}
