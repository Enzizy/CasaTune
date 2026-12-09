//! Company SSO (OpenID Connect): Google Workspace and Microsoft Entra ID.
//!
//! Web:     /api/auth/login → provider → /api/auth/callback/{provider}
//!          → session cookie → redirect into the app.
//! Desktop: same browser leg, but the callback redirects to
//!          casatune://auth/callback?code=… and the app swaps that one-time
//!          code for a bearer token at /api/auth/desktop/exchange.

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_extra::extract::CookieJar;
use chrono::{Duration, Utc};
use openidconnect::{
    AuthenticationFlow, AuthorizationCode, ClientId, ClientSecret, CsrfToken, IssuerUrl, Nonce,
    PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, Scope,
    core::{CoreClient, CoreProviderMetadata, CoreResponseType},
};
use serde::Deserialize;
use serde_json::json;

use crate::{
    auth::{self, Auth},
    config::OidcProviderConfig,
    crypto,
    error::{ApiError, ApiResult, ok},
    state::AppState,
    users,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/session", get(session))
        .route("/login", get(login))
        .route("/callback/{provider}", get(callback))
        .route("/desktop/exchange", post(desktop_exchange))
        .route("/logout", post(logout))
        .route("/me", get(me))
}

/// Unwrapped (no envelope): `{ signedIn, providers }`. Never 401s, so the
/// sign-in page can render before anyone is signed in.
async fn session(
    State(st): State<AppState>,
    auth::MaybeAuth(user): auth::MaybeAuth,
) -> Json<serde_json::Value> {
    let providers: Vec<&str> = st.cfg.oidc.iter().map(|p| p.id).collect();
    // emailInvites: whether the app should offer "invite by email".
    Json(json!({
        "signedIn": user.is_some(),
        "providers": providers,
        "emailInvites": st.mailer.is_some(),
    }))
}

fn provider<'a>(st: &'a AppState, id: &str) -> ApiResult<&'a OidcProviderConfig> {
    st.cfg
        .oidc
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| ApiError::BadRequest(format!("Sign-in provider '{id}' is not enabled.")))
}

fn redirect_uri(st: &AppState, provider: &str) -> String {
    format!("{}/api/auth/callback/{provider}", st.cfg.public_url)
}

async fn metadata(st: &AppState, p: &OidcProviderConfig) -> ApiResult<CoreProviderMetadata> {
    let issuer = IssuerUrl::new(p.issuer.clone()).map_err(|e| anyhow::anyhow!(e))?;
    CoreProviderMetadata::discover_async(issuer, &st.oidc_http)
        .await
        .map_err(|e| ApiError::Internal(anyhow::anyhow!("OIDC discovery failed: {e}")))
}

/// Only same-site paths, so the login can't be turned into an open redirect.
fn safe_return_to(v: Option<String>) -> String {
    match v {
        Some(p) if p.starts_with('/') && !p.starts_with("//") && !p.contains('\\') => p,
        _ => "/dashboard/home".into(),
    }
}

#[derive(Deserialize)]
struct LoginQuery {
    provider: String,
    client: Option<String>,
    return_to: Option<String>,
}

async fn login(State(st): State<AppState>, Query(q): Query<LoginQuery>) -> ApiResult<Redirect> {
    let p = provider(&st, &q.provider)?;
    let client_kind = match q.client.as_deref() {
        Some("desktop") => "desktop",
        _ => "web",
    };

    let meta = metadata(&st, p).await?;
    let client = CoreClient::from_provider_metadata(
        meta,
        ClientId::new(p.client_id.clone()),
        Some(ClientSecret::new(p.client_secret.clone())),
    )
    .set_redirect_uri(RedirectUrl::new(redirect_uri(&st, p.id)).map_err(|e| anyhow::anyhow!(e))?);

    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let mut req = client
        .authorize_url(
            AuthenticationFlow::<CoreResponseType>::AuthorizationCode,
            CsrfToken::new_random,
            Nonce::new_random,
        )
        .add_scope(Scope::new("email".into()))
        .add_scope(Scope::new("profile".into()))
        .set_pkce_challenge(challenge);
    // Always show the account picker: people often have personal + work accounts.
    req = req.add_extra_param("prompt", "select_account");
    let (url, csrf, nonce) = req.url();

    // Housekeeping: drop abandoned logins.
    sqlx::query("DELETE FROM sso_login_states WHERE created_at < now() - interval '15 minutes'")
        .execute(&st.db)
        .await?;
    sqlx::query(
        "INSERT INTO sso_login_states (state, provider, nonce, pkce_verifier, client, return_to)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(csrf.secret())
    .bind(p.id)
    .bind(nonce.secret())
    .bind(verifier.secret())
    .bind(client_kind)
    .bind(safe_return_to(q.return_to))
    .execute(&st.db)
    .await?;

    Ok(Redirect::to(url.as_str()))
}

#[derive(Deserialize)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

#[derive(sqlx::FromRow)]
struct LoginState {
    provider: String,
    nonce: String,
    pkce_verifier: String,
    client: String,
    return_to: Option<String>,
}

fn fail(st: &AppState, code: &str) -> Response {
    Redirect::to(&format!("{}/?error={code}", st.cfg.public_url)).into_response()
}

async fn callback(
    State(st): State<AppState>,
    Path(provider_id): Path<String>,
    Query(q): Query<CallbackQuery>,
    headers: HeaderMap,
    jar: CookieJar,
) -> Response {
    match finish_login(&st, &provider_id, q, &headers).await {
        Ok(Finished::Web { token, return_to }) => {
            let cookie =
                auth::session_cookie(token, st.cfg.secure_cookies(), st.cfg.session_ttl_days);
            (jar.add(cookie), Redirect::to(&return_to)).into_response()
        }
        Ok(Finished::Desktop { code }) => {
            let url = format!("{}?code={}", st.cfg.desktop_redirect, code);
            Redirect::to(&url).into_response()
        }
        Err(LoginError::DomainNotAllowed) => fail(&st, "domain_not_allowed"),
        Err(LoginError::Other(e)) => {
            tracing::warn!(error = %e, provider = %provider_id, "SSO login failed");
            fail(&st, "sso_failed")
        }
    }
}

enum Finished {
    Web { token: String, return_to: String },
    Desktop { code: String },
}

enum LoginError {
    DomainNotAllowed,
    Other(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for LoginError {
    fn from(e: E) -> Self {
        LoginError::Other(e.into())
    }
}

async fn finish_login(
    st: &AppState,
    provider_id: &str,
    q: CallbackQuery,
    headers: &HeaderMap,
) -> Result<Finished, LoginError> {
    if let Some(err) = q.error {
        return Err(anyhow::anyhow!("provider returned error: {err}").into());
    }
    let (code, state) = q
        .code
        .zip(q.state)
        .ok_or_else(|| anyhow::anyhow!("missing code/state"))?;

    let saved = sqlx::query_as::<_, LoginState>(
        "DELETE FROM sso_login_states
         WHERE state = $1 AND created_at > now() - interval '15 minutes'
         RETURNING provider, nonce, pkce_verifier, client, return_to",
    )
    .bind(&state)
    .fetch_optional(&st.db)
    .await?
    .ok_or_else(|| anyhow::anyhow!("unknown or expired login state"))?;
    if saved.provider != provider_id {
        return Err(anyhow::anyhow!("provider mismatch").into());
    }

    let p = provider(st, provider_id).map_err(|e| anyhow::anyhow!(e.to_string()))?;
    let meta = metadata(st, p)
        .await
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    let client = CoreClient::from_provider_metadata(
        meta,
        ClientId::new(p.client_id.clone()),
        Some(ClientSecret::new(p.client_secret.clone())),
    )
    .set_redirect_uri(RedirectUrl::new(redirect_uri(st, p.id))?);

    let tokens = client
        .exchange_code(AuthorizationCode::new(code))?
        .set_pkce_verifier(PkceCodeVerifier::new(saved.pkce_verifier))
        .request_async(&st.oidc_http)
        .await
        .map_err(|e| anyhow::anyhow!("token exchange failed: {e}"))?;

    use openidconnect::TokenResponse;
    let id_token = tokens
        .id_token()
        .ok_or_else(|| anyhow::anyhow!("no id_token in response"))?;
    let claims = id_token.claims(&client.id_token_verifier(), &Nonce::new(saved.nonce))?;

    let subject = claims.subject().as_str().to_string();
    // Microsoft work accounts often omit `email`; their UPN is the address.
    let email = claims
        .email()
        .map(|e| e.as_str().to_string())
        .or_else(|| claims.preferred_username().map(|u| u.as_str().to_string()))
        .ok_or_else(|| anyhow::anyhow!("no email claim"))?
        .to_lowercase();
    // Google says whether the address is verified. Microsoft doesn't, but the
    // token comes from our single tenant, which owns its addresses.
    if p.id == "google" && claims.email_verified() != Some(true) {
        return Err(anyhow::anyhow!("email not verified").into());
    }
    let domain = email.rsplit('@').next().unwrap_or_default();
    if !st.cfg.allowed_email_domains.is_empty()
        && !st.cfg.allowed_email_domains.iter().any(|d| d == domain)
    {
        return Err(LoginError::DomainNotAllowed);
    }
    let name = claims
        .name()
        .and_then(|n| n.get(None))
        .map(|n| n.as_str().to_string())
        .unwrap_or_else(|| email.split('@').next().unwrap_or("User").to_string());
    let avatar = claims
        .picture()
        .and_then(|p| p.get(None))
        .map(|p| p.as_str().to_string());

    let user_id = users::upsert_from_sso(st, p.id, &subject, &email, &name, avatar.as_deref())
        .await
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;

    if saved.client == "desktop" {
        let code = crypto::random_token();
        sqlx::query(
            "INSERT INTO desktop_login_codes (code_hash, user_id, expires_at) VALUES ($1, $2, $3)",
        )
        .bind(crypto::hash_token(&code))
        .bind(&user_id)
        .bind(Utc::now() + Duration::minutes(2))
        .execute(&st.db)
        .await?;
        return Ok(Finished::Desktop { code });
    }

    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok());
    let token = auth::create_session(&st.db, &user_id, "web", ua, st.cfg.session_ttl_days)
        .await
        .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    Ok(Finished::Web {
        token,
        return_to: saved.return_to.unwrap_or_else(|| "/dashboard/home".into()),
    })
}

#[derive(Deserialize)]
struct ExchangeBody {
    code: String,
}

async fn desktop_exchange(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ExchangeBody>,
) -> ApiResult<Json<serde_json::Value>> {
    let user_id: Option<String> = sqlx::query_scalar(
        "DELETE FROM desktop_login_codes WHERE code_hash = $1 AND expires_at > now() RETURNING user_id",
    )
    .bind(crypto::hash_token(&body.code))
    .fetch_optional(&st.db)
    .await?;
    let user_id = user_id.ok_or(ApiError::Unauthorized)?;
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok());
    let token =
        auth::create_session(&st.db, &user_id, "desktop", ua, st.cfg.session_ttl_days).await?;
    Ok(Json(json!({ "token": token })))
}

async fn logout(
    State(st): State<AppState>,
    headers: HeaderMap,
    jar: CookieJar,
) -> ApiResult<impl IntoResponse> {
    auth::delete_session_for(&st.db, auth::request_token(&headers)).await?;
    Ok((
        jar.add(auth::clear_cookie(st.cfg.secure_cookies())),
        ok((), "Signed out"),
    ))
}

async fn me(State(st): State<AppState>, Auth(user): Auth) -> ApiResult<Json<serde_json::Value>> {
    let me = users::me(&st, &user.id).await?;
    Ok(ok(me, "OK"))
}
