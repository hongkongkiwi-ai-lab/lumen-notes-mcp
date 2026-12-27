# lumen-notes-mcp

Pure Rust stdio **Model Context Protocol (MCP)** server for [Lumen](https://uselumen.com) notes vaults stored in GitHub.

Communicates exclusively via newline-delimited JSON-RPC 2.0 over `stdin`/`stdout` (with diagnostics written to `stderr`). Supports MCP protocol versions `2025-06-18`, `2025-03-26`, and `2024-11-05`.

## Features

- **Full Note CRUD & Atomic Refactoring**: `get_note`, `create_note`, `update_note` (`replace` / `append` / `prepend` / `patch`), `delete_note`, `rename_note` (rewrites `[[links]]` and `![[embeds]]` across the vault in one atomic Git commit).
- **Lumen Search & Query Engine**: `search_notes` and `search_tasks` support Lumen's query language (`tag:`, `date:`, `type:`, `has:`, `no:`, `pinned:`, `links:`, `backlinks:`, `tasks:`, frontmatter keys, ranges, and `sort:`).
- **Frontmatter Management**: `update_frontmatter` sets, removes (`null`), or renames YAML keys while preserving formatting.
- **Tasks**: `search_tasks` and `manage_task` (`add`, `toggle`, `complete`, `reopen`, `schedule`, `prioritize`, `edit`, `delete`).
- **Daily & Weekly Notes**: `get_or_create_daily_note` and `get_or_create_weekly_note` with natural-language dates (`today`, `tomorrow`, `next monday`, `this week`).
- **Tags & Graph**: `list_tags`, `rename_or_delete_tag` (atomic vault-wide commit), `get_note_graph` (backlinks, outbound links, broken links, orphan notes).
- **Templates, Embeds & Footnotes**: `list_templates`, `create_note_from_template` (EJS-compatible renderer), `resolve_note_embeds`, `get_footnotes`.
- **Attachments**: `list_attachments`, `upload_attachment`.
- **MCP Resources**: `lumen://syntax-guide`, `lumen://stats`, `lumen://tags`, `lumen://notes/{+id}`.

## Build

```bash
cargo build --release
```

The binary will be at `target/release/lumen-notes-mcp`.

## Configuration (CLI flags & Environment Variables)

| CLI Flag | Environment Variable | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `--github-token` | `GITHUB_TOKEN` | Yes | — | GitHub PAT / installation token with repo contents read/write |
| `--github-repo` | `GITHUB_REPO` | Yes | — | Repository in `owner/repo` format |
| `--github-branch` | `GITHUB_BRANCH` | No | `main` | Branch containing the Lumen vault |
| `--github-path-prefix` | `GITHUB_PATH_PREFIX` | No | `""` | Optional subdirectory inside the repo |
| `--lumen-url` | `LUMEN_URL` | No | — | Optional Lumen web app base URL (e.g. `https://notes.example.com`) |
| `--cache-ttl-seconds` | `CACHE_TTL_SECONDS` | No | `30` | In-memory vault cache TTL in seconds |
| `--upstream-proxy-url` | `UPSTREAM_PROXY_URL` | No | — | Explicit proxy URL for outbound GitHub API requests (standard `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`/`NO_PROXY` env vars are also respected) |

## Example MCP Client Config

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

## Development & Testing

```bash
cargo test
cargo build --release
```
