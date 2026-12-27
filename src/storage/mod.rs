pub mod github;
pub mod memory;

use crate::config::VaultConfig;
use crate::lumen::schema::{Note, NoteId, VaultFileEntry};
use async_trait::async_trait;
use std::collections::HashMap;
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct CachedVault {
    pub expires_at: Instant,
    pub commit_sha: String,
    pub notes: Vec<Note>,
    pub notes_by_id: HashMap<NoteId, Note>,
    pub file_shas_by_path: HashMap<String, String>,
    pub attachments: Vec<VaultFileEntry>,
}

#[derive(Debug, Clone)]
pub struct NoteFile {
    pub id: NoteId,
    pub path: String,
    pub sha: String,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct FileChange {
    pub path: String,
    /// UTF-8 text content for text notes; `None` to delete the file.
    pub content: Option<String>,
}

#[derive(Debug, Clone)]
pub struct WriteNoteOptions {
    pub id: NoteId,
    pub content: String,
    pub message: String,
    pub expected_sha: Option<String>,
    pub create_only: bool,
}

#[derive(Debug, Clone)]
pub struct WriteNoteResult {
    pub path: String,
    pub sha: String,
    pub commit_sha: String,
}

#[derive(Debug, Clone)]
pub struct DeleteNoteOptions {
    pub id: NoteId,
    pub message: String,
    pub expected_sha: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DeleteNoteResult {
    pub path: String,
    pub commit_sha: String,
}

#[derive(Debug, Clone)]
pub struct CommitChangesOptions {
    pub changes: Vec<FileChange>,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct CommitChangesResult {
    pub commit_sha: String,
    pub changed_paths: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct UploadAttachmentOptions {
    pub path: String,
    pub content_base64: String,
    pub message: String,
    pub overwrite: bool,
}

#[derive(Debug, Clone)]
pub struct UploadAttachmentResult {
    pub path: String,
    pub sha: String,
    pub commit_sha: String,
}

#[async_trait]
pub trait VaultBackend: Send + Sync {
    fn config(&self) -> &VaultConfig;

    async fn load_vault(&self, force_refresh: bool) -> Result<CachedVault, String>;

    async fn get_note_file(&self, id: &str) -> Result<Option<NoteFile>, String>;

    async fn write_note_file(&self, options: WriteNoteOptions) -> Result<WriteNoteResult, String>;

    async fn delete_note_file(&self, options: DeleteNoteOptions) -> Result<DeleteNoteResult, String>;

    async fn commit_changes(
        &self,
        options: CommitChangesOptions,
    ) -> Result<CommitChangesResult, String>;

    async fn upload_attachment(
        &self,
        options: UploadAttachmentOptions,
    ) -> Result<UploadAttachmentResult, String>;
}
