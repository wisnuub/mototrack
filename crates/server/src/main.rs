use anyhow::Context;
use moto_server::{attest::Policy, open_db, router, state, watch_revocations};
use std::{env, path::PathBuf};

fn var(name: &str, default: &str) -> String {
    env::var(name).unwrap_or_else(|_| default.into())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .with_ansi(false)
        .init();

    let url = env::var("DATABASE_URL").context("DATABASE_URL is not set")?;
    let db = open_db(&url, &var("DB_SCHEMA", "moto")).await?;
    let certs = var("APP_CERT_SHA256", "")
        .split(',')
        .map(|s| s.trim().replace(':', ""))
        .filter(|s| !s.is_empty())
        .map(hex::decode)
        .collect::<Result<Vec<_>, _>>()
        .context("APP_CERT_SHA256 must be hex")?;
    if certs.is_empty() {
        tracing::warn!("APP_CERT_SHA256 is empty: no phone can be verified");
    }
    let app = state(db, Policy::google(certs)).await?;
    tokio::spawn(watch_revocations(app.clone()));

    let addr = var("LISTEN", "127.0.0.1:4000");
    let web = PathBuf::from(var("WEB_DIR", "dist"));
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .with_context(|| format!("bind {addr}"))?;
    tracing::info!("MotoTrack on http://{addr}");
    axum::serve(listener, router(app, &web))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
