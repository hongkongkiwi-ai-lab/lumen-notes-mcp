use crate::lumen::schema::Frontmatter;
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::sync::OnceLock;

pub const RESERVED_FRONTMATTER_KEYS: [&str; 5] = [
    "pinned",
    "gist_id",
    "font",
    "width",
    "updated_at",
];

pub fn frontmatter_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^---\n([\s\S]*?)\n---(?:\n|$)").expect("valid frontmatter regex"))
}

pub fn is_visible_frontmatter_entry(key: &str, value: &Value) -> bool {
    if RESERVED_FRONTMATTER_KEYS.contains(&key) {
        return false;
    }
    if let Value::Array(arr) = value {
        if arr.is_empty() {
            return false;
        }
    }
    if value.is_null() {
        return false;
    }
    true
}

pub fn get_visible_frontmatter(frontmatter: &Frontmatter) -> Frontmatter {
    let mut visible = Map::new();
    for (k, v) in frontmatter {
        if is_visible_frontmatter_entry(k, v) {
            visible.insert(k.clone(), v.clone());
        }
    }
    visible
}

pub fn has_visible_frontmatter(frontmatter: &Frontmatter) -> bool {
    frontmatter
        .iter()
        .any(|(k, v)| is_visible_frontmatter_entry(k, v))
}

fn yaml_to_json(val: serde_yaml::Value) -> Value {
    match val {
        serde_yaml::Value::Null => Value::Null,
        serde_yaml::Value::Bool(b) => Value::Bool(b),
        serde_yaml::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Number(i.into())
            } else if let Some(u) = n.as_u64() {
                Value::Number(u.into())
            } else if let Some(f) = n.as_f64() {
                serde_json::Number::from_f64(f)
                    .map(Value::Number)
                    .unwrap_or(Value::Null)
            } else {
                Value::Null
            }
        }
        serde_yaml::Value::String(s) => Value::String(s),
        serde_yaml::Value::Sequence(seq) => {
            Value::Array(seq.into_iter().map(yaml_to_json).collect())
        }
        serde_yaml::Value::Mapping(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                let key = match k {
                    serde_yaml::Value::String(s) => s,
                    other => serde_yaml::to_string(&other)
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                };
                out.insert(key, yaml_to_json(v));
            }
            Value::Object(out)
        }
        serde_yaml::Value::Tagged(tagged) => yaml_to_json(tagged.value),
    }
}

pub fn parse_frontmatter(markdown: &str) -> (Frontmatter, String) {
    let normalized = markdown.replace("\r\n", "\n");
    let Some(caps) = frontmatter_regex().captures(&normalized) else {
        return (Map::new(), normalized);
    };
    let full_match = caps.get(0).unwrap();
    let yaml_text = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    let content = normalized[full_match.end()..].to_string();

    match serde_yaml::from_str::<serde_yaml::Value>(yaml_text) {
        Ok(serde_yaml::Value::Mapping(map)) => {
            if let Value::Object(obj) = yaml_to_json(serde_yaml::Value::Mapping(map)) {
                (obj, content)
            } else {
                (Map::new(), content)
            }
        }
        _ => (Map::new(), content),
    }
}

fn serialize_yaml_key(key: &str) -> String {
    static SAFE_KEY_RE: OnceLock<Regex> = OnceLock::new();
    let re = SAFE_KEY_RE.get_or_init(|| Regex::new(r"^[a-zA-Z0-9_-]+$").unwrap());
    if re.is_match(key) {
        key.to_string()
    } else {
        serde_json::to_string(key).unwrap_or_else(|_| format!("\"{key}\""))
    }
}

fn needs_yaml_quoting(s: &str) -> bool {
    if s.is_empty() {
        return true;
    }
    if s.trim() != s {
        return true;
    }
    static SPECIAL_START_RE: OnceLock<Regex> = OnceLock::new();
    let start_re = SPECIAL_START_RE.get_or_init(|| {
        Regex::new(r##"^[\[\]{}&*!|>'"%@`,?:]|^[-?]\s|^-$|^\?$"##).unwrap()
    });
    if start_re.is_match(s) {
        return true;
    }
    if s.contains(": ") || s.ends_with(':') {
        return true;
    }
    if s.contains(" #") || s.starts_with('#') {
        return true;
    }
    if s.contains('\n') {
        return true;
    }
    let lower = s.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "true" | "false" | "null" | "~" | "yes" | "no" | "on" | "off"
    ) {
        return true;
    }
    static NUM_RE: OnceLock<Regex> = OnceLock::new();
    let num_re = NUM_RE.get_or_init(|| {
        Regex::new(r"^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$").unwrap()
    });
    if num_re.is_match(s) {
        return true;
    }
    static INF_NAN_RE: OnceLock<Regex> = OnceLock::new();
    let inf_re = INF_NAN_RE.get_or_init(|| Regex::new(r"^[+-]?(\.inf|\.nan)$").unwrap());
    if inf_re.is_match(&lower) {
        return true;
    }
    static ISO_DATE_RE: OnceLock<Regex> = OnceLock::new();
    let date_re = ISO_DATE_RE.get_or_init(|| Regex::new(r"^\d{4}-\d{2}-\d{2}").unwrap());
    if date_re.is_match(s) {
        return true;
    }
    false
}

pub fn format_yaml_value(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Array(arr) => {
            let items: Vec<String> = arr.iter().map(format_yaml_value).collect();
            format!("[{}]", items.join(", "))
        }
        Value::String(s) => {
            if needs_yaml_quoting(s) {
                serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""))
            } else {
                s.clone()
            }
        }
        Value::Object(_) => serde_json::to_string(value).unwrap_or_else(|_| "{}".to_string()),
    }
}

fn split_yaml_key_value(line: &str) -> Option<(String, String)> {
    static SPLIT_RE: OnceLock<Regex> = OnceLock::new();
    let re = SPLIT_RE.get_or_init(|| Regex::new(r"^([^:]+):(.*)$").unwrap());
    let caps = re.captures(line)?;
    let raw_key = caps.get(1)?.as_str().trim();
    let after_colon = caps.get(2)?.as_str().to_string();
    let key = if (raw_key.starts_with('"') && raw_key.ends_with('"') && raw_key.len() >= 2)
        || (raw_key.starts_with('\'') && raw_key.ends_with('\'') && raw_key.len() >= 2)
    {
        raw_key[1..raw_key.len() - 1].to_string()
    } else {
        raw_key.to_string()
    };
    Some((key, after_colon))
}

fn find_key_line_index(lines: &[String], target_key: &str) -> Option<usize> {
    lines.iter().position(|line| {
        split_yaml_key_value(line)
            .map(|(k, _)| k == target_key)
            .unwrap_or(false)
    })
}

fn is_indented(line: &str) -> bool {
    line.starts_with(' ') || line.starts_with('\t')
}

pub fn update_frontmatter_value(content: &str, properties: &Frontmatter) -> String {
    let normalized = content.replace("\r\n", "\n");
    if let Some(caps) = frontmatter_regex().captures(&normalized) {
        let full_match = caps.get(0).unwrap();
        let fm_body = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let mut fm_lines: Vec<String> = fm_body.split('\n').map(ToString::to_string).collect();

        for (key, value) in properties {
            let idx = find_key_line_index(&fm_lines, key);
            if value.is_null() {
                if let Some(i) = idx {
                    fm_lines.remove(i);
                    while i < fm_lines.len() && is_indented(&fm_lines[i]) {
                        fm_lines.remove(i);
                    }
                }
            } else {
                let formatted = format_yaml_value(value);
                if let Some(i) = idx {
                    let spacing = split_yaml_key_value(&fm_lines[i])
                        .and_then(|(_, after)| {
                            let ws_len = after.len() - after.trim_start().len();
                            if ws_len > 0 {
                                Some(after[..ws_len].to_string())
                            } else {
                                None
                            }
                        })
                        .unwrap_or_else(|| " ".to_string());
                    fm_lines[i] = format!("{}:{spacing}{formatted}", serialize_yaml_key(key));
                    while i + 1 < fm_lines.len() && is_indented(&fm_lines[i + 1]) {
                        fm_lines.remove(i + 1);
                    }
                } else {
                    fm_lines.push(format!("{}: {formatted}", serialize_yaml_key(key)));
                }
            }
        }

        let remaining_body = &normalized[full_match.end()..];
        if fm_lines.iter().all(|l| l.trim().is_empty()) {
            return remaining_body.to_string();
        }
        return format!("---\n{}\n---\n{remaining_body}", fm_lines.join("\n"));
    }

    let entries: Vec<(&String, &Value)> = properties
        .iter()
        .filter(|(_, v)| !v.is_null())
        .collect();
    if entries.is_empty() {
        return normalized;
    }
    let block = entries
        .iter()
        .map(|(k, v)| format!("{}: {}", serialize_yaml_key(k), format_yaml_value(v)))
        .collect::<Vec<_>>()
        .join("\n");
    let separator = if !normalized.is_empty() { "\n" } else { "" };
    format!("---\n{block}\n---{separator}{normalized}")
}

pub fn update_frontmatter_key(content: &str, old_key: &str, new_key: &str) -> String {
    let trimmed_new_key = new_key.trim();
    if trimmed_new_key.is_empty() || trimmed_new_key == old_key {
        return content.to_string();
    }
    let normalized = content.replace("\r\n", "\n");
    let Some(caps) = frontmatter_regex().captures(&normalized) else {
        return normalized;
    };
    let full_match = caps.get(0).unwrap();
    let fm_body = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    let mut lines: Vec<String> = fm_body.split('\n').map(ToString::to_string).collect();
    let Some(old_index) = find_key_line_index(&lines, old_key) else {
        return normalized;
    };

    let existing_keys: HashSet<String> = lines
        .iter()
        .filter_map(|l| split_yaml_key_value(l).map(|(k, _)| k))
        .collect();

    let mut final_new_key = trimmed_new_key.to_string();
    let mut suffix = 1usize;
    while existing_keys.contains(&final_new_key) && final_new_key != old_key {
        final_new_key = format!("{trimmed_new_key}{suffix}");
        suffix += 1;
    }

    if let Some((_, after_colon)) = split_yaml_key_value(&lines[old_index]) {
        lines[old_index] = format!("{}:{after_colon}", serialize_yaml_key(&final_new_key));
    }
    let remaining_body = &normalized[full_match.end()..];
    format!("---\n{}\n---\n{remaining_body}", lines.join("\n"))
}

pub fn remove_template_frontmatter(content: &str) -> String {
    let normalized = content.replace("\r\n", "\n");
    let Some(caps) = frontmatter_regex().captures(&normalized) else {
        return normalized;
    };
    let full_match = caps.get(0).unwrap();
    let fm_body = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    let lines: Vec<&str> = fm_body.split('\n').collect();
    let Some(template_start) = lines.iter().position(|line| {
        let trimmed = line.trim();
        trimmed.starts_with("template:") || trimmed.starts_with("\"template\":")
    }) else {
        return normalized;
    };

    let mut template_end = template_start + 1;
    while template_end < lines.len()
        && (lines[template_end].starts_with(' ')
            || lines[template_end].starts_with('\t')
            || lines[template_end].trim().is_empty())
    {
        template_end += 1;
    }

    let mut remaining: Vec<&str> = Vec::new();
    remaining.extend_from_slice(&lines[..template_start]);
    remaining.extend_from_slice(&lines[template_end..]);

    let body = &normalized[full_match.end()..];
    if remaining.iter().all(|l| l.trim().is_empty()) {
        return body.trim_start_matches('\n').to_string();
    }
    format!("---\n{}\n---\n{body}", remaining.join("\n"))
}
