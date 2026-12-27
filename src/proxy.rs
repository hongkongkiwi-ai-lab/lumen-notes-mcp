use reqwest::{ClientBuilder, NoProxy, Proxy};
use url::Url;

/// Proxy environment variable names in precedence order (matched case-insensitively).
pub const PROXY_ENV_KEYS: &[&str] = &[
    "MCP_PROXY",
    "UPSTREAM_PROXY_URL",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "ALL_PROXY",
    "SOCKS_PROXY",
];

/// NO_PROXY environment variable name (matched case-insensitively).
pub const NO_PROXY_ENV_KEY: &str = "NO_PROXY";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyResolution {
    pub proxy_url: Option<String>,
    pub no_proxy: Option<String>,
    pub warnings: Vec<String>,
}

/// Redact username/password credentials from a proxy URL so secrets are never logged.
pub fn redact_proxy_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    if trimmed.contains("://") {
        if let Ok(mut parsed) = Url::parse(trimmed) {
            let has_user = !parsed.username().is_empty();
            let has_pass = parsed.password().is_some();
            if has_user || has_pass {
                let _ = parsed.set_username("***");
                if has_pass {
                    let _ = parsed.set_password(Some("***"));
                }
                return parsed.to_string();
            }
            return trimmed.to_string();
        }
    }

    // Fallback for schemeless or non-standard proxy strings containing userinfo@host
    if let Some((before_at, after_at)) = trimmed.rsplit_once('@') {
        if let Some((scheme, creds)) = before_at.split_once("://") {
            let redacted_creds = if creds.contains(':') { "***:***" } else { "***" };
            return format!("{scheme}://{redacted_creds}@{after_at}");
        }
        let redacted_creds = if before_at.contains(':') { "***:***" } else { "***" };
        return format!("{redacted_creds}@{after_at}");
    }

    trimmed.to_string()
}

fn find_env_matches(env_vars: &[(String, String)], canonical_key: &str) -> Vec<(String, String)> {
    let mut matches = Vec::new();
    // Prefer exact uppercase match before other casings for determinism
    for (k, v) in env_vars {
        if k == canonical_key && !v.trim().is_empty() {
            matches.push((k.clone(), v.trim().to_string()));
        }
    }
    for (k, v) in env_vars {
        if k != canonical_key && k.eq_ignore_ascii_case(canonical_key) && !v.trim().is_empty() {
            matches.push((k.clone(), v.trim().to_string()));
        }
    }
    matches
}

/// Resolve effective outbound proxy and no-proxy settings from CLI flags and an explicit env list.
/// Emits credential-redacted warnings whenever a CLI flag overrides one or more env vars.
pub fn resolve_proxy_config(
    cli_proxy: Option<&str>,
    cli_no_proxy: Option<&str>,
    env_vars: &[(String, String)],
) -> ProxyResolution {
    let cli_proxy = cli_proxy.map(str::trim).filter(|s| !s.is_empty());
    let cli_no_proxy = cli_no_proxy.map(str::trim).filter(|s| !s.is_empty());

    let mut proxy_env_matches: Vec<(String, String)> = Vec::new();
    for key in PROXY_ENV_KEYS {
        proxy_env_matches.extend(find_env_matches(env_vars, key));
    }

    let no_proxy_env_matches = find_env_matches(env_vars, NO_PROXY_ENV_KEY);
    let mut warnings = Vec::new();

    let proxy_url = match cli_proxy {
        Some(cli_val) => {
            if !proxy_env_matches.is_empty() {
                let env_summary = proxy_env_matches
                    .iter()
                    .map(|(k, v)| format!("{k}={}", redact_proxy_url(v)))
                    .collect::<Vec<_>>()
                    .join(", ");
                warnings.push(format!(
                    "Warning: --proxy ({}) overrides proxy environment variable(s): {env_summary}",
                    redact_proxy_url(cli_val)
                ));
            }
            Some(cli_val.to_string())
        }
        None => proxy_env_matches.first().map(|(_, v)| v.clone()),
    };

    let no_proxy = match cli_no_proxy {
        Some(cli_np) => {
            if !no_proxy_env_matches.is_empty() {
                let env_summary = no_proxy_env_matches
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                warnings.push(format!(
                    "Warning: --no-proxy ({cli_np}) overrides environment variable(s): {env_summary}"
                ));
            }
            Some(cli_np.to_string())
        }
        None => no_proxy_env_matches.first().map(|(_, v)| v.clone()),
    };

    ProxyResolution {
        proxy_url,
        no_proxy,
        warnings,
    }
}

/// Resolve outbound proxy configuration using the current process environment.
pub fn resolve_proxy_config_from_env(
    cli_proxy: Option<&str>,
    cli_no_proxy: Option<&str>,
) -> ProxyResolution {
    let env_vars: Vec<(String, String)> = std::env::vars().collect();
    resolve_proxy_config(cli_proxy, cli_no_proxy, &env_vars)
}

/// Configure a `reqwest::ClientBuilder` with explicit proxy + no-proxy settings.
/// Disables reqwest's implicit env proxy lookup so CLI overrides and SOCKS_PROXY/MCP_PROXY work deterministically.
pub fn apply_proxy_to_client_builder(
    builder: ClientBuilder,
    proxy_url: Option<&str>,
    no_proxy: Option<&str>,
) -> Result<ClientBuilder, String> {
    let mut builder = builder.no_proxy();
    if let Some(raw_url) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        let mut proxy = Proxy::all(raw_url).map_err(|e| {
            format!(
                "Invalid proxy URL '{}': {e}",
                redact_proxy_url(raw_url)
            )
        })?;
        if let Some(np) = no_proxy.map(str::trim).filter(|s| !s.is_empty()) {
            proxy = proxy.no_proxy(NoProxy::from_string(np));
        }
        builder = builder.proxy(proxy);
    }
    Ok(builder)
}
