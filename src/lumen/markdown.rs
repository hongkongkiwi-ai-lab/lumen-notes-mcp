use crate::lumen::dates::{
    format_date, format_week, get_next_birthday, is_valid_date_string, is_valid_unix_timestamp,
    is_valid_week_string, parse_timestamp_ms, to_date_string,
};
use crate::lumen::frontmatter::{frontmatter_regex, parse_frontmatter};
use crate::lumen::schema::{FootnoteEntry, Note, NoteId, NoteType, Task, TaskPriority};
use crate::lumen::tasks::get_task_date;
use chrono::NaiveDate;
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;

pub fn remove_leading_emoji(s: &str) -> String {
    let mut chars = s.chars().peekable();
    // Skip leading whitespace
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else {
            break;
        }
    }
    // Skip leading emoji/pictographic characters + variation selectors + ZWJ
    let mut skipped_emoji = false;
    while let Some(&c) = chars.peek() {
        if is_emoji_char(c) || c == '\u{FE0F}' || c == '\u{200D}' {
            chars.next();
            skipped_emoji = true;
        } else {
            break;
        }
    }
    if skipped_emoji {
        chars.collect::<String>().trim().to_string()
    } else {
        s.trim().to_string()
    }
}

fn is_emoji_char(c: char) -> bool {
    let cp = c as u32;
    matches!(
        cp,
        0x1F300..=0x1FAFF
            | 0x2600..=0x27BF
            | 0x2300..=0x23FF
            | 0x2B50..=0x2B55
            | 0x203C
            | 0x2049
            | 0x2139
            | 0x2194..=0x2199
            | 0x21A9..=0x21AA
            | 0x2934..=0x2935
            | 0x25AA..=0x25AB
            | 0x25B6
            | 0x25C0
            | 0x25FB..=0x25FE
            | 0x3030
            | 0x303D
            | 0x3297
            | 0x3299
    )
}

pub fn expand_tag_hierarchy(raw_tag: &str) -> Vec<String> {
    let parts: Vec<&str> = raw_tag.split('/').filter(|p| !p.is_empty()).collect();
    let mut result = Vec::with_capacity(parts.len());
    for i in 0..parts.len() {
        result.push(parts[..=i].join("/"));
    }
    result
}

fn is_tag_alpha_char(c: char) -> bool {
    let cp = c as u32;
    c.is_ascii_alphabetic()
        || (0x00C0..=0x00D6).contains(&cp)
        || (0x00D8..=0x00F6).contains(&cp)
        || (0x00F8..=0x024F).contains(&cp)
        || (0x0370..=0x03FF).contains(&cp)
        || (0x0400..=0x04FF).contains(&cp)
        || (0x0530..=0x058F).contains(&cp)
        || (0x0590..=0x05FF).contains(&cp)
        || (0x0600..=0x06FF).contains(&cp)
        || (0x0900..=0x097F).contains(&cp)
        || (0x4E00..=0x9FFF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
}

fn is_tag_name_char(c: char) -> bool {
    is_tag_alpha_char(c) || c.is_ascii_digit() || c == '_' || c == '-' || c == '/'
}

fn is_tag_prev_char(prev: Option<char>) -> bool {
    match prev {
        None => true,
        Some(c) => matches!(c, ' ' | '\t' | '\n' | '\r' | '(' | '[' | ',' | ';'),
    }
}

fn is_wikilink_id_char(c: char) -> bool {
    !matches!(c, ']' | '|' | '\n' | '\r' | '[')
}

#[derive(Debug, Clone)]
pub struct InlineWikilink {
    pub is_embed: bool,
    pub id: String,
    pub text: Option<String>,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Default)]
struct InlineScanResult {
    wikilinks: Vec<InlineWikilink>,
    tags: Vec<String>,
    priorities: Vec<TaskPriority>,
}

fn scan_inline(text: &str) -> InlineScanResult {
    let mut out = InlineScanResult::default();
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut in_code_ticks: Option<usize> = None;

    while i < len {
        // Handle inline code spans (`...` or ``...``)
        if bytes[i] == b'`' {
            let start = i;
            while i < len && bytes[i] == b'`' {
                i += 1;
            }
            let tick_count = i - start;
            match in_code_ticks {
                None => in_code_ticks = Some(tick_count),
                Some(n) if n == tick_count => in_code_ticks = None,
                Some(_) => {}
            }
            continue;
        }
        if in_code_ticks.is_some() {
            i += 1;
            continue;
        }

        // Embed ![[...]] or Wikilink [[...]]
        if (bytes[i] == b'!' && i + 2 < len && bytes[i + 1] == b'[' && bytes[i + 2] == b'[')
            || (bytes[i] == b'[' && i + 1 < len && bytes[i + 1] == b'[')
        {
            let is_embed = bytes[i] == b'!';
            let start = i;
            let content_start = if is_embed { i + 3 } else { i + 2 };
            if let Some(close_rel) = text[content_start..].find("]]") {
                let inner = &text[content_start..content_start + close_rel];
                if !inner.contains('\n') && !inner.contains('\r') && !inner.contains('[') {
                    let (id_part, text_part) = match inner.find('|') {
                        Some(sep) => (&inner[..sep], Some(&inner[sep + 1..])),
                        None => (inner, None),
                    };
                    if !id_part.is_empty() && id_part.chars().all(is_wikilink_id_char) {
                        let end = content_start + close_rel + 2;
                        out.wikilinks.push(InlineWikilink {
                            is_embed,
                            id: id_part.to_string(),
                            text: text_part
                                .filter(|t| !t.is_empty())
                                .map(ToString::to_string),
                            start,
                            end,
                        });
                        i = end;
                        continue;
                    }
                }
            }
        }

        // Priority !!1 / !!2 / !!3
        if bytes[i] == b'!' && i + 2 < len && bytes[i + 1] == b'!' {
            let digit = bytes[i + 2];
            if matches!(digit, b'1' | b'2' | b'3') {
                let after_ok = if i + 3 >= len {
                    true
                } else {
                    matches!(bytes[i + 3], b' ' | b'\t' | b'\n' | b'\r')
                };
                if after_ok {
                    out.priorities.push(digit - b'0');
                    i += 3;
                    continue;
                }
            }
        }

        // Tag #name
        if bytes[i] == b'#' {
            let prev = if i == 0 {
                None
            } else {
                text[..i].chars().next_back()
            };
            if is_tag_prev_char(prev) {
                let rest = &text[i + 1..];
                let mut chars = rest.char_indices();
                if let Some((_, first_c)) = chars.next() {
                    if is_tag_alpha_char(first_c) {
                        let mut end_rel = first_c.len_utf8();
                        for (idx, c) in chars {
                            if is_tag_name_char(c) {
                                end_rel = idx + c.len_utf8();
                            } else {
                                break;
                            }
                        }
                        let tag_name = &rest[..end_rel];
                        out.tags.push(tag_name.to_string());
                        i = i + 1 + end_rel;
                        continue;
                    }
                }
            }
        }

        let ch_len = text[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        i += ch_len;
    }

    out
}

fn is_valid_template_frontmatter(fm: &serde_json::Map<String, Value>) -> Option<String> {
    let tpl = fm.get("template")?.as_object()?;
    let name = tpl.get("name")?.as_str()?;
    if let Some(inputs) = tpl.get("inputs") {
        let obj = inputs.as_object()?;
        for (_, v) in obj {
            let input_obj = v.as_object()?;
            if input_obj.get("type").and_then(|t| t.as_str()) != Some("string") {
                return None;
            }
        }
    }
    Some(name.to_string())
}

fn strip_markdown_to_plain_text(content: &str) -> String {
    static LINK_RE: OnceLock<Regex> = OnceLock::new();
    let link_re = LINK_RE.get_or_init(|| Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").unwrap());
    static WIKI_RE: OnceLock<Regex> = OnceLock::new();
    let wiki_re = WIKI_RE.get_or_init(|| Regex::new(r"!?\[\[([^\]|]+)(?:\|([^\]]+))?\]\]").unwrap());
    static FORMATTING_RE: OnceLock<Regex> = OnceLock::new();
    let fmt_re = FORMATTING_RE.get_or_init(|| Regex::new(r"[*_`~#>]+").unwrap());

    let s = wiki_re.replace_all(content, |caps: &regex::Captures| {
        caps.get(2)
            .or_else(|| caps.get(1))
            .map(|m| m.as_str())
            .unwrap_or("")
            .to_string()
    });
    let s = link_re.replace_all(&s, "$1");
    let s = fmt_re.replace_all(&s, " ");
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn parse_note(id: &str, content: &str) -> Note {
    let normalized_content = content.replace("\r\n", "\n");
    let (frontmatter, content_without_fm) = parse_frontmatter(&normalized_content);
    let frontmatter_length = normalized_content.len() - content_without_fm.len();

    let mut title = String::new();
    let mut url: Option<String> = None;
    let mut dates: BTreeSet<String> = BTreeSet::new();
    let mut tags: BTreeSet<String> = BTreeSet::new();
    let mut links: BTreeSet<String> = BTreeSet::new();
    let mut tasks: Vec<Task> = Vec::new();

    static ATX_HEADING_RE: OnceLock<Regex> = OnceLock::new();
    let heading_re = ATX_HEADING_RE.get_or_init(|| Regex::new(r"^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$").unwrap());
    static SINGLE_LINK_RE: OnceLock<Regex> = OnceLock::new();
    let single_link_re = SINGLE_LINK_RE.get_or_init(|| Regex::new(r"^\[([^\]]+)\]\(([^)]+)\)$").unwrap());
    static TASK_LINE_RE: OnceLock<Regex> = OnceLock::new();
    let task_re = TASK_LINE_RE.get_or_init(|| Regex::new(r"^(\s*)([-*+])\s+\[([ xX])\](?:\s+(.*))?$").unwrap());
    static FENCE_RE: OnceLock<Regex> = OnceLock::new();
    let fence_re = FENCE_RE.get_or_init(|| Regex::new(r"^\s{0,3}(`{3,}|~{3,})").unwrap());

    let mut in_fence: Option<(char, usize)> = None;
    let mut offset_in_body = 0usize;

    for line in content_without_fm.split('\n') {
        let line_len = line.len();

        if let Some(caps) = fence_re.captures(line) {
            let marker = caps.get(1).unwrap().as_str();
            let ch = marker.chars().next().unwrap();
            let count = marker.len();
            match in_fence {
                None => in_fence = Some((ch, count)),
                Some((open_ch, open_count)) if open_ch == ch && count >= open_count => {
                    in_fence = None;
                }
                _ => {}
            }
            offset_in_body += line_len + 1;
            continue;
        }

        if in_fence.is_some() {
            offset_in_body += line_len + 1;
            continue;
        }

        // Heading detection (first heading sets title)
        if title.is_empty() {
            if let Some(caps) = heading_re.captures(line) {
                let raw_heading = caps.get(2).map(|m| m.as_str()).unwrap_or("").trim();
                if let Some(link_caps) = single_link_re.captures(raw_heading) {
                    title = link_caps[1].trim().to_string();
                    url = Some(link_caps[2].trim().to_string());
                } else {
                    title = strip_markdown_to_plain_text(raw_heading);
                }
            }
        }

        // Inline scan for links, embeds, tags
        let scanned = scan_inline(line);
        for wl in &scanned.wikilinks {
            links.insert(wl.id.clone());
            if is_valid_date_string(&wl.id) {
                dates.insert(wl.id.clone());
            }
        }
        for raw_tag in &scanned.tags {
            for expanded in expand_tag_hierarchy(raw_tag) {
                tags.insert(expanded);
            }
        }

        // Task list item detection
        if let Some(caps) = task_re.captures(line) {
            let indent_len = caps.get(1).map(|m| m.as_str().len()).unwrap_or(0);
            let check_char = caps.get(3).map(|m| m.as_str()).unwrap_or(" ");
            let completed = check_char == "x" || check_char == "X";
            let task_text = caps.get(4).map(|m| m.as_str()).unwrap_or("").trim().to_string();

            let task_scan = scan_inline(&task_text);
            let mut task_links_set = BTreeSet::new();
            for wl in &task_scan.wikilinks {
                task_links_set.insert(wl.id.clone());
            }
            let task_links: Vec<String> = task_links_set.into_iter().collect();

            let mut task_tags_set = BTreeSet::new();
            for raw_tag in &task_scan.tags {
                for expanded in expand_tag_hierarchy(raw_tag) {
                    task_tags_set.insert(expanded);
                }
            }
            let task_tags: Vec<String> = task_tags_set.into_iter().collect();

            let task_date = get_task_date(&task_links, &task_text);
            let task_priority = task_scan.priorities.first().copied();
            let start_offset = frontmatter_length + offset_in_body + indent_len;

            tasks.push(Task {
                completed,
                text: task_text,
                links: task_links,
                tags: task_tags,
                date: task_date,
                priority: task_priority,
                start_offset,
            });
        }

        offset_in_body += line_len + 1;
    }

    // Extract dates and tags from frontmatter
    for (key, value) in &frontmatter {
        if key == "updated_at" {
            continue;
        }
        if let Some(s) = value.as_str() {
            if is_valid_date_string(s) {
                dates.insert(s.to_string());
            }
        }
    }

    if let Some(bday_str) = frontmatter.get("birthday").and_then(|v| v.as_str()) {
        if is_valid_date_string(bday_str) {
            if let Ok(d) = NaiveDate::parse_from_str(bday_str, "%Y-%m-%d") {
                dates.insert(to_date_string(get_next_birthday(d, None)));
            }
        }
    }

    static FM_TAG_RE: OnceLock<Regex> = OnceLock::new();
    let fm_tag_re = FM_TAG_RE.get_or_init(|| Regex::new(r"^[\p{L}\p{N}_\-/]+$").unwrap());
    if let Some(arr) = frontmatter.get("tags").and_then(|v| v.as_array()) {
        let all_valid = arr
            .iter()
            .all(|v| v.as_str().map(|s| fm_tag_re.is_match(s)).unwrap_or(false));
        if all_valid {
            for v in arr {
                if let Some(raw_tag) = v.as_str() {
                    for expanded in expand_tag_hierarchy(raw_tag) {
                        tags.insert(expanded);
                    }
                }
            }
        }
    }

    // Determine note type and display name
    let (note_type, display_name) = if is_valid_date_string(id) {
        let dn = if !title.is_empty() {
            remove_leading_emoji(&title)
        } else {
            format_date(id, false, false)
        };
        (NoteType::Daily, dn)
    } else if is_valid_week_string(id) {
        let dn = if !title.is_empty() {
            remove_leading_emoji(&title)
        } else {
            format_week(id).unwrap_or_else(|_| id.to_string())
        };
        (NoteType::Weekly, dn)
    } else if let Some(tpl_name) = is_valid_template_frontmatter(&frontmatter) {
        (NoteType::Template, tpl_name)
    } else {
        let dn = if !title.is_empty() {
            remove_leading_emoji(&title)
        } else if is_valid_unix_timestamp(id) {
            id.to_string()
        } else {
            let plain = strip_markdown_to_plain_text(&content_without_fm);
            let words: Vec<&str> = plain.split_whitespace().collect();
            if !words.is_empty() {
                let preview = words.iter().take(8).copied().collect::<Vec<_>>().join(" ");
                if words.len() > 8 {
                    format!("{preview}...")
                } else {
                    preview
                }
            } else {
                "Empty note".to_string()
            }
        };
        (NoteType::Note, dn)
    };

    let updated_at = frontmatter.get("updated_at").and_then(|v| match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => parse_timestamp_ms(s),
        _ => None,
    });

    let alias = frontmatter
        .get("alias")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);
    let pinned = frontmatter
        .get("pinned")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    Note {
        id: id.to_string(),
        content: normalized_content,
        frontmatter,
        note_type,
        title,
        display_name,
        alias,
        url,
        pinned,
        updated_at,
        dates: dates.into_iter().collect(),
        tags: tags.into_iter().collect(),
        links: links.into_iter().collect(),
        tasks,
        backlinks: Vec::new(),
    }
}

pub fn attach_backlinks(mut notes: Vec<Note>) -> Vec<Note> {
    let mut backlink_map: HashMap<NoteId, BTreeSet<NoteId>> = HashMap::new();
    for note in &notes {
        for target_id in &note.links {
            backlink_map
                .entry(target_id.clone())
                .or_default()
                .insert(note.id.clone());
        }
    }
    for note in &mut notes {
        if let Some(set) = backlink_map.remove(&note.id) {
            note.backlinks = set.into_iter().collect();
        } else {
            note.backlinks = Vec::new();
        }
    }
    notes
}

pub fn strip_wikilinks(content: &str) -> String {
    let scanned = scan_inline(content);
    let mut result = content.to_string();
    for wl in scanned.wikilinks.iter().rev() {
        if wl.is_embed {
            continue;
        }
        let replacement = if let Some(t) = &wl.text {
            t.clone()
        } else if is_valid_date_string(&wl.id) {
            format_date(&wl.id, false, true)
        } else if is_valid_week_string(&wl.id) {
            format_week(&wl.id).unwrap_or_else(|_| wl.id.clone())
        } else {
            wl.id.clone()
        };
        result.replace_range(wl.start..wl.end, &replacement);
    }
    result
}

pub fn update_wikilinks(file_content: &str, old_id: &str, new_id: &str) -> String {
    if old_id.is_empty() || old_id == new_id {
        return file_content.to_string();
    }
    static WIKILINK_RE: OnceLock<Regex> = OnceLock::new();
    let re = WIKILINK_RE.get_or_init(|| Regex::new(r"(!?)\[\[([^\]|]+)(\|[^\]]+)?\]\]").unwrap());
    re.replace_all(file_content, |caps: &regex::Captures| {
        let prefix = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let id = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        let label = caps.get(3).map(|m| m.as_str()).unwrap_or("");
        if id != old_id {
            caps.get(0).unwrap().as_str().to_string()
        } else {
            format!("{prefix}[[{new_id}{label}]]")
        }
    })
    .into_owned()
}

pub fn update_tag(file_content: &str, old_name: &str, new_name: Option<&str>) -> String {
    let escaped = regex::escape(old_name);
    // Replace inline #oldName (and nested #oldName/child) outside word characters
    let inline_re =
        Regex::new(&format!(r"(^|[^\p{{L}}\p{{N}}_\-/])#{escaped}(/[\p{{L}}\p{{N}}_\-/]+)?\b"))
            .unwrap();

    let updated_content = inline_re
        .replace_all(file_content, |caps: &regex::Captures| {
            let prefix = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let suffix = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            match new_name {
                None => prefix.to_string(),
                Some(nn) => format!("{prefix}#{nn}{suffix}"),
            }
        })
        .into_owned();

    // Replace in frontmatter inline tags array: tags: [a, b, c]
    if let Some(fm_caps) = frontmatter_regex().captures(&updated_content) {
        let full_match = fm_caps.get(0).unwrap();
        let fm_block = fm_caps.get(1).map(|m| m.as_str()).unwrap_or("");
        static INLINE_TAGS_RE: OnceLock<Regex> = OnceLock::new();
        let inline_tags_re =
            INLINE_TAGS_RE.get_or_init(|| Regex::new(r"(?m)^(tags:\s*\[)([^\]]*)(\])").unwrap());

        if let Some(tag_caps) = inline_tags_re.captures(fm_block) {
            let list_str = tag_caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let mut seen = HashSet::new();
            let mut unique_tags: Vec<String> = Vec::new();

            for raw in list_str.split(',') {
                let t = raw.trim().trim_matches(|c| c == '"' || c == '\'');
                if t.is_empty() {
                    continue;
                }
                let mapped: Option<String> = if t == old_name {
                    new_name.map(ToString::to_string)
                } else if let Some(rest) = t.strip_prefix(&format!("{old_name}/")) {
                    new_name.map(|nn| format!("{nn}/{rest}"))
                } else {
                    Some(t.to_string())
                };
                if let Some(tag) = mapped {
                    if seen.insert(tag.clone()) {
                        unique_tags.push(tag);
                    }
                }
            }

            let prefix = tag_caps.get(1).unwrap().as_str();
            let suffix = tag_caps.get(3).unwrap().as_str();
            let replacement = format!("{prefix}{}{suffix}", unique_tags.join(", "));
            let updated_fm = inline_tags_re.replace(fm_block, replacement.as_str());
            return format!(
                "---\n{updated_fm}\n---\n{}",
                &updated_content[full_match.end()..]
            );
        }
    }

    updated_content
}

fn footnote_def_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[ ]{0,3}\[\^([^\]]+)\]:[ \t]*(.*)$").unwrap())
}

fn normalize_footnote_id(id: &str) -> String {
    id.trim()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

pub fn get_footnote_content(markdown: &str, id: &str) -> Option<String> {
    let target_id = normalize_footnote_id(id);
    let normalized = markdown.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let re = footnote_def_regex();

    for i in 0..lines.len() {
        let Some(caps) = re.captures(lines[i]) else {
            continue;
        };
        if normalize_footnote_id(&caps[1]) != target_id {
            continue;
        }
        let mut result = vec![caps[2].to_string()];
        for line in &lines[i + 1..] {
            if let Some(rest) = line.strip_prefix("    ") {
                result.push(rest.to_string());
            } else if let Some(rest) = line.strip_prefix('\t') {
                result.push(rest.to_string());
            } else if line.trim().is_empty() {
                result.push(String::new());
            } else {
                break;
            }
        }
        let joined = result.join("\n").trim().to_string();
        return if joined.is_empty() {
            None
        } else {
            Some(joined)
        };
    }
    None
}

pub fn extract_footnotes(markdown: &str) -> Vec<FootnoteEntry> {
    let normalized = markdown.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let re = footnote_def_regex();
    let mut footnotes = Vec::new();

    for i in 0..lines.len() {
        let Some(caps) = re.captures(lines[i]) else {
            continue;
        };
        let def_id = caps[1].to_string();
        let mut result = vec![caps[2].to_string()];
        for line in &lines[i + 1..] {
            if let Some(rest) = line.strip_prefix("    ") {
                result.push(rest.to_string());
            } else if let Some(rest) = line.strip_prefix('\t') {
                result.push(rest.to_string());
            } else if line.trim().is_empty() {
                result.push(String::new());
            } else {
                break;
            }
        }
        footnotes.push(FootnoteEntry {
            id: def_id,
            content: result.join("\n").trim().to_string(),
        });
    }
    footnotes
}

fn content_to_blockquote(content: &str, line_prefix: &str) -> String {
    if content.is_empty() {
        return String::new();
    }
    content
        .split('\n')
        .map(|line| format!("{line_prefix}{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn inline_note_embeds<F>(content: &str, lookup_note: &F, max_depth: usize) -> String
where
    F: Fn(&str) -> Option<String>,
{
    let mut visited = HashSet::new();
    inline_note_embeds_recursive(content, lookup_note, 0, max_depth, &mut visited)
}

fn inline_note_embeds_recursive<F>(
    content: &str,
    lookup_note: &F,
    current_depth: usize,
    max_depth: usize,
    visited: &mut HashSet<String>,
) -> String
where
    F: Fn(&str) -> Option<String>,
{
    if current_depth >= max_depth {
        return content.to_string();
    }

    let scanned = scan_inline(content);
    let embeds: Vec<&InlineWikilink> = scanned.wikilinks.iter().filter(|w| w.is_embed).collect();
    if embeds.is_empty() {
        return content.to_string();
    }

    static QUOTE_RE: OnceLock<Regex> = OnceLock::new();
    let quote_re = QUOTE_RE.get_or_init(|| Regex::new(r"^(\s*(?:>\s*)*)").unwrap());
    static LIST_MARKER_RE: OnceLock<Regex> = OnceLock::new();
    let list_re = LIST_MARKER_RE.get_or_init(|| Regex::new(r"^(\s*(?:[-*+]|\d+\.)\s+)").unwrap());

    let mut replacements: Vec<(usize, usize, String)> = Vec::new();

    for embed in embeds {
        if visited.contains(&embed.id) {
            continue;
        }
        let Some(embedded_raw) = lookup_note(&embed.id) else {
            continue;
        };

        let start_offset = embed.start;
        let end_offset = embed.end;
        let line_start = content[..start_offset]
            .rfind('\n')
            .map(|i| i + 1)
            .unwrap_or(0);
        let line_end = content[end_offset..]
            .find('\n')
            .map(|i| end_offset + i)
            .unwrap_or(content.len());

        let line = &content[line_start..line_end];
        let quote_prefix = quote_re
            .captures(line)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str())
            .unwrap_or("");
        let line_after_quote = &line[quote_prefix.len()..];
        let line_prefix_after_quote =
            &content[line_start + quote_prefix.len()..start_offset.max(line_start + quote_prefix.len())];
        let list_marker_len = list_re
            .captures(line_after_quote)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().len())
            .unwrap_or(0);
        let has_list_marker_before =
            list_marker_len > 0 && line_prefix_after_quote.len() >= list_marker_len;

        let indent_prefix = if has_list_marker_before {
            " ".repeat(list_marker_len)
        } else {
            String::new()
        };
        let prefix_after_structure = if has_list_marker_before {
            &line_prefix_after_quote[list_marker_len..]
        } else {
            line_prefix_after_quote
        };
        let has_content_before = prefix_after_structure.chars().any(|c| !c.is_whitespace());
        let line_suffix = &content[end_offset..line_end];
        let has_content_after = line_suffix.chars().any(|c| !c.is_whitespace());

        let context_prefix = format!("{quote_prefix}{indent_prefix}");
        let continuation_prefix = if has_content_after {
            context_prefix.clone()
        } else {
            String::new()
        };

        let mut next_visited = visited.clone();
        next_visited.insert(embed.id.clone());

        let (_, embedded_body) = parse_frontmatter(&embedded_raw);
        let processed = inline_note_embeds_recursive(
            embedded_body.trim(),
            lookup_note,
            current_depth + 1,
            max_depth,
            &mut next_visited,
        );
        let blockquote_content = content_to_blockquote(&processed, &format!("{context_prefix}> "));

        let break_before = if has_content_before { "\n\n" } else { "" };
        let break_after = if has_content_after { "\n\n" } else { "" };
        let replacement_text =
            format!("{break_before}{blockquote_content}{break_after}{continuation_prefix}");

        let mut replacement_start = start_offset;
        if has_content_before {
            let bytes = content.as_bytes();
            while replacement_start > line_start
                && matches!(bytes[replacement_start - 1], b' ' | b'\t')
            {
                replacement_start -= 1;
            }
        }
        let mut replacement_end = end_offset;
        if has_content_after && !line_suffix.trim_start().starts_with('\n') {
            let ws_len = line_suffix.len() - line_suffix.trim_start_matches([' ', '\t']).len();
            replacement_end += ws_len;
        }

        replacements.push((replacement_start, replacement_end, replacement_text));
    }

    replacements.sort_by(|a, b| b.0.cmp(&a.0));
    let mut result = content.to_string();
    for (start, end, text) in replacements {
        result.replace_range(start..end, &text);
    }
    result
}
