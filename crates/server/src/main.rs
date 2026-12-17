//! CasaTune server: one binary serving the API and (in production) the web app.

/// `format!` for SQL whose only interpolations are our own constant column
/// lists (never user input). Values always go through `.bind()`.
macro_rules! sqlf {
    ($($arg:tt)*) => { sqlx::AssertSqlSafe(format!($($arg)*)) };
}

mod auth;
mod composite;
mod config;
mod crypto;
mod error;
mod livekit;
mod mailer;
mod misc;
mod outputs;
mod posts;
mod realtime;
mod recordings;
mod spaces;
mod settings;
mod sso;
mod state;
mod storage;
mod streams;
mod users;
mod webinars;
mod worker;

use std::sync::Arc;

use anyhow::Context;
use axum::{
    Router,
    http::{HeaderValue, Method, header},
    routing::{get, post},
};
use sqlx::postgres::PgPoolOptions;
use tower_http::{
    cors::CorsLayer,
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
use tracing_subscriber::EnvFilter;

use crate::{config::Config, state::AppState};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "casatune_server=info,tower_http=info".into()),
        )
        .init();

    let cfg = Config::from_env()?;
    let db = PgPoolOptions::new()
        .max_connections(20)
        .connect(&cfg.database_url)
        .await
        .context("connecting to Postgres")?;
    sqlx::migrate!("./migrations")
        .run(&db)
        .await
        .context("running database migrations")?;

    if cfg.oidc.is_empty() {
        tracing::warn!("No SSO provider configured: nobody will be able to sign in");
    }
    if cfg.livekit.is_none() {
        tracing::warn!("LiveKit not configured: calls and livestreams are disabled");
    }

    let oidc_http = openidconnect::reqwest::ClientBuilder::new()
        .redirect(openidconnect::reqwest::redirect::Policy::none())
        .build()?;

    let storage = storage::Storage::from_env()?.map(Arc::new);
    if storage.is_none() {
        tracing::warn!("File storage not configured (S3_*): recordings can't be uploaded");
    }
    let (socket_layer, realtime) = realtime::Realtime::new();

    let bind = cfg.bind;
    let mailer = mailer::Mailer::from_env()?.map(Arc::new);
    if let Some(m) = mailer.clone() {
        tokio::spawn(async move { m.check().await });
    }
    let state = AppState {
        db,
        livekit: cfg.livekit.clone().map(|c| Arc::new(livekit::LiveKit::new(c))),
        cfg: Arc::new(cfg),
        oidc_http,
        storage,
        mailer: mailer.clone(),
        realtime: realtime.clone(),
        worker_wake: Arc::default(),
    };
    realtime.attach(state.clone());
    worker::spawn(state.clone());
    posts::spawn_reminders(state.clone());
    webinars::spawn(state.clone());

    let app = router(state).layer(socket_layer);
    let listener = tokio::net::TcpListener::bind(bind).await?;
    tracing::info!("CasaTune server listening on http://{bind}");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

fn router(state: AppState) -> Router {
    let api = Router::new()
        .nest("/auth", sso::routes())
        .nest(
            "/space",
            spaces::space_routes().merge(streams::space_stream_routes()),
        )
        .nest("/participant", spaces::participant_routes())
        .nest("/stream", streams::destination_routes())
        .nest("/recording", recordings::routes())
        .nest("/output", outputs::routes())
        .nest("/post", posts::routes())
        .nest("/webinar", webinars::routes())
        .nest("/usage", misc::usage_routes())
        .nest("/settings", settings::routes())
        .route("/search", get(spaces::search))
        .route("/livekit/webhook", post(misc::livekit_webhook))
        .route("/health", get(misc::health));

    let mut app = Router::new().nest("/api", api);

    // Production: serve the built web app, falling back to index.html so
    // client-side routes (/dashboard/home, /abc-defg-hij) load.
    if let Some(dist) = &state.cfg.web_dist {
        let index = dist.join("index.html");
        app = app.fallback_service(ServeDir::new(dist).fallback(ServeFile::new(index)));
    }

    let origins: Vec<HeaderValue> = state
        .cfg
        .cors_origins
        .iter()
        .filter_map(|o| o.parse().ok())
        .collect();
    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_credentials(true)
        .allow_methods([Method::GET, Method::POST, Method::PATCH, Method::PUT, Method::DELETE])
        .allow_headers([header::CONTENT_TYPE, header::AUTHORIZATION]);

    app.layer(cors).layer(TraceLayer::new_for_http()).with_state(state)
}
