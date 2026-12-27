use crate::config::VaultConfig;
use crate::lumen::markdown::{attach_backlinks, parse_note};
use crate::lumen::note_id::{
    file_path_to_note_id, note_id_to_file_path, validate_attachment_path,
};
use crate::lumen::schema::VaultFileEntry;
use crate::storage::{
    CachedVault, CommitChangesOptions, CommitChangesResult, DeleteNoteOptions, DeleteNoteResult,
    NoteFile, UploadAttachmentOptions, UploadAttachmentResult, VaultBackend, WriteNoteOptions,
    WriteNoteResult,
};
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

#[derive(Debug, Clone)]
struct MemoryFile {
    content: Vec<u8>,
    sha: String,
}

#[derive(Debug)]
struct MemoryState {
    files: HashMap<String, MemoryFile>,
    commit_sha: String,
    counter: u64,
}

pub struct InMemoryVaultClient {
    config: VaultConfig,
    state: Arc<RwLock<MemoryState>>,
}

impl InMemoryVaultClient {
    pub fn new(config: VaultConfig, initial_files: HashMap<String, String>) -> Self {
        let mut files = HashMap::new();
        let mut counter = 1u64;
        for (path, content) in initial_files {
            counter += 1;
            files.insert(
                path,
                MemoryFile {
                    content: content.into_bytes(),
                    sha: format!("sha-{counter}"),
                },
            );
        }
        Self {
            config,
            state: Arc::new(RwLock::new(MemoryState {
                files,
                commit_sha: "commit-1".to_string(),
                counter,
            })),
        }
    }

    pub async fn get_raw_file(&self, path: &str) -> Option<String> {
        let guard = self.state.read().await;
        guard
            .files
            .get(path)
            .and_then(|f| String::from_utf8(f.content.clone()).ok())
    }

    pub async fn has_file(&self, path: &str) -> bool {
        self.state.read().await.files.contains_key(path)
    }
}

#[async_trait]
impl VaultBackend for InMemoryVaultClient {
    fn config(&self) -> &VaultConfig {
        &self.config
    }

    async fn load_vault(&self, _force_refresh: bool) -> Result<CachedVault, String> {
        let guard = self.state.read().await;
        let prefix_with_slash = if self.config.path_prefix.is_empty() {
            String::new()
        } else {
            format!("{}/", self.config.path_prefix)
        };

        let mut raw_notes = Vec::new();
        let mut attachments = Vec::new();
        let mut file_shas_by_path = HashMap::new();

        for (path, file) in &guard.files {
            if !prefix_with_slash.is_empty() && !path.starts_with(&prefix_with_slash) {
                continue;
            }
            file_shas_by_path.insert(path.clone(), file.sha.clone());
            if let Some(note_id) = file_path_to_note_id(path, &self.config.path_prefix) {
                let text = String::from_utf8_lossy(&file.content);
                raw_notes.push(parse_note(&note_id, &text));
            } else {
                attachments.push(VaultFileEntry {
                    path: path.clone(),
                    sha: file.sha.clone(),
                    size: file.content.len() as u64,
                });
            }
        }

        let mut notes = attach_backlinks(raw_notes);
        notes.sort_by(|a, b| a.id.cmp(&b.id));

        let mut notes_by_id = HashMap::with_capacity(notes.len());
        for note in &notes {
            notes_by_id.insert(note.id.clone(), note.clone());
        }

        attachments.sort_by(|a, b| a.path.cmp(&b.path));

        Ok(CachedVault {
            expires_at: Instant::now() + Duration::from_millis(self.config.cache_ttl_ms),
            commit_sha: guard.commit_sha.clone(),
            notes,
            notes_by_id,
            file_shas_by_path,
            attachments,
        })
    }

    async fn get_note_file(&self, id: &str) -> Result<Option<NoteFile>, String> {
        let file_path = note_id_to_file_path(id, &self.config.path_prefix)?;
        let guard = self.state.read().await;
        Ok(guard.files.get(&file_path).map(|f| NoteFile {
            id: id.to_string(),
            path: file_path,
            sha: f.sha.clone(),
            content: String::from_utf8_lossy(&f.content).into_owned(),
        }))
    }

    async fn write_note_file(&self, options: WriteNoteOptions) -> Result<WriteNoteResult, String> {
        let file_path = note_id_to_file_path(&options.id, &self.config.path_prefix)?;
        let mut guard = self.state.write().await;
        if options.create_only && guard.files.contains_key(&file_path) {
            return Err(format!("Note \"{}\" already exists.", options.id));
        }
        if let Some(expected) = &options.expected_sha {
            if let Some(existing) = guard.files.get(&file_path) {
                if &existing.sha != expected {
                    return Err(format!(
                        "SHA mismatch for \"{file_path}\": expected {expected}, found {}",
                        existing.sha
                    ));
                }
            }
        }
        guard.counter += 1;
        let sha = format!("sha-{}", guard.counter);
        guard.counter += 1;
        let commit_sha = format!("commit-{}", guard.counter);
        guard.commit_sha = commit_sha.clone();
        guard.files.insert(
            file_path.clone(),
            MemoryFile {
                content: options.content.into_bytes(),
                sha: sha.clone(),
            },
        );
        Ok(WriteNoteResult {
            path: file_path,
            sha,
            commit_sha,
        })
    }

    async fn delete_note_file(
        &self,
        options: DeleteNoteOptions,
    ) -> Result<DeleteNoteResult, String> {
        let file_path = note_id_to_file_path(&options.id, &self.config.path_prefix)?;
        let mut guard = self.state.write().await;
        let existing = guard
            .files
            .get(&file_path)
            .ok_or_else(|| format!("Note \"{}\" not found.", options.id))?;
        if let Some(expected) = &options.expected_sha {
            if &existing.sha != expected {
                return Err(format!("SHA mismatch for \"{file_path}\"."));
            }
        }
        guard.files.remove(&file_path);
        guard.counter += 1;
        let commit_sha = format!("commit-{}", guard.counter);
        guard.commit_sha = commit_sha.clone();
        Ok(DeleteNoteResult {
            path: file_path,
            commit_sha,
        })
    }

    async fn commit_changes(
        &self,
        options: CommitChangesOptions,
    ) -> Result<CommitChangesResult, String> {
        if options.changes.is_empty() {
            return Err("No changes to commit.".to_string());
        }
        let mut guard = self.state.write().await;
        let mut changed_paths = Vec::with_capacity(options.changes.len());
        for change in options.changes {
            changed_paths.push(change.path.clone());
            match change.content {
                None => {
                    guard.files.remove(&change.path);
                }
                Some(text) => {
                    guard.counter += 1;
                    let sha = format!("sha-{}", guard.counter);
                    guard.files.insert(
                        change.path,
                        MemoryFile {
                            content: text.into_bytes(),
                            sha,
                        },
                    );
                }
            }
        }
        guard.counter += 1;
        let commit_sha = format!("commit-{}", guard.counter);
        guard.commit_sha = commit_sha.clone();
        Ok(CommitChangesResult {
            commit_sha,
            changed_paths,
        })
    }

    async fn upload_attachment(
        &self,
        options: UploadAttachmentOptions,
    ) -> Result<UploadAttachmentResult, String> {
        let safe_path = validate_attachment_path(&options.path, &self.config.path_prefix)?;
        let mut guard = self.state.write().await;
        if guard.files.contains_key(&safe_path) && !options.overwrite {
            return Err(format!(
                "Attachment \"{safe_path}\" already exists. Pass overwrite=true to replace."
            ));
        }
        let raw = if options.content_base64.starts_with("data:") {
            options
                .content_base64
                .find(";base64,")
                .map(|i| &options.content_base64[i + ";base64,".len()..])
                .unwrap_or(&options.content_base64)
        } else {
            &options.content_base64
        };
        let cleaned: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
        let bytes = BASE64
            .decode(&cleaned)
            .map_err(|e| format!("Invalid base64 attachment content: {e}"))?;

        guard.counter += 1;
        let sha = format!("sha-{}", guard.counter);
        guard.counter += 1;
        let commit_sha = format!("commit-{}", guard.counter);
        guard.commit_sha = commit_sha.clone();
        guard.files.insert(
            safe_path.clone(),
            MemoryFile {
                content: bytes,
                sha: sha.clone(),
            },
        );
        Ok(UploadAttachmentResult {
            path: safe_path,
            sha,
            commit_sha,
        })
    }
}
