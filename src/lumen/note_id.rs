use regex::Regex;
use std::collections::BTreeSet;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

fn note_id_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[\p{L}\p{N}_\-./]+$").expect("valid note id regex"))
}

pub fn is_valid_note_id(id: &str) -> bool {
    if id.is_empty() {
        return false;
    }
    if id.starts_with('/') || id.ends_with('/') {
        return false;
    }
    if id.contains("//") {
        return false;
    }
    if id.contains('\\') {
        return false;
    }
    if id.split('/').any(|seg| seg == "." || seg == "..") {
        return false;
    }
    note_id_regex().is_match(id)
}

pub fn get_invalid_note_id_characters(id: &str) -> Vec<String> {
    if id.is_empty() {
        return Vec::new();
    }
    let mut invalid = BTreeSet::new();
    let re = note_id_regex();
    let mut buf = [0u8; 4];
    for ch in id.chars() {
        let s = ch.encode_utf8(&mut buf);
        if !re.is_match(s) {
            invalid.insert(s.to_string());
        }
    }
    invalid.into_iter().collect()
}

pub fn normalize_note_id(id: &str) -> String {
    let trimmed = id.trim();
    if trimmed.len() >= 3 && trimmed[trimmed.len() - 3..].eq_ignore_ascii_case(".md") {
        trimmed[..trimmed.len() - 3].to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn note_id_to_file_path(id: &str, path_prefix: &str) -> Result<String, String> {
    let normalized = normalize_note_id(id);
    if !is_valid_note_id(&normalized) {
        let invalid_chars = get_invalid_note_id_characters(&normalized);
        let detail = if invalid_chars.is_empty() {
            "Must not start/end with '/', contain '//' or '..'.".to_string()
        } else {
            format!("Invalid characters: {}", invalid_chars.join(", "))
        };
        return Err(format!("Invalid note ID \"{id}\". {detail}"));
    }
    let clean_prefix = path_prefix.trim().trim_matches('/');
    if clean_prefix.is_empty() {
        Ok(format!("{normalized}.md"))
    } else {
        Ok(format!("{clean_prefix}/{normalized}.md"))
    }
}

pub fn file_path_to_note_id(file_path: &str, path_prefix: &str) -> Option<String> {
    let clean_prefix = path_prefix.trim().trim_matches('/');
    let mut relative = file_path;
    if !clean_prefix.is_empty() {
        let prefix_with_slash = format!("{clean_prefix}/");
        if !file_path.starts_with(&prefix_with_slash) {
            return None;
        }
        relative = &file_path[prefix_with_slash.len()..];
    }
    if relative.len() < 3 || !relative[relative.len() - 3..].eq_ignore_ascii_case(".md") {
        return None;
    }
    Some(relative[..relative.len() - 3].to_string())
}

pub fn validate_attachment_path(path: &str, path_prefix: &str) -> Result<String, String> {
    let trimmed = path.trim().trim_matches('/');
    if trimmed.is_empty()
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains("//")
    {
        return Err(format!("Invalid attachment path \"{path}\"."));
    }
    let clean_prefix = path_prefix.trim().trim_matches('/');
    if clean_prefix.is_empty() {
        Ok(trimmed.to_string())
    } else {
        Ok(format!("{clean_prefix}/{trimmed}"))
    }
}

pub fn generate_note_id() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    secs.to_string()
}
