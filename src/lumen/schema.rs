use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub type NoteId = String;
pub type Frontmatter = Map<String, Value>;
pub type TaskPriority = u8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoteType {
    Note,
    Daily,
    Weekly,
    Template,
}

impl NoteType {
    pub fn as_str(&self) -> &'static str {
        match self {
            NoteType::Note => "note",
            NoteType::Daily => "daily",
            NoteType::Weekly => "weekly",
            NoteType::Template => "template",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub completed: bool,
    pub text: String,
    pub links: Vec<NoteId>,
    pub tags: Vec<String>,
    pub date: Option<String>,
    pub priority: Option<TaskPriority>,
    pub start_offset: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: NoteId,
    pub content: String,
    pub frontmatter: Frontmatter,
    #[serde(rename = "type")]
    pub note_type: NoteType,
    pub title: String,
    pub display_name: String,
    pub alias: Option<String>,
    pub url: Option<String>,
    pub pinned: bool,
    pub updated_at: Option<i64>,
    pub dates: Vec<String>,
    pub tags: Vec<String>,
    pub links: Vec<NoteId>,
    pub tasks: Vec<Task>,
    pub backlinks: Vec<NoteId>,
}

#[derive(Debug, Clone)]
pub struct TaskWithNote {
    pub task: Task,
    pub note_id: NoteId,
    pub note_type: NoteType,
    pub note_display_name: String,
    pub task_index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateInput {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub input_type: String,
    #[serde(default)]
    pub required: Option<bool>,
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Template {
    pub name: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub inputs: Option<BTreeMap<String, TemplateInput>>,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub key: String,
    pub values: Vec<String>,
    pub exclude: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sort {
    pub key: String,
    pub direction: SortDirection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Asc,
    Desc,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub fuzzy: String,
    pub filters: Vec<Filter>,
    pub sorts: Vec<Sort>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSummary {
    pub id: NoteId,
    pub display_name: String,
    pub title: String,
    #[serde(rename = "type")]
    pub note_type: NoteType,
    pub alias: Option<String>,
    pub pinned: bool,
    pub updated_at: Option<i64>,
    pub tags: Vec<String>,
    pub dates: Vec<String>,
    pub links_count: usize,
    pub backlinks_count: usize,
    pub tasks_count: usize,
    pub open_tasks_count: usize,
    pub frontmatter: Frontmatter,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotesByType {
    pub note: usize,
    pub daily: usize,
    pub weekly: usize,
    pub template: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultStats {
    pub total_notes: usize,
    pub notes_by_type: NotesByType,
    pub pinned_notes: usize,
    pub total_tasks: usize,
    pub open_tasks: usize,
    pub completed_tasks: usize,
    pub total_tags: usize,
    pub total_links: usize,
    pub broken_links: usize,
    pub orphan_notes: usize,
    pub attachment_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FootnoteEntry {
    pub id: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultFileEntry {
    pub path: String,
    pub sha: String,
    pub size: u64,
}
