use crate::lumen::dates::is_valid_date_string;
use crate::lumen::schema::{Task, TaskPriority};
use regex::Regex;
use std::sync::OnceLock;

pub fn get_task_date(links: &[String], text: &str) -> Option<String> {
    let date_links: Vec<&String> = links.iter().filter(|l| is_valid_date_string(l)).collect();
    if date_links.is_empty() {
        return None;
    }
    static STARTS_WITH_DATE_RE: OnceLock<Regex> = OnceLock::new();
    let re = STARTS_WITH_DATE_RE
        .get_or_init(|| Regex::new(r"^\s*\[\[\d{4}-\d{2}-\d{2}\]\]").unwrap());
    if re.is_match(text) {
        Some(date_links[0].clone())
    } else {
        Some(date_links[date_links.len() - 1].clone())
    }
}

pub fn remove_date_from_task_text(text: &str, task_date: Option<&str>) -> String {
    let Some(date) = task_date else {
        return text.to_string();
    };
    let escaped = regex::escape(date);
    let pattern = Regex::new(&format!(r"(^|\s)\[\[{escaped}\]\](\s|$)")).unwrap();
    let replaced = pattern.replace(text, |caps: &regex::Captures| {
        let before = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let after = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if !before.is_empty() && !after.is_empty() {
            " "
        } else {
            ""
        }
    });
    static MULTI_SPACE: OnceLock<Regex> = OnceLock::new();
    let ms = MULTI_SPACE.get_or_init(|| Regex::new(r"\s+").unwrap());
    ms.replace_all(&replaced, " ").trim().to_string()
}

pub fn remove_priority_from_task_text(text: &str, priority: Option<TaskPriority>) -> String {
    let Some(p) = priority else {
        return text.to_string();
    };
    let pattern = Regex::new(&format!(r"(^|\s)!!{p}(\s|$)")).unwrap();
    let replaced = pattern.replace(text, |caps: &regex::Captures| {
        let before = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let after = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if !before.is_empty() && !after.is_empty() {
            " "
        } else {
            ""
        }
    });
    static MULTI_SPACE: OnceLock<Regex> = OnceLock::new();
    let ms = MULTI_SPACE.get_or_init(|| Regex::new(r"\s+").unwrap());
    ms.replace_all(&replaced, " ").trim().to_string()
}

pub fn update_task_completion(content: &str, task: &Task, completed: bool) -> String {
    if task.completed == completed {
        return content.to_string();
    }
    let new_checkbox = if completed { "- [x]" } else { "- [ ]" };
    if task.start_offset + 5 > content.len() {
        return content.to_string();
    }
    // Preserve list marker character (-, *, +) if present, or use "- [x]" / "- [ ]" like TS
    format!(
        "{}{}{}",
        &content[..task.start_offset],
        new_checkbox,
        &content[task.start_offset + 5..]
    )
}

pub fn update_task_text(content: &str, task: &Task, text: &str) -> String {
    let checkbox_len = 5usize;
    let original_text_start = task.start_offset + checkbox_len;
    if original_text_start > content.len() {
        return content.to_string();
    }
    let newline_index = content[original_text_start..]
        .find('\n')
        .map(|i| original_text_start + i);
    let original_text_end = newline_index.unwrap_or(content.len());
    let checkbox = &content[task.start_offset..original_text_start];
    let text_with_space = if text.trim().is_empty() {
        String::new()
    } else {
        format!(" {}", text.trim())
    };
    format!(
        "{}{}{}{}",
        &content[..task.start_offset],
        checkbox,
        text_with_space,
        &content[original_text_end..]
    )
}

pub fn schedule_task(content: &str, task: &Task, date: Option<&str>) -> String {
    if task.date.as_deref() == date {
        return content.to_string();
    }
    static STARTS_WITH_DATE_RE: OnceLock<Regex> = OnceLock::new();
    let re = STARTS_WITH_DATE_RE
        .get_or_init(|| Regex::new(r"^\s*\[\[\d{4}-\d{2}-\d{2}\]\]").unwrap());
    let starts_with_date = re.is_match(&task.text);

    let new_text = if let Some(existing_date) = &task.date {
        let date_pattern = format!("[[{existing_date}]]");
        let idx = if starts_with_date {
            task.text.find(&date_pattern)
        } else {
            task.text.rfind(&date_pattern)
        };
        match (date, idx) {
            (Some(new_date), Some(i)) => {
                format!(
                    "{}[[{new_date}]]{}",
                    &task.text[..i],
                    &task.text[i + date_pattern.len()..]
                )
            }
            _ => remove_date_from_task_text(&task.text, Some(existing_date)),
        }
    } else if let Some(new_date) = date {
        format!("{} [[{new_date}]]", task.text).trim().to_string()
    } else {
        task.text.clone()
    };

    update_task_text(content, task, &new_text)
}

pub fn prioritize_task(content: &str, task: &Task, priority: Option<TaskPriority>) -> String {
    if task.priority == priority {
        return content.to_string();
    }
    let new_text = if let Some(existing_p) = task.priority {
        let pattern = format!("!!{existing_p}");
        let idx = task.text.find(&pattern);
        match (priority, idx) {
            (Some(new_p), Some(i)) => {
                format!(
                    "{}!!{new_p}{}",
                    &task.text[..i],
                    &task.text[i + pattern.len()..]
                )
            }
            _ => remove_priority_from_task_text(&task.text, Some(existing_p)),
        }
    } else if let Some(new_p) = priority {
        format!("!!{new_p} {}", task.text).trim().to_string()
    } else {
        task.text.clone()
    };

    update_task_text(content, task, &new_text)
}

pub fn delete_task(content: &str, task: &Task) -> String {
    let bytes = content.as_bytes();
    let mut line_start = task.start_offset.min(content.len());
    while line_start > 0 && bytes[line_start - 1] != b'\n' {
        line_start -= 1;
    }
    let task_line = &content[line_start..task.start_offset.min(content.len())];
    let task_indent = task_line.len() - task_line.trim_start().len();

    let mut line_end = content[task.start_offset.min(content.len())..]
        .find('\n')
        .map(|i| task.start_offset + i)
        .unwrap_or(content.len());
    if line_end < content.len() {
        line_end += 1;
    }

    while line_end < content.len() {
        let next_line_end = content[line_end..]
            .find('\n')
            .map(|i| line_end + i)
            .unwrap_or(content.len());
        let next_line = &content[line_end..next_line_end];
        if next_line.trim().is_empty() {
            line_end = next_line_end;
            if line_end < content.len() {
                line_end += 1;
            }
            continue;
        }
        let next_indent = next_line.len() - next_line.trim_start().len();
        if next_indent > task_indent {
            line_end = next_line_end;
            if line_end < content.len() {
                line_end += 1;
            }
        } else {
            break;
        }
    }

    format!("{}{}", &content[..line_start], &content[line_end..])
}

pub fn format_task_line(
    text: &str,
    completed: bool,
    priority: Option<TaskPriority>,
    date: Option<&str>,
    tags: &[String],
) -> String {
    let checkbox = if completed { "- [x]" } else { "- [ ]" };
    let mut parts: Vec<String> = vec![checkbox.to_string()];
    if let Some(p) = priority {
        parts.push(format!("!!{p}"));
    }
    parts.push(text.trim().to_string());
    if let Some(d) = date {
        if !text.contains(&format!("[[{d}]]")) {
            parts.push(format!("[[{d}]]"));
        }
    }
    for tag in tags {
        let normalized = tag.trim_start_matches('#').trim();
        if !normalized.is_empty() && !text.contains(&format!("#{normalized}")) {
            parts.push(format!("#{normalized}"));
        }
    }
    parts.join(" ")
}

pub fn append_task_to_content(content: &str, task_line: &str, section: Option<&str>) -> String {
    let normalized = content.replace("\r\n", "\n");
    let Some(section_name) = section.map(str::trim).filter(|s| !s.is_empty()) else {
        let sep = if normalized.is_empty() {
            ""
        } else if normalized.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        return format!("{normalized}{sep}{task_line}\n");
    };

    let target_heading = section_name.trim_start_matches('#').trim().to_ascii_lowercase();
    let lines: Vec<&str> = normalized.split('\n').collect();
    static HEADING_RE: OnceLock<Regex> = OnceLock::new();
    let heading_re = HEADING_RE.get_or_init(|| Regex::new(r"^(#+)\s+(.*)$").unwrap());

    let mut section_index: Option<usize> = None;
    let mut section_level = 2usize;

    for (i, line) in lines.iter().enumerate() {
        if let Some(caps) = heading_re.captures(line) {
            let heading_text = caps[2].trim().to_ascii_lowercase();
            if heading_text == target_heading {
                section_index = Some(i);
                section_level = caps[1].len();
                break;
            }
        }
    }

    let Some(sec_idx) = section_index else {
        let sep = if normalized.is_empty() {
            ""
        } else if normalized.ends_with("\n\n") {
            ""
        } else if normalized.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        let clean_heading = section_name.trim_start_matches('#').trim();
        return format!("{normalized}{sep}## {clean_heading}\n{task_line}\n");
    };

    let mut insert_index = lines.len();
    for (i, line) in lines.iter().enumerate().skip(sec_idx + 1) {
        if let Some(caps) = heading_re.captures(line) {
            if caps[1].len() <= section_level {
                insert_index = i;
                break;
            }
        }
    }

    while insert_index > sec_idx + 1 && lines[insert_index - 1].trim().is_empty() {
        insert_index -= 1;
    }

    let mut out: Vec<&str> = Vec::with_capacity(lines.len() + 1);
    out.extend_from_slice(&lines[..insert_index]);
    out.push(task_line);
    out.extend_from_slice(&lines[insert_index..]);
    out.join("\n")
}
