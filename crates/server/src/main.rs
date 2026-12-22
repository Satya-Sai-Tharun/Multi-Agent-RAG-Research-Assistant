mod api;
mod config;
mod db;
mod error;
mod eval;
mod services;

use anyhow::{Context, Result, bail};
use tracing_subscriber::EnvFilter;

use config::{MigrateConfig, ServeConfig};

const USAGE: &str =
    "usage: rag serve | rag migrate | rag eval --label <name> [--api <url>] [--evals <dir>]";

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["serve"] => serve(ServeConfig::from_env()?).await,
        ["migrate"] => db::migrate(MigrateConfig::from_env()?).await,
        ["eval", rest @ ..] => {
            let rest: Vec<String> = rest.iter().map(|arg| (*arg).to_owned()).collect();
            eval::run(eval::Options::parse(&rest)?).await
        }
        _ => bail!(USAGE),
    }
}

async fn serve(config: ServeConfig) -> Result<()> {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let state = api::AppState {
        db: db::Db::connect(config.app_db).await?,
        system: db::SystemDb::connect(config.system_db).await?,
        origin: config.origin.into(),
    };
    let listener = tokio::net::TcpListener::bind(config.listen)
        .await
        .with_context(|| format!("cannot listen on {}", config.listen))?;
    tracing::info!(address = %config.listen, "listening");
    axum::serve(listener, api::router(state))
        .with_graceful_shutdown(async {
            // If the handler cannot be installed, keep serving instead of stopping at once.
            if tokio::signal::ctrl_c().await.is_err() {
                std::future::pending::<()>().await;
            }
        })
        .await?;
    Ok(())
}
