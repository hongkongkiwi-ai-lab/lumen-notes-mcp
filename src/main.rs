use clap::Parser;
use lumen_notes_mcp::config::{Cli, VaultConfig};
use lumen_notes_mcp::mcp::server::LumenMcpServer;
use lumen_notes_mcp::storage::github::GitHubVaultClient;
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();

    let cli = Cli::parse();
    let config = match VaultConfig::from_cli(&cli) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Configuration error: {e}");
            std::process::exit(1);
        }
    };

    let vault = match GitHubVaultClient::new(config) {
        Ok(v) => Arc::new(v),
        Err(e) => {
            eprintln!("Failed to initialize GitHub vault client: {e}");
            std::process::exit(1);
        }
    };

    let server = LumenMcpServer::new(vault);
    if let Err(e) = server.run_stdio().await {
        eprintln!("MCP server error: {e}");
        std::process::exit(1);
    }
}
