use crate::config::{encode_uri_component, VaultConfig};
use crate::lumen::markdown::{attach_backlinks, parse_note};
use crate::lumen::note_id::{
    file_path_to_note_id, note_id_to_file_path, validate_attachment_path,
};
use crate::lumen::schema::{Note, VaultFileEntry};
use crate::storage::{
    CachedVault, CommitChangesOptions, CommitChangesResult, DeleteNoteOptions, DeleteNoteResult,
    NoteFile, UploadAttachmentOptions, UploadAttachmentResult, VaultBackend, WriteNoteOptions,
    WriteNoteResult,
};
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use futures::stream::{self, StreamExt};
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use reqwest::{Method, Proxy, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

fn encode_github_path(path: &str) -> String {
    path.split('/')
        .map(encode_uri_component)
        .collect::<Vec<_>>()
        .join("/")
}

fn decode_base64_utf8(b64: &str) -> Result<String, String> {
    let cleaned: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = BASE64
        .decode(&cleaned)
        .map_err(|e| format!("Failed to decode base64 content: {e}"))?;
    String::from_utf8(bytes).map_err(|e| format!("Invalid UTF-8 in decoded content: {e}"))
}

fn strip_data_uri_prefix(raw: &str) -> String {
    let stripped = if raw.starts_with("data:") {
        raw.find(";base64,")
            .map(|idx| &raw[idx + ";base64,".len()..])
            .unwrap_or(raw)
    } else {
        raw
    };
    stripped.chars().filter(|c| !c.is_whitespace()).collect()
}

#[derive(Debug, Deserialize)]
struct GitRefResponse {
    object: GitShaObject,
}

#[derive(Debug, Deserialize)]
struct GitShaObject {
    sha: String,
}

#[derive(Debug, Deserialize)]
struct GitCommitResponse {
    tree: GitShaObject,
}

#[derive(Debug, Deserialize)]
struct GitTreeItem {
    path: String,
    #[serde(rename = "type")]
    item_type: String,
    sha: String,
    #[serde(default)]
    size: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct GitTreeResponse {
    tree: Vec<GitTreeItem>,
}

#[derive(Debug, Deserialize)]
struct GitBlobResponse {
    content: String,
    encoding: String,
}

#[derive(Debug, Deserialize)]
struct ContentsGetResponse {
    sha: String,
    content: Option<String>,
    encoding: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ContentsWriteResponse {
    content: ContentsShaPath,
    commit: GitShaObject,
}

#[derive(Debug, Deserialize)]
struct ContentsShaPath {
    path: String,
    sha: String,
}

#[derive(Debug, Deserialize)]
struct ContentsDeleteResponse {
    commit: GitShaObject,
}

#[derive(Debug, Deserialize)]
struct GitErrorBody {
    message: Option<String>,
}

#[derive(Debug, Serialize)]
struct TreeEntryPayload {
    path: String,
    mode: String,
    #[serde(rename = "type")]
    item_type: String,
    sha: Option<String>,
}

pub struct GitHubVaultClient {
    config: VaultConfig,
    client: reqwest::Client,
    api_base: String,
    cache: Arc<RwLock<Option<CachedVault>>>,
}

impl GitHubVaultClient {
    pub fn new(config: VaultConfig) -> Result<Self, String> {
        let mut headers = HeaderMap::new();
        let auth_val = HeaderValue::from_str(&format!("Bearer {}", config.github_token))
            .map_err(|e| format!("Invalid GitHub token header: {e}"))?;
        headers.insert(AUTHORIZATION, auth_val);
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/vnd.github+json"),
        );
        headers.insert(
            "X-GitHub-Api-Version",
            HeaderValue::from_static("2022-11-28"),
        );
        headers.insert(USER_AGENT, HeaderValue::from_static("lumen-notes-mcp/0.1.0"));

        let mut builder = reqwest::Client::builder().default_headers(headers);

        if let Some(proxy_url) = &config.upstream_proxy_url {
            let proxy = Proxy::all(proxy_url)
                .map_err(|e| format!("Invalid upstream proxy URL \"{proxy_url}\": {e}"))?;
            builder = builder.proxy(proxy);
        }

        let client = builder
            .build()
            .map_err(|e| format!("Failed to build HTTP client: {e}"))?;

        let api_base = format!(
            "https://api.github.com/repos/{}/{}",
            encode_uri_component(&config.owner),
            encode_uri_component(&config.repo)
        );

        Ok(Self {
            config,
            client,
            api_base,
            cache: Arc::new(RwLock::new(None)),
        })
    }

    async fn invalidate_cache(&self) {
        let mut guard = self.cache.write().await;
        *guard = None;
    }

    async fn gh_request<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<T, (Option<StatusCode>, String)> {
        let url = format!("{}{}", self.api_base, path);
        let mut req = self.client.request(method, &url);
        if let Some(json_body) = body {
            req = req
                .header(CONTENT_TYPE, "application/json")
                .json(&json_body);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| (None, format!("GitHub API request failed on {path}: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            let detail = serde_json::from_str::<GitErrorBody>(&text)
                .ok()
                .and_then(|b| b.message)
                .unwrap_or_else(|| {
                    if text.is_empty() {
                        status
                            .canonical_reason()
                            .unwrap_or("Unknown error")
                            .to_string()
                    } else {
                        text
                    }
                });
            return Err((
                Some(status),
                format!(
                    "GitHub API error ({}) on {path}: {detail}",
                    status.as_u16()
                ),
            ));
        }

        resp.json::<T>().await.map_err(|e| {
            (
                Some(status),
                format!("Failed to parse GitHub API JSON on {path}: {e}"),
            )
        })
    }

    async fn get_branch_ref(&self) -> Result<(String, String), String> {
        let ref_path = format!(
            "/git/ref/heads/{}",
            encode_github_path(&self.config.branch)
        );
        let git_ref: GitRefResponse = self
            .gh_request(Method::GET, &ref_path, None)
            .await
            .map_err(|(_, m)| m)?;
        let commit_sha = git_ref.object.sha;

        let commit_path = format!("/git/commits/{commit_sha}");
        let commit: GitCommitResponse = self
            .gh_request(Method::GET, &commit_path, None)
            .await
            .map_err(|(_, m)| m)?;

        Ok((commit_sha, commit.tree.sha))
    }

    async fn fetch_blob_text(&self, sha: &str) -> Result<String, String> {
        let blob: GitBlobResponse = self
            .gh_request(Method::GET, &format!("/git/blobs/{sha}"), None)
            .await
            .map_err(|(_, m)| m)?;
        if blob.encoding == "base64" {
            decode_base64_utf8(&blob.content)
        } else {
            Ok(blob.content)
        }
    }
}

#[async_trait]
impl VaultBackend for GitHubVaultClient {
    fn config(&self) -> &VaultConfig {
        &self.config
    }

    async fn load_vault(&self, force_refresh: bool) -> Result<CachedVault, String> {
        let mut cached = self.cache.read().await.clone();
        let now = Instant::now();

        if !force_refresh {
            if let Some(ref c) = cached {
                if c.expires_at > now {
                    return Ok(c.clone());
                }
            }
        }

        let (commit_sha, tree_sha) = self.get_branch_ref().await?;
        let ttl = Duration::from_millis(self.config.cache_ttl_ms);

        if !force_refresh {
            if let Some(ref mut c) = cached {
                if c.commit_sha == commit_sha {
                    c.expires_at = Instant::now() + ttl;
                    let updated = c.clone();
                    *self.cache.write().await = Some(updated.clone());
                    return Ok(updated);
                }
            }
        }

        let tree_resp: GitTreeResponse = self
            .gh_request(
                Method::GET,
                &format!("/git/trees/{tree_sha}?recursive=1"),
                None,
            )
            .await
            .map_err(|(_, m)| m)?;

        let prefix_with_slash = if self.config.path_prefix.is_empty() {
            String::new()
        } else {
            format!("{}/", self.config.path_prefix)
        };

        let mut previous_by_path_sha: HashMap<String, String> = HashMap::new();
        if let Some(ref c) = cached {
            for note in &c.notes {
                if let Ok(fp) = note_id_to_file_path(&note.id, &self.config.path_prefix) {
                    if let Some(old_sha) = c.file_shas_by_path.get(&fp) {
                        previous_by_path_sha.insert(format!("{fp}:{old_sha}"), note.content.clone());
                    }
                }
            }
        }

        let mut markdown_items: Vec<GitTreeItem> = Vec::new();
        let mut attachments: Vec<VaultFileEntry> = Vec::new();
        let mut file_shas_by_path: HashMap<String, String> = HashMap::new();

        for item in tree_resp.tree {
            if item.item_type != "blob" {
                continue;
            }
            if !prefix_with_slash.is_empty() && !item.path.starts_with(&prefix_with_slash) {
                continue;
            }
            file_shas_by_path.insert(item.path.clone(), item.sha.clone());
            if file_path_to_note_id(&item.path, &self.config.path_prefix).is_some() {
                markdown_items.push(item);
            } else {
                attachments.push(VaultFileEntry {
                    path: item.path,
                    sha: item.sha,
                    size: item.size.unwrap_or(0),
                });
            }
        }

        let prev_ref = &previous_by_path_sha;
        let prefix_ref = &self.config.path_prefix;
        let fetched: Vec<Result<Note, String>> = stream::iter(markdown_items)
            .map(|item| async move {
                let note_id = file_path_to_note_id(&item.path, prefix_ref)
                    .ok_or_else(|| format!("Invalid markdown path: {}", item.path))?;
                let cache_key = format!("{}:{}", item.path, item.sha);
                let content = if let Some(reused) = prev_ref.get(&cache_key) {
                    reused.clone()
                } else {
                    self.fetch_blob_text(&item.sha).await?
                };
                Ok(parse_note(&note_id, &content))
            })
            .buffer_unordered(12)
            .collect()
            .await;

        let mut raw_notes: Vec<Note> = Vec::with_capacity(fetched.len());
        for res in fetched {
            raw_notes.push(res?);
        }

        let mut notes = attach_backlinks(raw_notes);
        notes.sort_by(|a, b| a.id.cmp(&b.id));

        let mut notes_by_id = HashMap::with_capacity(notes.len());
        for note in &notes {
            notes_by_id.insert(note.id.clone(), note.clone());
        }

        attachments.sort_by(|a, b| a.path.cmp(&b.path));

        let entry = CachedVault {
            expires_at: Instant::now() + ttl,
            commit_sha,
            notes,
            notes_by_id,
            file_shas_by_path,
            attachments,
        };

        *self.cache.write().await = Some(entry.clone());
        Ok(entry)
    }

    async fn get_note_file(&self, id: &str) -> Result<Option<NoteFile>, String> {
        let file_path = note_id_to_file_path(id, &self.config.path_prefix)?;
        let path = format!(
            "/contents/{}?ref={}",
            encode_github_path(&file_path),
            encode_uri_component(&self.config.branch)
        );
        match self
            .gh_request::<ContentsGetResponse>(Method::GET, &path, None)
            .await
        {
            Ok(data) => {
                let raw_content = data.content.unwrap_or_default();
                let content = if data.encoding.as_deref() == Some("base64") {
                    decode_base64_utf8(&raw_content)?
                } else {
                    raw_content
                };
                Ok(Some(NoteFile {
                    id: id.to_string(),
                    path: file_path,
                    sha: data.sha,
                    content,
                }))
            }
            Err((Some(StatusCode::NOT_FOUND), _)) => Ok(None),
            Err((_, msg)) => Err(msg),
        }
    }

    async fn write_note_file(&self, options: WriteNoteOptions) -> Result<WriteNoteResult, String> {
        let file_path = note_id_to_file_path(&options.id, &self.config.path_prefix)?;
        let mut sha = options.expected_sha;

        if sha.is_none() && !options.create_only {
            if let Some(existing) = self.get_note_file(&options.id).await? {
                sha = Some(existing.sha);
            }
        }

        let mut body = serde_json::json!({
            "message": options.message,
            "content": BASE64.encode(options.content.as_bytes()),
            "branch": self.config.branch,
        });
        if let Some(s) = sha {
            body["sha"] = serde_json::Value::String(s);
        }

        let res: ContentsWriteResponse = self
            .gh_request(
                Method::PUT,
                &format!("/contents/{}", encode_github_path(&file_path)),
                Some(body),
            )
            .await
            .map_err(|(_, m)| m)?;

        self.invalidate_cache().await;
        Ok(WriteNoteResult {
            path: res.content.path,
            sha: res.content.sha,
            commit_sha: res.commit.sha,
        })
    }

    async fn delete_note_file(
        &self,
        options: DeleteNoteOptions,
    ) -> Result<DeleteNoteResult, String> {
        let file_path = note_id_to_file_path(&options.id, &self.config.path_prefix)?;
        let sha = match options.expected_sha {
            Some(s) => s,
            None => {
                let existing = self
                    .get_note_file(&options.id)
                    .await?
                    .ok_or_else(|| format!("Note \"{}\" not found.", options.id))?;
                existing.sha
            }
        };

        let body = serde_json::json!({
            "message": options.message,
            "sha": sha,
            "branch": self.config.branch,
        });

        let res: ContentsDeleteResponse = self
            .gh_request(
                Method::DELETE,
                &format!("/contents/{}", encode_github_path(&file_path)),
                Some(body),
            )
            .await
            .map_err(|(_, m)| m)?;

        self.invalidate_cache().await;
        Ok(DeleteNoteResult {
            path: file_path,
            commit_sha: res.commit.sha,
        })
    }

    async fn commit_changes(
        &self,
        options: CommitChangesOptions,
    ) -> Result<CommitChangesResult, String> {
        if options.changes.is_empty() {
            return Err("No changes to commit.".to_string());
        }

        let (parent_sha, base_tree_sha) = self.get_branch_ref().await?;

        let changed_paths: Vec<String> = options.changes.iter().map(|c| c.path.clone()).collect();

        let entries_res: Vec<Result<TreeEntryPayload, String>> = stream::iter(options.changes)
            .map(|change| async move {
                match change.content {
                    None => Ok(TreeEntryPayload {
                        path: change.path,
                        mode: "100644".to_string(),
                        item_type: "blob".to_string(),
                        sha: None,
                    }),
                    Some(text) => {
                        let blob: GitShaObject = self
                            .gh_request(
                                Method::POST,
                                "/git/blobs",
                                Some(serde_json::json!({
                                    "content": BASE64.encode(text.as_bytes()),
                                    "encoding": "base64",
                                })),
                            )
                            .await
                            .map_err(|(_, m)| m)?;
                        Ok(TreeEntryPayload {
                            path: change.path,
                            mode: "100644".to_string(),
                            item_type: "blob".to_string(),
                            sha: Some(blob.sha),
                        })
                    }
                }
            })
            .buffer_unordered(8)
            .collect()
            .await;

        let mut tree_entries = Vec::with_capacity(entries_res.len());
        for res in entries_res {
            tree_entries.push(res?);
        }

        let new_tree: GitShaObject = self
            .gh_request(
                Method::POST,
                "/git/trees",
                Some(serde_json::json!({
                    "base_tree": base_tree_sha,
                    "tree": tree_entries,
                })),
            )
            .await
            .map_err(|(_, m)| m)?;

        let new_commit: GitShaObject = self
            .gh_request(
                Method::POST,
                "/git/commits",
                Some(serde_json::json!({
                    "message": options.message,
                    "tree": new_tree.sha,
                    "parents": [parent_sha],
                })),
            )
            .await
            .map_err(|(_, m)| m)?;

        let _: serde_json::Value = self
            .gh_request(
                Method::PATCH,
                &format!("/git/refs/heads/{}", encode_github_path(&self.config.branch)),
                Some(serde_json::json!({
                    "sha": new_commit.sha,
                    "force": false,
                })),
            )
            .await
            .map_err(|(_, m)| m)?;

        self.invalidate_cache().await;
        Ok(CommitChangesResult {
            commit_sha: new_commit.sha,
            changed_paths,
        })
    }

    async fn upload_attachment(
        &self,
        options: UploadAttachmentOptions,
    ) -> Result<UploadAttachmentResult, String> {
        let safe_path = validate_attachment_path(&options.path, &self.config.path_prefix)?;
        let get_path = format!(
            "/contents/{}?ref={}",
            encode_github_path(&safe_path),
            encode_uri_component(&self.config.branch)
        );
        let existing_sha = match self
            .gh_request::<GitShaObject>(Method::GET, &get_path, None)
            .await
        {
            Ok(existing) => {
                if !options.overwrite {
                    return Err(format!(
                        "Attachment \"{safe_path}\" already exists. Pass overwrite=true to replace."
                    ));
                }
                Some(existing.sha)
            }
            Err((Some(StatusCode::NOT_FOUND), _)) => None,
            Err((_, msg)) => return Err(msg),
        };

        let mut body = serde_json::json!({
            "message": options.message,
            "content": strip_data_uri_prefix(&options.content_base64),
            "branch": self.config.branch,
        });
        if let Some(s) = existing_sha {
            body["sha"] = serde_json::Value::String(s);
        }

        let res: ContentsWriteResponse = self
            .gh_request(
                Method::PUT,
                &format!("/contents/{}", encode_github_path(&safe_path)),
                Some(body),
            )
            .await
            .map_err(|(_, m)| m)?;

        self.invalidate_cache().await;
        Ok(UploadAttachmentResult {
            path: res.content.path,
            sha: res.content.sha,
            commit_sha: res.commit.sha,
        })
    }
}
