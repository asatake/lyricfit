//! lyricfit の MCP サーバー（stdio）。

mod ops;
mod params;
mod server;

use rmcp::ServiceExt;
use rmcp::transport::stdio;
use tracing_subscriber::EnvFilter;

use crate::server::LyricfitServer;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // stdout は JSON-RPC 専用なので、ログは stderr に出す
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();

    let server = LyricfitServer::new()?;
    tracing::info!("lyricfit-mcp を起動しました");
    let service = server.serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
