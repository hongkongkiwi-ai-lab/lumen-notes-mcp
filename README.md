# lumen-notes-mcp

Cloudflare Workers-native remote **Model Context Protocol (MCP)** server for managing [Lumen Notes](https://uselumen.com) vaults stored in GitHub.

Uses the official MCP TypeScript SDK (`WebStandardStreamableHTTPServerTransport`) over stateless Streamable HTTP (`/mcp`), with a hardcoded `LUMEN_URL` deployment variable used to generate deep links (`/notes/<id>`) back to your Lumen server.

## Features

- **Full Note CRUD & Atomic Refactoring**: `get_note`, `create_note`, `update_note` (`replace`/`append`/`prepend`/`patch`), `delete_note`, `rename_note` (rewrites `[[links]]` and `![[embeds]]` across the vault in one commit).
- **Lumen Search & Query Engine**: `search_notes` and `search_tasks` support Lumen's query language (`tag:`, `date:`, `type:`, `has:`, `no:`, `pinned:`, `links:`, `backlinks:`, `tasks:`, frontmatter keys, ranges, and `sort:`).
- **Frontmatter Management**: `update_frontmatter` sets, removes (`null`), or renames YAML keys while preserving formatting.
- **Tasks**: `search_tasks` and `manage_task` (`add`, `toggle`, `complete`, `reopen`, `schedule`, `prioritize`, `edit`, `delete`).
- **Daily & Weekly Notes**: `get_or_create_daily_note` and `get_or_create_weekly_note` with natural-language dates (`today`, `tomorrow`, `next monday`, `this week`).
- **Tags & Graph**: `list_tags`, `rename_or_delete_tag` (atomic across frontmatter + inline `#tags`), `get_note_graph` (links, backlinks, broken links, orphans).
- **Templates, Embeds & Footnotes**: `list_templates`, `create_note_from_template` (Workers-safe EJS-compatible renderer, no `eval`), `resolve_note_embeds`, `get_footnotes`.
- **Attachments**: `list_attachments`, `upload_attachment`.
- **MCP Resources**: `lumen://syntax-guide`, `lumen://stats`, `lumen://tags`, `lumen://notes/{+id}`.

## Configuration

Set your hardcoded Lumen server URL in `wrangler.jsonc`:

```jsonc
"vars": {
  "LUMEN_URL": "https://notes.example.com",
  "GITHUB_BRANCH": "main",
  "GITHUB_PATH_PREFIX": "",
  "CACHE_TTL_SECONDS": "30"
}
```

Set secrets via Wrangler:

```bash
wrangler secret put GITHUB_TOKEN
wrangler secret put GITHUB_REPO      # owner/repo
wrangler secret put MCP_API_KEY      # optional Bearer token for /mcp
```

`LUMEN_URL` is strictly read from the Worker deployment config (not overridable via request headers). GitHub vault settings (`x-github-token`, `x-github-repo`, `x-github-branch`, `x-github-path-prefix`) can still be overridden per request if needed.

## Development

```bash
npm install
npm run typecheck
npm test
npm run build
npm run dev
```

## Deploy

```bash
npm run deploy
```

Connect any MCP client (Streamable HTTP) to `https://<your-worker>.workers.dev/mcp` (with `Authorization: Bearer <MCP_API_KEY>` if configured).
