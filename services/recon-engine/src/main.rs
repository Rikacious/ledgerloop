use std::time::Duration;

use anyhow::Context;
use recon_engine::jobs::worker;
use recon_engine::{AppState, app, config::Config};
use sqlx::postgres::PgPoolOptions;
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // A .env file is optional: in Docker the variables come from compose.
    dotenvy::dotenv().ok();

    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let config = Config::from_env()?;

    // A short acquire_timeout keeps /health fast (it returns 503 within ~3 s)
    // when the database goes away.
    let pool = PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(3))
        .connect(&config.database_url)
        .await
        .context("connecting to Postgres")?;

    // Migrations are embedded at compile time and applied on every start.
    // sqlx takes a Postgres advisory lock, so concurrent starts are safe.
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .context("running database migrations")?;
    tracing::info!(role = ?config.role, "database migrations applied");

    // One signal, two listeners: the HTTP server and the worker loop both stop on it.
    let (stop_tx, stop_rx) = watch::channel(false);
    tokio::spawn(async move {
        shutdown_signal().await;
        let _ = stop_tx.send(true);
    });

    let worker = config.role.runs_jobs().then(|| {
        tokio::spawn(worker::run(
            pool.clone(),
            config.worker.clone(),
            stop_rx.clone(),
        ))
    });

    if config.role.serves_http() {
        let listener = tokio::net::TcpListener::bind(config.bind_addr)
            .await
            .with_context(|| format!("binding {}", config.bind_addr))?;
        tracing::info!(addr = %config.bind_addr, "recon-engine listening");

        let state = AppState {
            pool,
            max_upload_bytes: config.max_upload_bytes,
            job_max_attempts: config.job_max_attempts,
        };
        let mut stop = stop_rx.clone();
        axum::serve(listener, app(state))
            .with_graceful_shutdown(async move {
                let _ = stop.wait_for(|&s| s).await;
            })
            .await
            .context("HTTP server error")?;
    }
    // The worker finishes the job it is running before it returns.
    if let Some(worker) = worker {
        worker.await.context("worker task panicked")?;
    }

    tracing::info!("recon-engine stopped");
    Ok(())
}

/// Resolves on Ctrl-C, or on SIGTERM on Unix (what `docker compose stop` sends).
/// In-flight requests are allowed to finish before the server exits.
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl-C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutdown signal received");
}
