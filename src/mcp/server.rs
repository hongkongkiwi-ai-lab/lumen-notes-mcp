use crate::config::build_note_url;
use crate::lumen::dates::{
    format_date, format_date_distance, format_week, format_week_distance, is_valid_date_string,
    is_valid_week_string, resolve_natural_date, resolve_natural_week,
};
use crate::lumen::frontmatter::{
    get_visible_frontmatter, update_frontmatter_key, update_frontmatter_value,
};
use crate::lumen::markdown::{
    extract_footnotes, get_footnote_content, inline_note_embeds, update_tag, update_wikilinks,
};
use crate::lumen::note_id::{generate_note_id, normalize_note_id, validate_attachment_path};
use crate::lumen::schema::{
    Note, NoteSummary, NoteType, NotesByType, Task, TaskWithNote, VaultStats,
};
use crate::lumen::search::{search_notes, search_tasks};
use crate::lumen::tasks::{
    append_task_to_content, delete_task, format_task_line, prioritize_task, schedule_task,
    update_task_completion, update_task_text,
};
use crate::lumen::templates::{extract_template, render_template};
use crate::mcp::docs::LUMEN_SYNTAX_GUIDE;
use crate::storage::{
    CommitChangesOptions, DeleteNoteOptions, FileChange, UploadAttachmentOptions, VaultBackend,
    WriteNoteOptions,
};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
pub const SERVER_NAME: &str = "lumen-notes-mcp";
pub const SERVER_VERSION: &str = "0.1.0";

#[derive(Debug, Deserialize)]
pub struct JsonRpcRequest {
    #[allow(dead_code)]
    pub jsonrpc: Option<String>,
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Option<Value>,
}

#[derive(Debug, Serialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: &'static str,
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize)]
pub struct JsonRpcError {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

fn ok_response(id: Value, result: Value) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0",
        id,
        result: Some(result),
        error: None,
    }
}

fn err_response(id: Value, code: i32, message: impl Into<String>) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0",
        id,
        result: None,
        error: Some(JsonRpcError {
            code,
            message: message.into(),
            data: None,
        }),
    }
}

fn tool_json_result(data: Value) -> Value {
    let text = serde_json::to_string_pretty(&data).unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [{ "type": "text", "text": text }]
    })
}

fn tool_error_result(msg: impl Into<String>) -> Value {
    let message = msg.into();
    json!({
        "isError": true,
        "content": [{ "type": "text", "text": format!("Error: {message}") }]
    })
}

fn to_note_summary(note: &Note, lumen_url: Option<&str>) -> NoteSummary {
    NoteSummary {
        id: note.id.clone(),
        display_name: note.display_name.clone(),
        title: note.title.clone(),
        note_type: note.note_type,
        alias: note.alias.clone(),
        pinned: note.pinned,
        updated_at: note.updated_at,
        tags: note.tags.clone(),
        dates: note.dates.clone(),
        links_count: note.links.len(),
        backlinks_count: note.backlinks.len(),
        tasks_count: note.tasks.len(),
        open_tasks_count: note.tasks.iter().filter(|t| !t.completed).count(),
        frontmatter: get_visible_frontmatter(&note.frontmatter),
        url: build_note_url(lumen_url, &note.id),
    }
}

fn to_task_summary(item: &TaskWithNote, lumen_url: Option<&str>) -> Value {
    json!({
        "noteId": item.note_id,
        "noteTitle": item.note_display_name,
        "noteUrl": build_note_url(lumen_url, &item.note_id),
        "taskIndex": item.task_index,
        "completed": item.task.completed,
        "text": item.task.text,
        "priority": item.task.priority,
        "date": item.task.date,
        "tags": item.task.tags,
        "links": item.task.links,
        "startOffset": item.task.start_offset,
    })
}

pub fn compute_vault_stats(
    notes: &[Note],
    notes_by_id: &HashMap<String, Note>,
    attachment_count: usize,
) -> VaultStats {
    let mut notes_by_type = NotesByType {
        note: 0,
        daily: 0,
        weekly: 0,
        template: 0,
    };
    let mut pinned_notes = 0usize;
    let mut total_tasks = 0usize;
    let mut open_tasks = 0usize;
    let mut completed_tasks = 0usize;
    let mut total_links = 0usize;
    let mut broken_links = 0usize;
    let mut orphan_notes = 0usize;
    let mut tag_set: HashSet<String> = HashSet::new();

    for note in notes {
        match note.note_type {
            NoteType::Note => notes_by_type.note += 1,
            NoteType::Daily => notes_by_type.daily += 1,
            NoteType::Weekly => notes_by_type.weekly += 1,
            NoteType::Template => notes_by_type.template += 1,
        }
        if note.pinned {
            pinned_notes += 1;
        }
        for tag in &note.tags {
            tag_set.insert(tag.clone());
        }
        for task in &note.tasks {
            total_tasks += 1;
            if task.completed {
                completed_tasks += 1;
            } else {
                open_tasks += 1;
            }
        }
        total_links += note.links.len();
        for link_id in &note.links {
            if !notes_by_id.contains_key(link_id)
                && !is_valid_date_string(link_id)
                && !is_valid_week_string(link_id)
            {
                broken_links += 1;
            }
        }
        if note.links.is_empty() && note.backlinks.is_empty() {
            orphan_notes += 1;
        }
    }

    VaultStats {
        total_notes: notes.len(),
        notes_by_type,
        pinned_notes,
        total_tasks,
        open_tasks,
        completed_tasks,
        total_tags: tag_set.len(),
        total_links,
        broken_links,
        orphan_notes,
        attachment_count,
    }
}

fn collect_all_tasks(notes: &[Note]) -> Vec<TaskWithNote> {
    let mut all = Vec::new();
    for note in notes {
        for (idx, task) in note.tasks.iter().enumerate() {
            all.push(TaskWithNote {
                task: task.clone(),
                note_id: note.id.clone(),
                note_type: note.note_type,
                note_display_name: note.display_name.clone(),
                task_index: idx,
            });
        }
    }
    all
}

fn resolve_task_index(
    tasks: &[Task],
    task_index: Option<usize>,
    task_text: Option<&str>,
) -> Result<usize, String> {
    if let Some(idx) = task_index {
        if idx >= tasks.len() {
            return Err(format!(
                "taskIndex {idx} out of range (note has {} tasks).",
                tasks.len()
            ));
        }
        return Ok(idx);
    }
    let Some(raw) = task_text.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err("Provide either taskIndex or taskText to identify the task.".to_string());
    };
    let needle = raw.to_ascii_lowercase();
    if let Some(idx) = tasks
        .iter()
        .position(|t| t.text.trim().to_ascii_lowercase() == needle)
    {
        return Ok(idx);
    }
    let partial: Vec<usize> = tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.text.to_ascii_lowercase().contains(&needle))
        .map(|(i, _)| i)
        .collect();
    if partial.len() == 1 {
        return Ok(partial[0]);
    }
    if partial.is_empty() {
        return Err(format!("No task matching \"{raw}\" found in note."));
    }
    let indices = partial
        .iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "Multiple tasks match \"{raw}\" (indices: {indices}). Pass taskIndex instead."
    ))
}

fn get_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(|v| v.as_str())
}

fn get_bool(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(|v| v.as_bool())
}

fn get_usize(args: &Value, key: &str) -> Option<usize> {
    args.get(key).and_then(|v| v.as_u64()).map(|n| n as usize)
}

pub struct LumenMcpServer<V: VaultBackend> {
    vault: Arc<V>,
}

impl<V: VaultBackend> LumenMcpServer<V> {
    pub fn new(vault: Arc<V>) -> Self {
        Self { vault }
    }

    pub async fn run_stdio(&self) -> Result<(), String> {
        let stdin = tokio::io::stdin();
        let mut stdout = tokio::io::stdout();
        let mut reader = BufReader::new(stdin).lines();

        while let Some(line) = reader
            .next_line()
            .await
            .map_err(|e| format!("Failed to read from stdin: {e}"))?
        {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let response = match serde_json::from_str::<JsonRpcRequest>(trimmed) {
                Ok(req) => self.handle_request(req).await,
                Err(e) => Some(err_response(
                    Value::Null,
                    -32700,
                    format!("Parse error: {e}"),
                )),
            };
            if let Some(resp) = response {
                let mut serialized = serde_json::to_string(&resp)
                    .map_err(|e| format!("Failed to serialize response: {e}"))?;
                serialized.push('\n');
                stdout
                    .write_all(serialized.as_bytes())
                    .await
                    .map_err(|e| format!("Failed to write to stdout: {e}"))?;
                stdout
                    .flush()
                    .await
                    .map_err(|e| format!("Failed to flush stdout: {e}"))?;
            }
        }
        Ok(())
    }

    pub async fn handle_request(&self, req: JsonRpcRequest) -> Option<JsonRpcResponse> {
        let Some(id) = req.id else {
            // JSON-RPC notification (e.g. notifications/initialized, notifications/cancelled)
            return None;
        };

        let params = req.params.unwrap_or_else(|| json!({}));

        let resp = match req.method.as_str() {
            "initialize" => self.handle_initialize(id, &params),
            "ping" => ok_response(id, json!({})),
            "tools/list" => ok_response(id, json!({ "tools": Self::tool_definitions() })),
            "tools/call" => {
                let name = get_str(&params, "name").unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let result = self.call_tool(name, &args).await;
                ok_response(id, result)
            }
            "resources/list" => ok_response(id, json!({ "resources": Self::resource_definitions() })),
            "resources/templates/list" => ok_response(
                id,
                json!({ "resourceTemplates": Self::resource_template_definitions() }),
            ),
            "resources/read" => {
                let uri = get_str(&params, "uri").unwrap_or("");
                match self.read_resource(uri).await {
                    Ok(res) => ok_response(id, res),
                    Err(msg) => err_response(id, -32602, msg),
                }
            }
            other => err_response(id, -32601, format!("Method not found: {other}")),
        };

        Some(resp)
    }

    fn handle_initialize(&self, id: Value, params: &Value) -> JsonRpcResponse {
        let requested = get_str(params, "protocolVersion").unwrap_or(SUPPORTED_PROTOCOL_VERSIONS[0]);
        let negotiated = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
            requested
        } else {
            SUPPORTED_PROTOCOL_VERSIONS[0]
        };

        ok_response(
            id,
            json!({
                "protocolVersion": negotiated,
                "capabilities": {
                    "tools": {},
                    "resources": {}
                },
                "serverInfo": {
                    "name": SERVER_NAME,
                    "version": SERVER_VERSION
                }
            }),
        )
    }

    fn resource_definitions() -> Value {
        json!([
            {
                "uri": "lumen://syntax-guide",
                "name": "lumen-syntax-guide",
                "title": "Lumen Markdown & Query Syntax Guide",
                "description": "Reference for wikilinks, embeds, tags, tasks, priorities, frontmatter, dates, templates, and search syntax.",
                "mimeType": "text/markdown"
            },
            {
                "uri": "lumen://stats",
                "name": "lumen-stats",
                "title": "Lumen Vault Statistics",
                "description": "Summary counts for notes, tasks, tags, links, and attachments.",
                "mimeType": "application/json"
            },
            {
                "uri": "lumen://tags",
                "name": "lumen-tags",
                "title": "Lumen Vault Tags",
                "description": "All tags and their note counts across the vault.",
                "mimeType": "application/json"
            }
        ])
    }

    fn resource_template_definitions() -> Value {
        json!([
            {
                "uriTemplate": "lumen://notes/{+id}",
                "name": "lumen-note",
                "title": "Lumen Note Markdown",
                "description": "Read raw markdown content of a note by its ID.",
                "mimeType": "text/markdown"
            }
        ])
    }

    pub async fn read_resource(&self, uri: &str) -> Result<Value, String> {
        let cfg = self.vault.config();
        let lumen_url = cfg.lumen_url.as_deref();

        if uri == "lumen://syntax-guide" {
            return Ok(json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "text/markdown",
                    "text": LUMEN_SYNTAX_GUIDE
                }]
            }));
        }

        if uri == "lumen://stats" {
            let data = self.vault.load_vault(false).await?;
            let stats =
                compute_vault_stats(&data.notes, &data.notes_by_id, data.attachments.len());
            let mut obj = serde_json::to_value(&stats).unwrap_or_else(|_| json!({}));
            if let Some(m) = obj.as_object_mut() {
                m.insert("lumenUrl".to_string(), json!(lumen_url));
                m.insert(
                    "repo".to_string(),
                    json!(format!("{}/{}", cfg.owner, cfg.repo)),
                );
                m.insert("branch".to_string(), json!(cfg.branch));
                m.insert("commitSha".to_string(), json!(data.commit_sha));
            }
            return Ok(json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&obj).unwrap_or_default()
                }]
            }));
        }

        if uri == "lumen://tags" {
            let data = self.vault.load_vault(false).await?;
            let mut counts: HashMap<String, usize> = HashMap::new();
            for note in &data.notes {
                for tag in &note.tags {
                    *counts.entry(tag.clone()).or_insert(0) += 1;
                }
            }
            let mut tags: Vec<(String, usize)> = counts.into_iter().collect();
            tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let list: Vec<Value> = tags
                .into_iter()
                .map(|(tag, count)| json!({ "tag": tag, "count": count }))
                .collect();
            return Ok(json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&list).unwrap_or_default()
                }]
            }));
        }

        if let Some(raw_id) = uri.strip_prefix("lumen://notes/") {
            let decoded = percent_decode_str(raw_id)
                .decode_utf8()
                .map_err(|e| format!("Invalid percent-encoding in note URI: {e}"))?;
            let id = normalize_note_id(&decoded);
            let data = self.vault.load_vault(false).await?;
            let note = data
                .notes_by_id
                .get(&id)
                .ok_or_else(|| format!("Note \"{id}\" not found."))?;
            return Ok(json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "text/markdown",
                    "text": note.content
                }]
            }));
        }

        Err(format!("Unknown resource URI: {uri}"))
    }

    fn tool_definitions() -> Value {
        json!([
            {
                "name": "vault_stats",
                "title": "Get Vault Statistics",
                "description": "Return counts for notes by type, pinned notes, tasks, tags, links, broken links, orphan notes, attachments, commit SHA, and configured Lumen server URL.",
                "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "refresh_vault_cache",
                "title": "Refresh Vault Cache",
                "description": "Force-refresh the in-memory vault cache from GitHub HEAD.",
                "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "list_notes",
                "title": "List Notes",
                "description": "List notes in the Lumen vault with optional type, pinned, tag filtering, sorting, and pagination.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "type": { "type": "string", "enum": ["note", "daily", "weekly", "template"] },
                        "tag": { "type": "string", "description": "Filter notes containing this tag (without leading #)" },
                        "pinned": { "type": "boolean" },
                        "sort": { "type": "string", "description": "Lumen sort expression, e.g. 'updated_at:desc', 'title:asc', 'backlinks:desc'" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 500 },
                        "offset": { "type": "integer", "minimum": 0 }
                    }
                },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "search_notes",
                "title": "Search Notes",
                "description": "Search notes using Lumen's full query syntax (fuzzy text, tag:, date:, type:, has:, no:, pinned:, links:, backlinks:, tasks:, frontmatter keys, ranges, and sort:). Read lumen://syntax-guide for full syntax.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Lumen search query, e.g. 'tag:work -tag:archive has:tasks sort:updated_at:desc'" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 500 },
                        "offset": { "type": "integer", "minimum": 0 },
                        "includeContent": { "type": "boolean", "description": "Include full markdown content in each result" }
                    },
                    "required": ["query"]
                },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "get_note",
                "title": "Get Note",
                "description": "Fetch a note by ID (or natural date/week for daily/weekly notes), returning raw markdown, optional expanded embeds, frontmatter, tags, links, backlinks, tasks, footnotes, Git blob sha, and Lumen URL.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "Note ID (without .md), or natural date/week like 'today', 'yesterday', 'this week'" },
                        "resolveEmbeds": { "type": "boolean", "description": "Inline ![[note]] embeds recursively" },
                        "embedMaxDepth": { "type": "integer", "minimum": 1, "maximum": 5 }
                    },
                    "required": ["id"]
                },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "create_note",
                "title": "Create Note",
                "description": "Create a new Lumen Markdown note in GitHub. Supports setting ID (auto-generated if omitted), content, and frontmatter properties (pinned, alias, width, tags, birthday, isbn, image, or custom keys).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "Note ID without .md extension (defaults to Unix timestamp if omitted)" },
                        "content": { "type": "string", "description": "Markdown body (may include YAML frontmatter)" },
                        "frontmatter": { "type": "object", "description": "Frontmatter key/value pairs to merge into the note" },
                        "overwrite": { "type": "boolean", "description": "Allow overwriting if the note already exists" },
                        "commitMessage": { "type": "string" }
                    },
                    "required": ["content"]
                }
            },
            {
                "name": "update_note",
                "title": "Update Note",
                "description": "Update an existing note via full replace, append, prepend, or exact find/replace patch. Optionally guard against conflicts using expectedSha.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "mode": { "type": "string", "enum": ["replace", "append", "prepend", "patch"] },
                        "content": { "type": "string", "description": "New content for replace/append/prepend modes." },
                        "find": { "type": "string", "description": "Exact text to match in patch mode." },
                        "replace": { "type": "string", "description": "Replacement text in patch mode." },
                        "replaceAll": { "type": "boolean", "description": "Replace all occurrences in patch mode (default false)." },
                        "expectedSha": { "type": "string", "description": "Optional Git blob SHA for optimistic concurrency." },
                        "commitMessage": { "type": "string" }
                    },
                    "required": ["id"]
                }
            },
            {
                "name": "delete_note",
                "title": "Delete Note",
                "description": "Delete a note from the GitHub vault.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "expectedSha": { "type": "string" },
                        "commitMessage": { "type": "string" }
                    },
                    "required": ["id"]
                },
                "annotations": { "destructiveHint": true }
            },
            {
                "name": "rename_note",
                "title": "Rename Note & Update Backlinks",
                "description": "Rename a note ID and atomically rewrite all [[oldId]], [[oldId|Label]], and ![[oldId]] references across the entire vault in a single Git commit.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "oldId": { "type": "string" },
                        "newId": { "type": "string" },
                        "updateReferences": { "type": "boolean", "description": "Update wikilinks and embeds in other notes (default true)." },
                        "commitMessage": { "type": "string" }
                    },
                    "required": ["oldId", "newId"]
                }
            },
            {
                "name": "update_frontmatter",
                "title": "Update Note Frontmatter",
                "description": "Set, remove (pass null), or rename YAML frontmatter keys while preserving existing formatting. Supports pinned, alias, width, tags, birthday, isbn, image, and arbitrary custom fields.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "set": { "type": "object", "description": "Properties to add/update; set value to null to remove a key." },
                        "rename": {
                            "type": "object",
                            "properties": {
                                "oldKey": { "type": "string" },
                                "newKey": { "type": "string" }
                            },
                            "required": ["oldKey", "newKey"]
                        },
                        "expectedSha": { "type": "string" },
                        "commitMessage": { "type": "string" }
                    },
                    "required": ["id"]
                }
            },
            {
                "name": "get_or_create_daily_note",
                "title": "Get or Create Daily Note",
                "description": "Resolve a date ('today', 'tomorrow', 'yesterday', 'next monday', '2026-12-24') to YYYY-MM-DD and fetch the daily note, creating it if missing (optionally from a template).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "date": { "type": "string", "description": "Natural or ISO date (default: 'today')" },
                        "createIfMissing": { "type": "boolean" },
                        "initialContent": { "type": "string" },
                        "templateNameOrId": { "type": "string" }
                    }
                }
            },
            {
                "name": "get_or_create_weekly_note",
                "title": "Get or Create Weekly Note",
                "description": "Resolve a week ('this week', 'next week', 'last week', '2026-W52') and fetch the weekly note, creating it if missing.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "week": { "type": "string", "description": "Natural or ISO week (default: 'this week')" },
                        "createIfMissing": { "type": "boolean" },
                        "initialContent": { "type": "string" }
                    }
                }
            },
            {
                "name": "list_tags",
                "title": "List Tags",
                "description": "List all tags (including hierarchical parent/child tags) with note counts.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "prefix": { "type": "string", "description": "Optional tag prefix filter (without #)" }
                    }
                },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "rename_or_delete_tag",
                "title": "Rename or Delete Tag",
                "description": "Rename or delete a tag (including child tags like foo/bar) in both frontmatter and inline text across all matching notes in one atomic Git commit.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "oldTag": { "type": "string", "description": "Existing tag name (without leading #)" },
                        "newTag": { "type": ["string", "null"], "description": "New tag name (without #), or null to delete the tag." },
                        "commitMessage": { "type": "string" }
                    },
                    "required": ["oldTag", "newTag"]
                },
                "annotations": { "destructiveHint": true }
            },
            {
                "name": "get_note_graph",
                "title": "Get Backlinks, Links, Broken Links & Orphans",
                "description": "Inspect outbound links and backlinks for a single note, or return vault-wide broken links and orphan notes when id is omitted.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string", "description": "Optional note ID. Omit for vault-wide broken links and orphan notes." }
                    }
                },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "search_tasks",
                "title": "Search Tasks",
                "description": "Search tasks across all notes using Lumen's task query syntax (completed:false, priority:1, date:<=tomorrow, tag:work, link:note-id, note:note-id, sort:priority,date).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Task query string (empty returns all tasks)." },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 500 },
                        "offset": { "type": "integer", "minimum": 0 }
                    }
                },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "manage_task",
                "title": "Create or Update Task",
                "description": "Add, complete/reopen, reschedule, reprioritize, edit text, or delete a task inside a note.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "noteId": { "type": "string" },
                        "action": { "type": "string", "enum": ["add", "toggle", "complete", "reopen", "schedule", "prioritize", "edit", "delete"] },
                        "taskIndex": { "type": "integer", "minimum": 0, "description": "Zero-based task index inside the note (from get_note or search_tasks)." },
                        "taskText": { "type": "string", "description": "Task text (for action='add', 'edit', or matching an existing task when taskIndex is omitted)." },
                        "matchText": { "type": "string", "description": "Substring to identify existing task when action='edit' and taskIndex is omitted." },
                        "completed": { "type": "boolean", "description": "Initial completed state for action='add'" },
                        "date": { "type": ["string", "null"], "description": "Date for add/schedule ('today', '2026-12-24', or null to clear)" },
                        "priority": { "type": ["integer", "null"], "enum": [1, 2, 3, null], "description": "Priority 1 (!!1 highest), 2 (!!2), 3 (!!3 lowest), or null to clear" },
                        "tags": { "type": "array", "items": { "type": "string" }, "description": "Tags to include when action='add'" },
                        "section": { "type": "string", "description": "Optional markdown heading under which to append when action='add'" },
                        "expectedSha": { "type": "string" },
                        "commitMessage": { "type": "string" }
                    },
                    "required": ["noteId", "action"]
                }
            },
            {
                "name": "list_templates",
                "title": "List Templates",
                "description": "List all template notes in the vault with their parsed metadata and input definitions.",
                "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "create_note_from_template",
                "title": "Create Note from Template",
                "description": "Render a Lumen template note (EJS-compatible) using supplied inputs and create the resulting note.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "template": { "type": "string", "description": "Template note ID or template name." },
                        "inputs": { "type": "object", "additionalProperties": { "type": "string" } },
                        "noteId": { "type": "string", "description": "Override rendered note ID." },
                        "overwrite": { "type": "boolean" },
                        "commitMessage": { "type": "string" }
                    },
                    "required": ["template"]
                }
            },
            {
                "name": "resolve_note_embeds",
                "title": "Resolve Note Embeds",
                "description": "Expand all ![[note-id]] transclusions inside a note recursively.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "maxDepth": { "type": "integer", "minimum": 1, "maximum": 5 }
                    },
                    "required": ["id"]
                },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "get_footnotes",
                "title": "Get Footnotes",
                "description": "List all footnotes in a note, or fetch a single footnote definition by ID.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "noteId": { "type": "string" },
                        "footnoteId": { "type": "string" }
                    },
                    "required": ["noteId"]
                },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "list_attachments",
                "title": "List Attachments",
                "description": "List non-markdown attachment files stored in the GitHub vault.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "limit": { "type": "integer", "minimum": 1, "maximum": 500 }
                    }
                },
                "annotations": { "readOnlyHint": true }
            },
            {
                "name": "upload_attachment",
                "title": "Upload Attachment",
                "description": "Upload a binary or text attachment file (base64-encoded) into the GitHub vault.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Relative attachment path inside the vault, e.g. 'assets/diagram.png'" },
                        "contentBase64": { "type": "string", "description": "Base64-encoded file bytes (or data URI)" },
                        "overwrite": { "type": "boolean" },
                        "commitMessage": { "type": "string" }
                    },
                    "required": ["path", "contentBase64"]
                }
            }
        ])
    }

    pub async fn call_tool(&self, name: &str, args: &Value) -> Value {
        match self.dispatch_tool(name, args).await {
            Ok(val) => tool_json_result(val),
            Err(err) => tool_error_result(err),
        }
    }

    async fn dispatch_tool(&self, name: &str, args: &Value) -> Result<Value, String> {
        let cfg = self.vault.config();
        let lumen_url = cfg.lumen_url.as_deref();

        match name {
            "vault_stats" => {
                let data = self.vault.load_vault(false).await?;
                let stats =
                    compute_vault_stats(&data.notes, &data.notes_by_id, data.attachments.len());
                let mut val = serde_json::to_value(&stats).unwrap_or_else(|_| json!({}));
                if let Some(m) = val.as_object_mut() {
                    m.insert("lumenUrl".to_string(), json!(lumen_url));
                    m.insert(
                        "repo".to_string(),
                        json!(format!("{}/{}", cfg.owner, cfg.repo)),
                    );
                    m.insert("branch".to_string(), json!(cfg.branch));
                    m.insert("pathPrefix".to_string(), json!(cfg.path_prefix));
                    m.insert("commitSha".to_string(), json!(data.commit_sha));
                }
                Ok(val)
            }

            "refresh_vault_cache" => {
                let data = self.vault.load_vault(true).await?;
                Ok(json!({
                    "commitSha": data.commit_sha,
                    "noteCount": data.notes.len(),
                    "attachmentCount": data.attachments.len()
                }))
            }

            "list_notes" => {
                let data = self.vault.load_vault(false).await?;
                let mut clauses: Vec<String> = Vec::new();
                if let Some(t) = get_str(args, "type") {
                    clauses.push(format!("type:{t}"));
                }
                if let Some(tag) = get_str(args, "tag") {
                    let clean = tag.trim_start_matches('#');
                    clauses.push(format!("tag:{clean}"));
                }
                if let Some(pinned) = get_bool(args, "pinned") {
                    clauses.push(format!("pinned:{pinned}"));
                }
                if let Some(sort) = get_str(args, "sort") {
                    clauses.push(format!("sort:{sort}"));
                }
                let matched = if clauses.is_empty() {
                    data.notes.clone()
                } else {
                    search_notes(&data.notes, &clauses.join(" "))
                };
                let limit = get_usize(args, "limit").unwrap_or(50).clamp(1, 500);
                let offset = get_usize(args, "offset").unwrap_or(0);
                let total = matched.len();
                let page: Vec<NoteSummary> = matched
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|n| to_note_summary(n, lumen_url))
                    .collect();
                Ok(json!({
                    "total": total,
                    "offset": offset,
                    "limit": limit,
                    "notes": page
                }))
            }

            "search_notes" => {
                let query = get_str(args, "query").unwrap_or("");
                let limit = get_usize(args, "limit").unwrap_or(50).clamp(1, 500);
                let offset = get_usize(args, "offset").unwrap_or(0);
                let include_content = get_bool(args, "includeContent").unwrap_or(false);
                let data = self.vault.load_vault(false).await?;
                let matched = search_notes(&data.notes, query);
                let total = matched.len();
                let page: Vec<Value> = matched
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|note| {
                        let mut v =
                            serde_json::to_value(to_note_summary(note, lumen_url)).unwrap();
                        if include_content {
                            if let Some(m) = v.as_object_mut() {
                                m.insert("content".to_string(), json!(note.content));
                            }
                        }
                        v
                    })
                    .collect();
                Ok(json!({
                    "query": query,
                    "total": total,
                    "offset": offset,
                    "limit": limit,
                    "notes": page
                }))
            }

            "get_note" => {
                let raw_id = get_str(args, "id")
                    .ok_or_else(|| "Missing required parameter \"id\".".to_string())?;
                let resolve_embeds = get_bool(args, "resolveEmbeds").unwrap_or(false);
                let embed_max_depth = get_usize(args, "embedMaxDepth").unwrap_or(3).clamp(1, 5);
                let data = self.vault.load_vault(false).await?;
                let mut normalized_id = normalize_note_id(raw_id);
                let mut note_opt = data.notes_by_id.get(&normalized_id);

                if note_opt.is_none() {
                    if let Some(natural_date) = resolve_natural_date(raw_id, None) {
                        if data.notes_by_id.contains_key(&natural_date) {
                            normalized_id = natural_date;
                            note_opt = data.notes_by_id.get(&normalized_id);
                        }
                    }
                }
                if note_opt.is_none() {
                    if let Some(natural_week) = resolve_natural_week(raw_id, None) {
                        if data.notes_by_id.contains_key(&natural_week) {
                            normalized_id = natural_week;
                            note_opt = data.notes_by_id.get(&normalized_id);
                        }
                    }
                }

                let note = note_opt.ok_or_else(|| format!("Note \"{raw_id}\" not found."))?;
                let file = self.vault.get_note_file(&note.id).await?;
                let expanded_content = if resolve_embeds {
                    Some(inline_note_embeds(
                        &note.content,
                        &|target_id| data.notes_by_id.get(target_id).map(|n| n.content.clone()),
                        embed_max_depth,
                    ))
                } else {
                    None
                };

                let tasks: Vec<Value> = note
                    .tasks
                    .iter()
                    .enumerate()
                    .map(|(task_index, task)| {
                        let mut v = serde_json::to_value(task).unwrap();
                        if let Some(m) = v.as_object_mut() {
                            m.insert("taskIndex".to_string(), json!(task_index));
                        }
                        v
                    })
                    .collect();

                let mut resp = json!({
                    "id": note.id,
                    "path": file.as_ref().map(|f| f.path.clone()),
                    "sha": file.as_ref().map(|f| f.sha.clone()),
                    "url": build_note_url(lumen_url, &note.id),
                    "displayName": note.display_name,
                    "title": note.title,
                    "type": note.note_type,
                    "alias": note.alias,
                    "pinned": note.pinned,
                    "updatedAt": note.updated_at,
                    "frontmatter": note.frontmatter,
                    "visibleFrontmatter": get_visible_frontmatter(&note.frontmatter),
                    "tags": note.tags,
                    "dates": note.dates,
                    "links": note.links,
                    "backlinks": note.backlinks,
                    "tasks": tasks,
                    "footnotes": extract_footnotes(&note.content),
                    "content": note.content
                });
                if let Some(exp) = expanded_content {
                    resp["expandedContent"] = json!(exp);
                }
                Ok(resp)
            }

            "create_note" => {
                let content = get_str(args, "content")
                    .ok_or_else(|| "Missing required parameter \"content\".".to_string())?;
                let overwrite = get_bool(args, "overwrite").unwrap_or(false);
                let note_id = get_str(args, "id")
                    .map(normalize_note_id)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(generate_note_id);

                let mut final_content = content.to_string();
                if let Some(fm_obj) = args.get("frontmatter").and_then(|v| v.as_object()) {
                    if !fm_obj.is_empty() {
                        final_content = update_frontmatter_value(&final_content, fm_obj);
                    }
                }
                let message = get_str(args, "commitMessage")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("Create note {note_id}"));

                let result = self
                    .vault
                    .write_note_file(WriteNoteOptions {
                        id: note_id.clone(),
                        content: final_content,
                        message,
                        expected_sha: None,
                        create_only: !overwrite,
                    })
                    .await?;

                Ok(json!({
                    "id": note_id,
                    "path": result.path,
                    "sha": result.sha,
                    "commitSha": result.commit_sha,
                    "url": build_note_url(lumen_url, &note_id)
                }))
            }

            "update_note" => {
                let raw_id = get_str(args, "id")
                    .ok_or_else(|| "Missing required parameter \"id\".".to_string())?;
                let note_id = normalize_note_id(raw_id);
                let mode = get_str(args, "mode").unwrap_or("replace");
                let existing = self
                    .vault
                    .get_note_file(&note_id)
                    .await?
                    .ok_or_else(|| format!("Note \"{note_id}\" not found."))?;

                let next_content = match mode {
                    "replace" => get_str(args, "content")
                        .ok_or_else(|| "Mode 'replace' requires content.".to_string())?
                        .to_string(),
                    "append" => {
                        let c = get_str(args, "content")
                            .ok_or_else(|| "Mode 'append' requires content.".to_string())?;
                        let sep = if existing.content.ends_with('\n') || existing.content.is_empty()
                        {
                            ""
                        } else {
                            "\n"
                        };
                        format!("{}{sep}{c}", existing.content)
                    }
                    "prepend" => {
                        let c = get_str(args, "content")
                            .ok_or_else(|| "Mode 'prepend' requires content.".to_string())?;
                        let sep = if c.ends_with('\n') || existing.content.is_empty() {
                            ""
                        } else {
                            "\n"
                        };
                        format!("{c}{sep}{}", existing.content)
                    }
                    "patch" => {
                        let find = get_str(args, "find")
                            .ok_or_else(|| "Mode 'patch' requires both find and replace.".to_string())?;
                        let replace = get_str(args, "replace")
                            .ok_or_else(|| "Mode 'patch' requires both find and replace.".to_string())?;
                        let replace_all = get_bool(args, "replaceAll").unwrap_or(false);
                        if !existing.content.contains(find) {
                            return Err(format!("Target text not found in note \"{note_id}\"."));
                        }
                        if replace_all {
                            existing.content.replace(find, replace)
                        } else {
                            existing.content.replacen(find, replace, 1)
                        }
                    }
                    other => return Err(format!("Unsupported update mode \"{other}\".")),
                };

                let expected_sha = get_str(args, "expectedSha")
                    .map(ToString::to_string)
                    .or(Some(existing.sha));
                let message = get_str(args, "commitMessage")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("Update note {note_id}"));

                let result = self
                    .vault
                    .write_note_file(WriteNoteOptions {
                        id: note_id.clone(),
                        content: next_content,
                        message,
                        expected_sha,
                        create_only: false,
                    })
                    .await?;

                Ok(json!({
                    "id": note_id,
                    "path": result.path,
                    "sha": result.sha,
                    "commitSha": result.commit_sha,
                    "url": build_note_url(lumen_url, &note_id)
                }))
            }

            "delete_note" => {
                let raw_id = get_str(args, "id")
                    .ok_or_else(|| "Missing required parameter \"id\".".to_string())?;
                let note_id = normalize_note_id(raw_id);
                let expected_sha = get_str(args, "expectedSha").map(ToString::to_string);
                let message = get_str(args, "commitMessage")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("Delete note {note_id}"));

                let result = self
                    .vault
                    .delete_note_file(DeleteNoteOptions {
                        id: note_id.clone(),
                        message,
                        expected_sha,
                    })
                    .await?;

                Ok(json!({
                    "id": note_id,
                    "deleted": true,
                    "path": result.path,
                    "commitSha": result.commit_sha
                }))
            }

            "rename_note" => {
                let old_id = get_str(args, "oldId")
                    .ok_or_else(|| "Missing required parameter \"oldId\".".to_string())?;
                let new_id = get_str(args, "newId")
                    .ok_or_else(|| "Missing required parameter \"newId\".".to_string())?;
                let update_references = get_bool(args, "updateReferences").unwrap_or(true);
                let from_id = normalize_note_id(old_id);
                let to_id = normalize_note_id(new_id);
                if from_id == to_id {
                    return Err("oldId and newId are identical.".to_string());
                }

                let data = self.vault.load_vault(true).await?;
                let source_note = data
                    .notes_by_id
                    .get(&from_id)
                    .ok_or_else(|| format!("Note \"{from_id}\" not found."))?;
                if data.notes_by_id.contains_key(&to_id) {
                    return Err(format!("Target note \"{to_id}\" already exists."));
                }

                let prefix = if cfg.path_prefix.is_empty() {
                    String::new()
                } else {
                    format!("{}/", cfg.path_prefix)
                };
                let old_path = format!("{prefix}{from_id}.md");
                let new_path = format!("{prefix}{to_id}.md");

                let mut changes = vec![
                    FileChange {
                        path: old_path,
                        content: None,
                    },
                    FileChange {
                        path: new_path,
                        content: Some(source_note.content.clone()),
                    },
                ];

                let mut updated_ref_notes: Vec<String> = Vec::new();
                if update_references {
                    for note in &data.notes {
                        if note.id == from_id {
                            continue;
                        }
                        let rewritten = update_wikilinks(&note.content, &from_id, &to_id);
                        if rewritten != note.content {
                            changes.push(FileChange {
                                path: format!("{prefix}{}.md", note.id),
                                content: Some(rewritten),
                            });
                            updated_ref_notes.push(note.id.clone());
                        }
                    }
                }

                let message = get_str(args, "commitMessage")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("Rename note {from_id} to {to_id}"));

                let committed = self
                    .vault
                    .commit_changes(CommitChangesOptions { changes, message })
                    .await?;

                Ok(json!({
                    "oldId": from_id,
                    "newId": to_id,
                    "newUrl": build_note_url(lumen_url, &to_id),
                    "updatedReferencesCount": updated_ref_notes.len(),
                    "updatedReferences": updated_ref_notes,
                    "commitSha": committed.commit_sha
                }))
            }

            "update_frontmatter" => {
                let raw_id = get_str(args, "id")
                    .ok_or_else(|| "Missing required parameter \"id\".".to_string())?;
                let note_id = normalize_note_id(raw_id);
                let existing = self
                    .vault
                    .get_note_file(&note_id)
                    .await?
                    .ok_or_else(|| format!("Note \"{note_id}\" not found."))?;

                let mut updated = existing.content.clone();
                if let Some(rename_obj) = args.get("rename").and_then(|v| v.as_object()) {
                    if let (Some(old_k), Some(new_k)) = (
                        rename_obj.get("oldKey").and_then(|v| v.as_str()),
                        rename_obj.get("newKey").and_then(|v| v.as_str()),
                    ) {
                        updated = update_frontmatter_key(&updated, old_k, new_k);
                    }
                }
                if let Some(set_obj) = args.get("set").and_then(|v| v.as_object()) {
                    if !set_obj.is_empty() {
                        updated = update_frontmatter_value(&updated, set_obj);
                    }
                }

                let expected_sha = get_str(args, "expectedSha")
                    .map(ToString::to_string)
                    .or(Some(existing.sha));
                let message = get_str(args, "commitMessage")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("Update frontmatter on {note_id}"));

                let result = self
                    .vault
                    .write_note_file(WriteNoteOptions {
                        id: note_id.clone(),
                        content: updated,
                        message,
                        expected_sha,
                        create_only: false,
                    })
                    .await?;

                Ok(json!({
                    "id": note_id,
                    "path": result.path,
                    "sha": result.sha,
                    "commitSha": result.commit_sha,
                    "url": build_note_url(lumen_url, &note_id)
                }))
            }

            "get_or_create_daily_note" => {
                let date_input = get_str(args, "date").unwrap_or("today");
                let create_if_missing = get_bool(args, "createIfMissing").unwrap_or(true);
                let initial_content = get_str(args, "initialContent");
                let template_ref = get_str(args, "templateNameOrId");

                let date_id = resolve_natural_date(date_input, None).ok_or_else(|| {
                    format!("Could not resolve date \"{date_input}\". Use YYYY-MM-DD or natural language like \"today\".")
                })?;

                let data = self.vault.load_vault(false).await?;
                if let Some(existing) = data.notes_by_id.get(&date_id) {
                    let tasks: Vec<Value> = existing
                        .tasks
                        .iter()
                        .enumerate()
                        .map(|(task_index, t)| {
                            let mut v = serde_json::to_value(t).unwrap();
                            if let Some(m) = v.as_object_mut() {
                                m.insert("taskIndex".to_string(), json!(task_index));
                            }
                            v
                        })
                        .collect();
                    return Ok(json!({
                        "created": false,
                        "id": existing.id,
                        "formattedDate": format_date(&date_id, false, false),
                        "distance": format_date_distance(&date_id, None),
                        "url": build_note_url(lumen_url, &existing.id),
                        "content": existing.content,
                        "tasks": tasks,
                        "backlinks": existing.backlinks
                    }));
                }

                if !create_if_missing {
                    return Ok(json!({
                        "created": false,
                        "exists": false,
                        "id": date_id,
                        "formattedDate": format_date(&date_id, false, false),
                        "distance": format_date_distance(&date_id, None),
                        "url": build_note_url(lumen_url, &date_id)
                    }));
                }

                let mut content = initial_content.unwrap_or("").to_string();
                if let Some(tpl_name_or_id) = template_ref {
                    let target_lower = tpl_name_or_id.to_ascii_lowercase();
                    let tpl_note = data.notes.iter().find(|n| {
                        extract_template(n)
                            .map(|tpl| {
                                n.id == tpl_name_or_id
                                    || tpl.name.to_ascii_lowercase() == target_lower
                            })
                            .unwrap_or(false)
                    });
                    let tpl_note = tpl_note
                        .ok_or_else(|| format!("Template \"{tpl_name_or_id}\" not found."))?;
                    let tpl = extract_template(tpl_note).unwrap();
                    let mut inputs = BTreeMap::new();
                    inputs.insert("date".to_string(), date_id.clone());
                    let rendered = render_template(&tpl, &inputs, None)?;
                    content = rendered.content;
                }

                let result = self
                    .vault
                    .write_note_file(WriteNoteOptions {
                        id: date_id.clone(),
                        content: content.clone(),
                        message: format!("Create daily note {date_id}"),
                        expected_sha: None,
                        create_only: true,
                    })
                    .await?;

                Ok(json!({
                    "created": true,
                    "id": date_id,
                    "formattedDate": format_date(&date_id, false, false),
                    "distance": format_date_distance(&date_id, None),
                    "path": result.path,
                    "sha": result.sha,
                    "commitSha": result.commit_sha,
                    "url": build_note_url(lumen_url, &date_id),
                    "content": content
                }))
            }

            "get_or_create_weekly_note" => {
                let week_input = get_str(args, "week").unwrap_or("this week");
                let create_if_missing = get_bool(args, "createIfMissing").unwrap_or(true);
                let initial_content = get_str(args, "initialContent").unwrap_or("");

                let week_id = resolve_natural_week(week_input, None).ok_or_else(|| {
                    format!("Could not resolve week \"{week_input}\". Use YYYY-Www or natural language like \"this week\".")
                })?;

                let formatted_week = format_week(&week_id).unwrap_or_else(|_| week_id.clone());
                let data = self.vault.load_vault(false).await?;
                if let Some(existing) = data.notes_by_id.get(&week_id) {
                    let tasks: Vec<Value> = existing
                        .tasks
                        .iter()
                        .enumerate()
                        .map(|(task_index, t)| {
                            let mut v = serde_json::to_value(t).unwrap();
                            if let Some(m) = v.as_object_mut() {
                                m.insert("taskIndex".to_string(), json!(task_index));
                            }
                            v
                        })
                        .collect();
                    return Ok(json!({
                        "created": false,
                        "id": existing.id,
                        "formattedWeek": formatted_week,
                        "distance": format_week_distance(&week_id, None),
                        "url": build_note_url(lumen_url, &existing.id),
                        "content": existing.content,
                        "tasks": tasks,
                        "backlinks": existing.backlinks
                    }));
                }

                if !create_if_missing {
                    return Ok(json!({
                        "created": false,
                        "exists": false,
                        "id": week_id,
                        "formattedWeek": formatted_week,
                        "distance": format_week_distance(&week_id, None),
                        "url": build_note_url(lumen_url, &week_id)
                    }));
                }

                let result = self
                    .vault
                    .write_note_file(WriteNoteOptions {
                        id: week_id.clone(),
                        content: initial_content.to_string(),
                        message: format!("Create weekly note {week_id}"),
                        expected_sha: None,
                        create_only: true,
                    })
                    .await?;

                Ok(json!({
                    "created": true,
                    "id": week_id,
                    "formattedWeek": formatted_week,
                    "distance": format_week_distance(&week_id, None),
                    "path": result.path,
                    "sha": result.sha,
                    "commitSha": result.commit_sha,
                    "url": build_note_url(lumen_url, &week_id),
                    "content": initial_content
                }))
            }

            "list_tags" => {
                let prefix = get_str(args, "prefix");
                let clean_prefix = prefix.map(|p| p.trim_start_matches('#'));
                let data = self.vault.load_vault(false).await?;
                let mut counts: HashMap<String, usize> = HashMap::new();
                for note in &data.notes {
                    for tag in &note.tags {
                        if let Some(p) = clean_prefix {
                            if !p.is_empty() && tag != p && !tag.starts_with(&format!("{p}/")) {
                                continue;
                            }
                        }
                        *counts.entry(tag.clone()).or_insert(0) += 1;
                    }
                }
                let mut tags: Vec<(String, usize)> = counts.into_iter().collect();
                tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                let list: Vec<Value> = tags
                    .into_iter()
                    .map(|(tag, count)| json!({ "tag": tag, "count": count }))
                    .collect();
                Ok(json!({
                    "total": list.len(),
                    "tags": list
                }))
            }

            "rename_or_delete_tag" => {
                let old_tag = get_str(args, "oldTag")
                    .ok_or_else(|| "Missing required parameter \"oldTag\".".to_string())?;
                let clean_old = old_tag.trim_start_matches('#').trim();
                if clean_old.is_empty() {
                    return Err("oldTag cannot be empty.".to_string());
                }
                let clean_new: Option<String> = match args.get("newTag") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) => {
                        let cleaned = s.trim_start_matches('#').trim();
                        if cleaned.is_empty() {
                            None
                        } else {
                            Some(cleaned.to_string())
                        }
                    }
                    _ => return Err("newTag must be a string or null.".to_string()),
                };

                let data = self.vault.load_vault(true).await?;
                let prefix = if cfg.path_prefix.is_empty() {
                    String::new()
                } else {
                    format!("{}/", cfg.path_prefix)
                };

                let mut changes: Vec<FileChange> = Vec::new();
                let mut updated_notes: Vec<String> = Vec::new();

                for note in &data.notes {
                    let rewritten = update_tag(&note.content, clean_old, clean_new.as_deref());
                    if rewritten != note.content {
                        changes.push(FileChange {
                            path: format!("{prefix}{}.md", note.id),
                            content: Some(rewritten),
                        });
                        updated_notes.push(note.id.clone());
                    }
                }

                if changes.is_empty() {
                    return Ok(json!({
                        "updatedCount": 0,
                        "updatedNotes": [],
                        "oldTag": clean_old,
                        "newTag": clean_new
                    }));
                }

                let default_msg = match &clean_new {
                    None => format!("Delete tag #{clean_old}"),
                    Some(nn) => format!("Rename tag #{clean_old} to #{nn}"),
                };
                let message = get_str(args, "commitMessage")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or(default_msg);

                let committed = self
                    .vault
                    .commit_changes(CommitChangesOptions { changes, message })
                    .await?;

                Ok(json!({
                    "oldTag": clean_old,
                    "newTag": clean_new,
                    "updatedCount": updated_notes.len(),
                    "updatedNotes": updated_notes,
                    "commitSha": committed.commit_sha
                }))
            }

            "get_note_graph" => {
                let data = self.vault.load_vault(false).await?;
                if let Some(raw_id) = get_str(args, "id") {
                    let note_id = normalize_note_id(raw_id);
                    let note = data
                        .notes_by_id
                        .get(&note_id)
                        .ok_or_else(|| format!("Note \"{note_id}\" not found."))?;
                    let links: Vec<Value> = note
                        .links
                        .iter()
                        .map(|link_id| {
                            json!({
                                "id": link_id,
                                "exists": data.notes_by_id.contains_key(link_id)
                                    || is_valid_date_string(link_id)
                                    || is_valid_week_string(link_id)
                            })
                        })
                        .collect();
                    let backlinks: Vec<Value> = note
                        .backlinks
                        .iter()
                        .map(|back_id| {
                            let dn = data
                                .notes_by_id
                                .get(back_id)
                                .map(|n| n.display_name.clone())
                                .unwrap_or_else(|| back_id.clone());
                            json!({
                                "id": back_id,
                                "displayName": dn,
                                "url": build_note_url(lumen_url, back_id)
                            })
                        })
                        .collect();
                    return Ok(json!({
                        "id": note.id,
                        "links": links,
                        "backlinks": backlinks
                    }));
                }

                let mut broken_links: Vec<Value> = Vec::new();
                let mut orphan_notes: Vec<Value> = Vec::new();

                for note in &data.notes {
                    for target_id in &note.links {
                        if !data.notes_by_id.contains_key(target_id)
                            && !is_valid_date_string(target_id)
                            && !is_valid_week_string(target_id)
                        {
                            broken_links.push(json!({
                                "sourceId": note.id,
                                "targetId": target_id
                            }));
                        }
                    }
                    if note.links.is_empty() && note.backlinks.is_empty() {
                        orphan_notes.push(json!({
                            "id": note.id,
                            "displayName": note.display_name,
                            "url": build_note_url(lumen_url, &note.id)
                        }));
                    }
                }

                Ok(json!({
                    "brokenLinksCount": broken_links.len(),
                    "brokenLinks": broken_links,
                    "orphanNotesCount": orphan_notes.len(),
                    "orphanNotes": orphan_notes
                }))
            }

            "search_tasks" => {
                let query = get_str(args, "query").unwrap_or("");
                let limit = get_usize(args, "limit").unwrap_or(100).clamp(1, 500);
                let offset = get_usize(args, "offset").unwrap_or(0);
                let data = self.vault.load_vault(false).await?;
                let all_tasks = collect_all_tasks(&data.notes);
                let matched = if query.trim().is_empty() {
                    all_tasks
                } else {
                    search_tasks(&all_tasks, query)
                };
                let total = matched.len();
                let page: Vec<Value> = matched
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|item| to_task_summary(item, lumen_url))
                    .collect();
                Ok(json!({
                    "query": query,
                    "total": total,
                    "offset": offset,
                    "limit": limit,
                    "tasks": page
                }))
            }

            "manage_task" => {
                let raw_note_id = get_str(args, "noteId")
                    .ok_or_else(|| "Missing required parameter \"noteId\".".to_string())?;
                let action = get_str(args, "action")
                    .ok_or_else(|| "Missing required parameter \"action\".".to_string())?;
                let clean_id = normalize_note_id(raw_note_id);

                let data = self.vault.load_vault(true).await?;
                let note = data
                    .notes_by_id
                    .get(&clean_id)
                    .ok_or_else(|| format!("Note \"{clean_id}\" not found."))?;
                let file = self
                    .vault
                    .get_note_file(&clean_id)
                    .await?
                    .ok_or_else(|| format!("Note file \"{clean_id}\" not found."))?;

                let next_content = if action == "add" {
                    let task_text = get_str(args, "taskText")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| "action='add' requires taskText.".to_string())?;
                    let resolved_date = match args.get("date") {
                        None | Some(Value::Null) => None,
                        Some(Value::String(d)) => {
                            let rd = resolve_natural_date(d, None)
                                .ok_or_else(|| format!("Could not resolve date \"{d}\"."))?;
                            Some(rd)
                        }
                        _ => return Err("date must be a string or null.".to_string()),
                    };
                    let priority = args
                        .get("priority")
                        .and_then(|v| v.as_u64())
                        .map(|p| p as u8);
                    let completed = get_bool(args, "completed").unwrap_or(false);
                    let tags: Vec<String> = args
                        .get("tags")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_str().map(ToString::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    let section = get_str(args, "section");
                    let line = format_task_line(
                        task_text,
                        completed,
                        priority,
                        resolved_date.as_deref(),
                        &tags,
                    );
                    append_task_to_content(&file.content, &line, section)
                } else {
                    let task_index = get_usize(args, "taskIndex");
                    let match_query = if action == "edit" {
                        get_str(args, "matchText")
                    } else {
                        get_str(args, "matchText").or_else(|| get_str(args, "taskText"))
                    };
                    let idx = resolve_task_index(&note.tasks, task_index, match_query)?;
                    let task = &note.tasks[idx];

                    match action {
                        "toggle" => update_task_completion(&file.content, task, !task.completed),
                        "complete" => update_task_completion(&file.content, task, true),
                        "reopen" => update_task_completion(&file.content, task, false),
                        "schedule" => {
                            let resolved_date = match args.get("date") {
                                None | Some(Value::Null) => None,
                                Some(Value::String(d)) => {
                                    let rd = resolve_natural_date(d, None).ok_or_else(|| {
                                        format!("Could not resolve date \"{d}\".")
                                    })?;
                                    Some(rd)
                                }
                                _ => return Err("date must be a string or null.".to_string()),
                            };
                            schedule_task(&file.content, task, resolved_date.as_deref())
                        }
                        "prioritize" => {
                            let priority = args
                                .get("priority")
                                .and_then(|v| v.as_u64())
                                .map(|p| p as u8);
                            prioritize_task(&file.content, task, priority)
                        }
                        "edit" => {
                            let new_text = get_str(args, "taskText")
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .ok_or_else(|| "action='edit' requires taskText.".to_string())?;
                            update_task_text(&file.content, task, new_text)
                        }
                        "delete" => delete_task(&file.content, task),
                        other => return Err(format!("Unsupported task action \"{other}\".")),
                    }
                };

                let expected_sha = get_str(args, "expectedSha")
                    .map(ToString::to_string)
                    .or(Some(file.sha));
                let message = get_str(args, "commitMessage")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("Update task ({action}) in {clean_id}"));

                let result = self
                    .vault
                    .write_note_file(WriteNoteOptions {
                        id: clean_id.clone(),
                        content: next_content,
                        message,
                        expected_sha,
                        create_only: false,
                    })
                    .await?;

                Ok(json!({
                    "noteId": clean_id,
                    "action": action,
                    "path": result.path,
                    "sha": result.sha,
                    "commitSha": result.commit_sha,
                    "url": build_note_url(lumen_url, &clean_id)
                }))
            }

            "list_templates" => {
                let data = self.vault.load_vault(false).await?;
                let templates: Vec<Value> = data
                    .notes
                    .iter()
                    .filter_map(|note| {
                        let tpl = extract_template(note)?;
                        Some(json!({
                            "noteId": note.id,
                            "url": build_note_url(lumen_url, &note.id),
                            "name": tpl.name,
                            "idPattern": tpl.id,
                            "inputs": tpl.inputs.unwrap_or_default()
                        }))
                    })
                    .collect();
                Ok(json!({
                    "total": templates.len(),
                    "templates": templates
                }))
            }

            "create_note_from_template" => {
                let template_ref = get_str(args, "template")
                    .ok_or_else(|| "Missing required parameter \"template\".".to_string())?;
                let overwrite = get_bool(args, "overwrite").unwrap_or(false);
                let override_note_id = get_str(args, "noteId");
                let mut inputs = BTreeMap::new();
                if let Some(obj) = args.get("inputs").and_then(|v| v.as_object()) {
                    for (k, v) in obj {
                        if let Some(s) = v.as_str() {
                            inputs.insert(k.clone(), s.to_string());
                        }
                    }
                }

                let data = self.vault.load_vault(false).await?;
                let target_lower = template_ref.to_ascii_lowercase();
                let tpl_note = data
                    .notes
                    .iter()
                    .find(|n| {
                        extract_template(n)
                            .map(|tpl| {
                                n.id == template_ref
                                    || tpl.name.to_ascii_lowercase() == target_lower
                            })
                            .unwrap_or(false)
                    })
                    .ok_or_else(|| format!("Template \"{template_ref}\" not found."))?;

                let tpl = extract_template(tpl_note).unwrap();
                let rendered = render_template(&tpl, &inputs, None)?;
                let target_id = normalize_note_id(override_note_id.unwrap_or(&rendered.id));

                let message = get_str(args, "commitMessage")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("Create note {target_id} from template \"{}\"", tpl.name));

                let result = self
                    .vault
                    .write_note_file(WriteNoteOptions {
                        id: target_id.clone(),
                        content: rendered.content.clone(),
                        message,
                        expected_sha: None,
                        create_only: !overwrite,
                    })
                    .await?;

                Ok(json!({
                    "id": target_id,
                    "templateName": tpl.name,
                    "path": result.path,
                    "sha": result.sha,
                    "commitSha": result.commit_sha,
                    "url": build_note_url(lumen_url, &target_id),
                    "content": rendered.content
                }))
            }

            "resolve_note_embeds" => {
                let raw_id = get_str(args, "id")
                    .ok_or_else(|| "Missing required parameter \"id\".".to_string())?;
                let max_depth = get_usize(args, "maxDepth").unwrap_or(3).clamp(1, 5);
                let data = self.vault.load_vault(false).await?;
                let note_id = normalize_note_id(raw_id);
                let note = data
                    .notes_by_id
                    .get(&note_id)
                    .ok_or_else(|| format!("Note \"{note_id}\" not found."))?;
                let expanded = inline_note_embeds(
                    &note.content,
                    &|target_id| data.notes_by_id.get(target_id).map(|n| n.content.clone()),
                    max_depth,
                );
                Ok(json!({
                    "id": note.id,
                    "url": build_note_url(lumen_url, &note.id),
                    "expandedContent": expanded
                }))
            }

            "get_footnotes" => {
                let raw_note_id = get_str(args, "noteId")
                    .ok_or_else(|| "Missing required parameter \"noteId\".".to_string())?;
                let footnote_id = get_str(args, "footnoteId");
                let clean_id = normalize_note_id(raw_note_id);
                let data = self.vault.load_vault(false).await?;
                let note = data
                    .notes_by_id
                    .get(&clean_id)
                    .ok_or_else(|| format!("Note \"{clean_id}\" not found."))?;

                if let Some(fid) = footnote_id {
                    let content = get_footnote_content(&note.content, fid)
                        .ok_or_else(|| format!("Footnote \"{fid}\" not found in note \"{clean_id}\"."))?;
                    return Ok(json!({
                        "noteId": clean_id,
                        "footnoteId": fid,
                        "content": content
                    }));
                }

                Ok(json!({
                    "noteId": clean_id,
                    "footnotes": extract_footnotes(&note.content)
                }))
            }

            "list_attachments" => {
                let limit = get_usize(args, "limit").unwrap_or(100).clamp(1, 500);
                let data = self.vault.load_vault(false).await?;
                let slice: Vec<_> = data.attachments.iter().take(limit).cloned().collect();
                Ok(json!({
                    "total": data.attachments.len(),
                    "attachments": slice
                }))
            }

            "upload_attachment" => {
                let path = get_str(args, "path")
                    .ok_or_else(|| "Missing required parameter \"path\".".to_string())?;
                let content_base64 = get_str(args, "contentBase64")
                    .ok_or_else(|| "Missing required parameter \"contentBase64\".".to_string())?;
                let overwrite = get_bool(args, "overwrite").unwrap_or(false);
                let validated_path = validate_attachment_path(path, &cfg.path_prefix)?;
                let message = get_str(args, "commitMessage")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("Upload attachment {validated_path}"));

                let result = self
                    .vault
                    .upload_attachment(UploadAttachmentOptions {
                        path: path.to_string(),
                        content_base64: content_base64.to_string(),
                        message,
                        overwrite,
                    })
                    .await?;

                Ok(json!({
                    "path": result.path,
                    "sha": result.sha,
                    "commitSha": result.commit_sha
                }))
            }

            other => Err(format!("Unknown tool \"{other}\".")),
        }
    }
}
