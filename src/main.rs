use clap::Parser;
use lumen_notes_mcp::config::{Cli, TransportMode, VaultConfig};
use lumen_notes_mcp::mcp::http::run_http;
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
    let (config, proxy_warnings) = match VaultConfig::from_cli(&cli) {
        Ok(res) => res,
        Err(e) => {
            eprintln!("Configuration error: {e}");
            std::process::exit(1);
        }
    };

    for warning in proxy_warnings {
        eprintln!("{warning}");
    }

    let vault = match GitHubVaultClient::new(config) {
        Ok(v) => Arc::new(v),
        Err(e) => {
            eprintln!("Failed to initialize GitHub vault client: {e}");
            std::process::exit(1);
        }
    };

    let server = Arc::new(LumenMcpServer::new(vault));

    let run_result = match cli.transport {
        TransportMode::Stdio => server.run_stdio().await,
        TransportMode::Http => run_http(server, &cli.host, cli.port, cli.api_key).await,
    };

    if let Err(e) = run_result {
        eprintln!("MCP server error: {e}");
        std::process::exit(1);
    }
}
