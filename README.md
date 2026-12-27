# lumen-notes-mcp

Pure Rust **Model Context Protocol (MCP)** server for [Lumen](https://uselumen.com) notes vaults stored in GitHub.

Supports both **stdio** (newline-delimited JSON-RPC 2.0 over `stdin`/`stdout`, with diagnostics written to `stderr`) and **Streamable HTTP** (`POST /mcp`, `GET /health`). Supports MCP protocol versions `2025-06-18`, `2025-03-26`, and `2024-11-05`.

## Features

- **Full Note CRUD & Atomic Refactoring**: `get_note`, `create_note`, `update_note` (`replace` / `append` / `prepend` / `patch`), `delete_note`, `rename_note` (rewrites `[[links]]` and `![[embeds]]` across the vault in one atomic Git commit).
- **Lumen Search & Query Engine**: `search_notes` and `search_tasks` support Lumen's query language (`tag:`, `date:`, `type:`, `has:`, `no:`, `pinned:`, `links:`, `backlinks:`, `tasks:`, frontmatter keys, ranges, and `sort:`).
- **Frontmatter Management**: `update_frontmatter` sets, removes (`null`), or renames YAML keys while preserving formatting.
- **Tasks & Daily/Weekly Notes**: `list_tasks`, `add_task`, `toggle_task`, `update_task`, `get_daily_note`, `get_weekly_note`, `get_vault_stats`.
- **Tags & Graph**: `list_tags`, `rename_or_delete_tag` (atomic vault-wide commit), `get_note_graph` (backlinks, outbound links, broken links, orphan notes).
- **Templates, Embeds & Footnotes**: `list_templates`, `create_note_from_template` (EJS-compatible renderer), `resolve_note_embeds`, `get_footnotes`.
- **Attachments**: `list_attachments`, `upload_attachment`.
- **MCP Resources**: `lumen://syntax-guide`, `lumen://stats`, `lumen://tags`, `lumen://notes/{+id}`.
- **Outbound Proxy Support**: HTTP, HTTPS, and SOCKS5 proxies with CLI override flags, `NO_PROXY` bypass, and credential-redacted warnings on `stderr`.
- **Multiple Hosting Modes**: Local `stdio`, Streamable HTTP (`--transport http`), Docker, and Apple Container.

## Build

```bash
cargo build --release
```

The binary will be at `target/release/lumen-notes-mcp`.

## Configuration (CLI Flags & Environment Variables)

| CLI Flag | Environment Variable | Required | Default | Description |
|---|---|---|---|---|
| `--github-token` | `GITHUB_TOKEN` | Yes | — | GitHub PAT / installation token with repo contents read/write |
| `--github-repo` | `GITHUB_REPO` | Yes | — | Repository in `owner/repo` format |
| `--github-branch` | `GITHUB_BRANCH` | No | `main` | Git branch containing the Lumen vault |
| `--github-path-prefix` | `GITHUB_PATH_PREFIX` | No | `""` | Subdirectory inside repo containing notes |
| `--lumen-url` | `LUMEN_URL` | No | — | Optional Lumen web app URL (e.g. `https://notes.example.com`) |
| `--cache-ttl-seconds` | `CACHE_TTL_SECONDS` | No | `30` | In-memory vault cache TTL in seconds |
| `--transport` | `MCP_TRANSPORT` | No | `stdio` | Transport mode: `stdio` or `http` |
| `--host` | `MCP_HOST` | No | `127.0.0.1` | Bind host for Streamable HTTP mode |
| `--port` | `MCP_PORT` | No | `3000` | Bind port for Streamable HTTP mode |
| `--api-key` | `MCP_API_KEY` | No | — | Optional API key protecting `POST /mcp` (`Authorization: Bearer <key>` or `X-API-Key: <key>`) |
| `--proxy` (alias `--upstream-proxy-url`) | `MCP_PROXY`, `UPSTREAM_PROXY_URL`, `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `SOCKS_PROXY` | No | — | Outbound HTTP/HTTPS/SOCKS5 proxy URL for GitHub API requests |
| `--no-proxy` | `NO_PROXY` | No | — | Comma-separated list of hosts/CIDRs bypassing the outbound proxy |

### Outbound Proxy Precedence & Override Warnings

- Environment variables are matched **case-insensitively** (`http_proxy`, `HTTP_PROXY`, `socks_proxy`, `SOCKS_PROXY`, `no_proxy`, `NO_PROXY`, etc.) in precedence order: `MCP_PROXY` > `UPSTREAM_PROXY_URL` > `HTTPS_PROXY` > `HTTP_PROXY` > `ALL_PROXY` > `SOCKS_PROXY`.
- Global CLI flags `--proxy <URL>` and `--no-proxy <LIST>` override proxy environment variables.
- When **both** `--proxy` and one or more proxy environment variables are set (or both `--no-proxy` and `NO_PROXY`/`no_proxy`), a **credential-redacted warning** is printed to `stderr` (never `stdout`) so stdio JSON-RPC streams remain uncorrupted and proxy passwords are never logged.

```bash
# Example: route outbound GitHub API calls through a SOCKS5 proxy
lumen-notes-mcp \
  --github-repo owner/lumen-vault \
  --proxy socks5://127.0.0.1:1080 \
  --no-proxy localhost,127.0.0.1
```

## Hosting Modes

### 1. Local `stdio` MCP (Default)

```json
{
  "mcpServers": {
    "lumen-notes": {
      "command": "/path/to/lumen-notes-mcp",
      "args": [
        "--github-repo", "owner/lumen-vault",
        "--github-branch", "main",
        "--lumen-url", "https://notes.example.com"
      ],
      "env": {
        "GITHUB_TOKEN": "ghp_..."
      }
    }
  }
}
```

### 2. Streamable HTTP MCP (`/mcp` + `/health`)

```bash
GITHUB_TOKEN="ghp_..." \
GITHUB_REPO="owner/lumen-vault" \
MCP_API_KEY="change-me" \
lumen-notes-mcp --transport http --host 0.0.0.0 --port 3000
```

- `GET /health` — unauthenticated health check (`{"status":"ok","name":"lumen-notes-mcp",...}`)
- `POST /mcp` — JSON-RPC 2.0 MCP endpoint (requires `Authorization: Bearer <key>` or `X-API-Key: <key>` when `--api-key` / `MCP_API_KEY` is configured)

### 3. Docker (Multi-Arch OCI)

```bash
docker build -t lumen-notes-mcp:latest .

# Streamable HTTP (default container mode)
docker run --rm -p 3000:3000 \
  -e GITHUB_TOKEN="ghp_..." \
  -e GITHUB_REPO="owner/lumen-vault" \
  -e MCP_API_KEY="change-me" \
  lumen-notes-mcp:latest

# Stdio mode in container
docker run --rm -i \
  -e GITHUB_TOKEN="ghp_..." \
  -e GITHUB_REPO="owner/lumen-vault" \
  lumen-notes-mcp:latest --transport stdio
```

### 4. Apple Container

```bash
container build -t lumen-notes-mcp:latest .

container run --rm -p 3000:3000 \
  -e GITHUB_TOKEN="ghp_..." \
  -e GITHUB_REPO="owner/lumen-vault" \
  -e MCP_API_KEY="change-me" \
  lumen-notes-mcp:latest
```

## Development & Testing

```bash
cargo test
cargo clippy --all-targets
cargo build --release
```
