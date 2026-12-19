pub mod attest;
pub mod auth;
pub mod error;
pub mod events;
pub mod garage;
pub mod groups;
pub mod hof;
pub mod hub;
pub mod maps;
pub mod meetups;
pub mod people;
pub mod rides;
pub mod speed;
pub mod titles;
pub mod ws;

use axum::{
    Router,
    http::{HeaderName, HeaderValue},
    routing::get,
};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{
    collections::HashSet,
    path::Path,
    str::FromStr,
    sync::{Arc, RwLock},
    time::Duration,
};
use tower_http::{
    compression::CompressionLayer,
    services::{ServeDir, ServeFile},
    set_header::SetResponseHeaderLayer,
};

pub struct AppState {
    pub db: PgPool,
    pub hub: hub::Hub,
    pub limiter: auth::Limiter,
    pub maps: maps::Maps,
    pub meetups: meetups::Meetups,
    pub policy: attest::Policy,
    /// Serials of attestation certificates revoked by Google.
    pub revoked: RwLock<HashSet<String>>,
    pub titles: titles::Titles,
}
pub type App = Arc<AppState>;

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Opens the database and migrates it. Everything lives in its own Postgres
/// schema, next to whatever v1 left behind.
pub async fn open_db(url: &str, schema: &str) -> anyhow::Result<PgPool> {
    anyhow::ensure!(
        schema
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    );
    let opts = PgConnectOptions::from_str(url)?.options([("search_path", schema)]);
    let db = PgPoolOptions::new()
        .max_connections(16)
        .connect_with(opts)
        .await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "create schema if not exists {schema}"
    )))
    .execute(&db)
    .await?;
    sqlx::migrate!().run(&db).await?;
    Ok(db)
}

pub async fn state(db: PgPool, policy: attest::Policy) -> anyhow::Result<App> {
    let app = Arc::new(AppState {
        db,
        hub: Default::default(),
        limiter: Default::default(),
        maps: Default::default(),
        meetups: Default::default(),
        policy,
        revoked: Default::default(),
        titles: Default::default(),
    });
    groups::load_all(&app).await?;
    meetups::load_all(&app).await?;
    Ok(app)
}

fn header(name: &'static str, value: &'static str) -> SetResponseHeaderLayer<HeaderValue> {
    SetResponseHeaderLayer::overriding(
        HeaderName::from_static(name),
        HeaderValue::from_static(value),
    )
}

pub fn router(app: App, web: &Path) -> Router {
    let api = Router::new()
        .merge(auth::router())
        .merge(groups::router())
        .merge(garage::router())
        .merge(maps::router())
        .merge(rides::router())
        .merge(hof::router())
        .merge(people::router())
        .merge(speed::router())
        .merge(events::router())
        .merge(meetups::router())
        .route("/health", get(|| async { "ok" }))
        .fallback(|| async { error::not_found() });
    let files = tower::ServiceBuilder::new()
        // Hashed bundles still revalidate with a cheap 304.
        .layer(header("cache-control", "no-cache"))
        .service(ServeDir::new(web).fallback(ServeFile::new(web.join("index.html"))));
    Router::new()
        .nest("/api", api)
        .fallback_service(files)
        .layer(CompressionLayer::new())
        .layer(header("x-content-type-options", "nosniff"))
        .layer(header("x-frame-options", "DENY"))
        .layer(header("referrer-policy", "strict-origin-when-cross-origin"))
        // Added after the compression layer: upgrades must pass untouched.
        .route("/ws", get(ws::upgrade))
        .with_state(app)
}

/// Keeps Google's revocation list fresh.
pub async fn watch_revocations(app: App) {
    loop {
        let r = tokio::task::spawn_blocking(|| -> anyhow::Result<HashSet<String>> {
            let v: serde_json::Value =
                ureq::get("https://android.googleapis.com/attestation/status")
                    .config()
                    .timeout_global(Some(Duration::from_secs(60)))
                    .build()
                    .call()?
                    .body_mut()
                    .read_json()?;
            let e = v["entries"]
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("unexpected format"))?;
            Ok(e.keys()
                .map(|k| k.trim_start_matches('0').to_lowercase())
                .collect())
        })
        .await;
        let wait = match r {
            Ok(Ok(list)) => {
                tracing::info!("revocation list: {} entries", list.len());
                *app.revoked.write().unwrap() = list;
                12 * 3600
            }
            other => {
                tracing::warn!("revocation list unavailable: {other:?}");
                300
            }
        };
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
}
