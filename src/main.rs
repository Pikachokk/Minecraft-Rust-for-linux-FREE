mod app;
mod auth;
mod horizon;
mod installer;
mod minecraft;
mod settings;
mod system;
mod ui;

use anyhow::Result;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    tracing::info!("Starting Horizon Launcher for Linux x86_64");
    app::run().await
}
