use crate::proxy::resolve_proxy_config;
use clap::{Parser, ValueEnum};
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};

/// Matches JavaScript `encodeURIComponent` unescaped characters: A-Z a-z 0-9 - _ . ! ~ * ' ( )
const JS_ENCODE_URI_COMPONENT_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

pub fn encode_uri_component(input: &str) -> String {
    utf8_percent_encode(input, JS_ENCODE_URI_COMPONENT_SET).to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TransportMode {
    /// Newline-delimited JSON-RPC over stdin/stdout
    Stdio,
    /// Streamable HTTP server (/mcp + /health)
    Http,
}

#[derive(Debug, Clone, Parser)]
#[command(
    name = "lumen-notes-mcp",
    version,
    about = "Pure Rust MCP server (stdio + Streamable HTTP) for Lumen notes vaults backed by GitHub"
)]
pub struct Cli {
    /// Transport mode: stdio (default) or http (Streamable HTTP)
    #[arg(long, env = "MCP_TRANSPORT", value_enum, default_value_t = TransportMode::Stdio)]
    pub transport: TransportMode,

    /// Bind host for Streamable HTTP mode
    #[arg(long, env = "MCP_HOST", default_value = "127.0.0.1")]
    pub host: String,

    /// Bind port for Streamable HTTP mode
    #[arg(long, env = "MCP_PORT", default_value_t = 3000)]
    pub port: u16,

    /// Optional API key protecting POST /mcp in HTTP mode (Bearer token or X-API-Key)
    #[arg(long, env = "MCP_API_KEY")]
    pub api_key: Option<String>,

    /// GitHub Personal Access Token or installation token with repo contents read/write
    #[arg(long, env = "GITHUB_TOKEN")]
    pub github_token: String,

    /// GitHub repository in "owner/repo" format
    #[arg(long, env = "GITHUB_REPO")]
    pub github_repo: String,

    /// Git branch containing the Lumen vault
    #[arg(long, env = "GITHUB_BRANCH", default_value = "main")]
    pub github_branch: String,

    /// Optional subdirectory inside the repo containing notes
    #[arg(long, env = "GITHUB_PATH_PREFIX", default_value = "")]
    pub github_path_prefix: String,

    /// Optional Lumen web app base URL (e.g. https://notes.example.com)
    #[arg(long, env = "LUMEN_URL")]
    pub lumen_url: Option<String>,

    /// In-memory vault cache TTL in seconds
    #[arg(long, env = "CACHE_TTL_SECONDS", default_value_t = 30)]
    pub cache_ttl_seconds: u64,

    /// Optional explicit outbound proxy URL (HTTP/HTTPS/SOCKS5). Overrides MCP_PROXY, UPSTREAM_PROXY_URL, HTTPS_PROXY, HTTP_PROXY, ALL_PROXY, SOCKS_PROXY
    #[arg(long, alias = "upstream-proxy-url")]
    pub proxy: Option<String>,

    /// Optional comma-separated list of hosts/CIDRs bypassing proxy. Overrides NO_PROXY / no_proxy
    #[arg(long)]
    pub no_proxy: Option<String>,
}

#[derive(Debug, Clone)]
pub struct VaultConfig {
    pub github_token: String,
    pub owner: String,
    pub repo: String,
    pub branch: String,
    pub path_prefix: String,
    pub lumen_url: Option<String>,
    pub cache_ttl_ms: u64,
    pub upstream_proxy_url: Option<String>,
    pub no_proxy: Option<String>,
}

impl VaultConfig {
    pub fn from_cli(cli: &Cli) -> Result<(Self, Vec<String>), String> {
        let env_vars: Vec<(String, String)> = std::env::vars().collect();
        Self::from_cli_with_env(cli, &env_vars)
    }

    pub fn from_cli_with_env(
        cli: &Cli,
        env_vars: &[(String, String)],
    ) -> Result<(Self, Vec<String>), String> {
        let token = cli.github_token.trim().to_string();
        if token.is_empty() {
            return Err("Missing GitHub token. Provide --github-token or GITHUB_TOKEN.".to_string());
        }

        let (owner, repo) = parse_repo_slug(&cli.github_repo)?;
        let branch = {
            let b = cli.github_branch.trim();
            if b.is_empty() {
                "main".to_string()
            } else {
                b.to_string()
            }
        };
        let path_prefix = cli
            .github_path_prefix
            .trim()
            .trim_matches('/')
            .to_string();
        let lumen_url = normalize_lumen_url(cli.lumen_url.as_deref());
        let cache_ttl_ms = cli.cache_ttl_seconds.saturating_mul(1000);
        let proxy_res = resolve_proxy_config(
            cli.proxy.as_deref(),
            cli.no_proxy.as_deref(),
            env_vars,
        );

        Ok((
            Self {
                github_token: token,
                owner,
                repo,
                branch,
                path_prefix,
                lumen_url,
                cache_ttl_ms,
                upstream_proxy_url: proxy_res.proxy_url,
                no_proxy: proxy_res.no_proxy,
            },
            proxy_res.warnings,
        ))
    }
}

pub fn parse_repo_slug(slug: &str) -> Result<(String, String), String> {
    let mut cleaned = slug.trim().to_string();
    if let Some(rest) = cleaned
        .strip_prefix("https://github.com/")
        .or_else(|| cleaned.strip_prefix("http://github.com/"))
        .or_else(|| cleaned.strip_prefix("HTTPS://GITHUB.COM/"))
        .or_else(|| cleaned.strip_prefix("HTTP://GITHUB.COM/"))
    {
        cleaned = rest.to_string();
    } else if cleaned.to_ascii_lowercase().starts_with("https://github.com/") {
        cleaned = cleaned["https://github.com/".len()..].to_string();
    } else if cleaned.to_ascii_lowercase().starts_with("http://github.com/") {
        cleaned = cleaned["http://github.com/".len()..].to_string();
    }

    cleaned = cleaned.trim_matches('/').to_string();
    if cleaned.to_ascii_lowercase().ends_with(".git") {
        cleaned.truncate(cleaned.len() - 4);
    }
    let cleaned = cleaned.trim_matches('/');
    let parts: Vec<&str> = cleaned.split('/').collect();
    if parts.len() != 2 || parts[0].is_empty() || parts[1].is_empty() {
        return Err(format!(
            "Invalid GitHub repo format \"{slug}\". Expected \"owner/repo\"."
        ));
    }
    Ok((parts[0].to_string(), parts[1].to_string()))
}

pub fn normalize_lumen_url(url: Option<&str>) -> Option<String> {
    let raw = url?;
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn build_note_url(lumen_url: Option<&str>, note_id: &str) -> Option<String> {
    let base = lumen_url?;
    if base.is_empty() {
        return None;
    }
    let encoded_id = note_id
        .split('/')
        .map(encode_uri_component)
        .collect::<Vec<_>>()
        .join("/");
    Some(format!("{base}/notes/{encoded_id}"))
}
