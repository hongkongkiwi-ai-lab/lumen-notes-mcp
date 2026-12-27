use crate::lumen::dates::resolve_relative_date;
use crate::lumen::schema::{Filter, Note, Query, Sort, SortDirection, TaskWithNote};
use regex::Regex;
use serde_json::Value;
use std::cmp::Ordering;
use std::sync::OnceLock;

fn get_sort_direction(key: &str, direction: Option<&str>) -> SortDirection {
    match direction {
        Some("asc") => SortDirection::Asc,
        Some("desc") => SortDirection::Desc,
        _ => {
            if matches!(key, "tags" | "links" | "backlinks" | "updated_at") {
                SortDirection::Desc
            } else {
                SortDirection::Asc
            }
        }
    }
}

pub fn parse_query(query: &str) -> Query {
    static QUALIFIER_RE: OnceLock<Regex> = OnceLock::new();
    let re = QUALIFIER_RE
        .get_or_init(|| Regex::new(r#"(?P<exclude>-)?(?P<key>[\w-]+):(?P<value>"[^"]*"|\S+)"#).unwrap());

    let mut sorts: Vec<Sort> = Vec::new();
    let mut filters: Vec<Filter> = Vec::new();

    for caps in re.captures_iter(query) {
        let exclude = caps.name("exclude").is_some();
        let key = caps.name("key").map(|m| m.as_str()).unwrap_or("").to_string();
        let raw_value = caps.name("value").map(|m| m.as_str()).unwrap_or("");

        if key == "sort" {
            for sv in raw_value.split(',') {
                let parts: Vec<&str> = sv.split(':').collect();
                let sort_key = parts.first().copied().unwrap_or("").trim();
                let dir = parts.get(1).copied().map(str::trim);
                if !sort_key.is_empty() {
                    sorts.push(Sort {
                        key: sort_key.to_string(),
                        direction: get_sort_direction(sort_key, dir),
                    });
                }
            }
            continue;
        }

        let values: Vec<String> = if raw_value.starts_with('"')
            && raw_value.ends_with('"')
            && raw_value.len() >= 2
        {
            vec![raw_value[1..raw_value.len() - 1].to_string()]
        } else if raw_value.contains('"') {
            vec![raw_value.to_string()]
        } else {
            raw_value
                .split(',')
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .collect()
        };

        if !values.is_empty() {
            filters.push(Filter {
                key,
                values,
                exclude,
            });
        }
    }

    let fuzzy = re.replace_all(query, "").trim().to_string();
    Query {
        fuzzy,
        filters,
        sorts,
    }
}

pub fn is_in_range_num(value: f64, range: &str) -> bool {
    if let Some(rest) = range.strip_prefix(">=") {
        rest.parse::<f64>().map(|n| value >= n).unwrap_or(false)
    } else if let Some(rest) = range.strip_prefix("<=") {
        rest.parse::<f64>().map(|n| value <= n).unwrap_or(false)
    } else if let Some(rest) = range.strip_prefix('>') {
        rest.parse::<f64>().map(|n| value > n).unwrap_or(false)
    } else if let Some(rest) = range.strip_prefix('<') {
        rest.parse::<f64>().map(|n| value < n).unwrap_or(false)
    } else {
        range.parse::<f64>().map(|n| value == n).unwrap_or(false)
    }
}

pub fn is_in_range_str(value: &str, range: &str) -> bool {
    let normalized_val = resolve_relative_date(value, None);
    if let Some(rest) = range.strip_prefix(">=") {
        normalized_val >= resolve_relative_date(rest, None)
    } else if let Some(rest) = range.strip_prefix("<=") {
        normalized_val <= resolve_relative_date(rest, None)
    } else if let Some(rest) = range.strip_prefix('>') {
        normalized_val > resolve_relative_date(rest, None)
    } else if let Some(rest) = range.strip_prefix('<') {
        normalized_val < resolve_relative_date(rest, None)
    } else {
        normalized_val == resolve_relative_date(range, None)
    }
}

fn test_note_filter(filter: &Filter, note: &Note) -> bool {
    let fm = &note.frontmatter;
    let matched = match filter.key.as_str() {
        "id" => filter.values.iter().any(|v| note.id == *v),
        "title" => filter
            .values
            .iter()
            .any(|v| note.title.to_ascii_lowercase().contains(&v.to_ascii_lowercase())),
        "tag" => filter.values.iter().any(|v| note.tags.iter().any(|t| t == v)),
        "tags" => filter
            .values
            .iter()
            .any(|v| is_in_range_num(note.tags.len() as f64, v)),
        "date" => filter
            .values
            .iter()
            .any(|v| note.dates.iter().any(|d| is_in_range_str(d, v))),
        "dates" => filter
            .values
            .iter()
            .any(|v| is_in_range_num(note.dates.len() as f64, v)),
        "link" => filter
            .values
            .iter()
            .any(|v| note.links.iter().any(|l| l == v)),
        "links" => filter
            .values
            .iter()
            .any(|v| is_in_range_num(note.links.len() as f64, v)),
        "backlink" => filter
            .values
            .iter()
            .any(|v| note.backlinks.iter().any(|b| b == v)),
        "backlinks" => filter
            .values
            .iter()
            .any(|v| is_in_range_num(note.backlinks.len() as f64, v)),
        "task" => filter.values.iter().any(|v| match v.as_str() {
            "open" => note.tasks.iter().any(|t| !t.completed),
            "completed" => note.tasks.iter().any(|t| t.completed),
            other => {
                let lower = other.to_ascii_lowercase();
                note.tasks
                    .iter()
                    .any(|t| t.text.to_ascii_lowercase().contains(&lower))
            }
        }),
        "tasks" => {
            let open_count = note.tasks.iter().filter(|t| !t.completed).count() as f64;
            filter.values.iter().any(|v| is_in_range_num(open_count, v))
        }
        "type" => filter
            .values
            .iter()
            .any(|v| v == note.note_type.as_str()),
        "pinned" => {
            let pinned_str = note.pinned.to_string();
            filter
                .values
                .iter()
                .any(|v| pinned_str == v.to_ascii_lowercase())
        }
        "has" => filter.values.iter().any(|v| match v.as_str() {
            "title" => !note.title.is_empty(),
            "tag" | "tags" => !note.tags.is_empty(),
            "date" | "dates" => !note.dates.is_empty(),
            "link" | "links" => !note.links.is_empty(),
            "backlink" | "backlinks" => !note.backlinks.is_empty(),
            "task" | "tasks" => note.tasks.iter().any(|t| !t.completed),
            other => fm.get(other).map(|val| !val.is_null()).unwrap_or(false),
        }),
        "no" => filter.values.iter().any(|v| match v.as_str() {
            "title" => note.title.is_empty(),
            "tag" | "tags" => note.tags.is_empty(),
            "date" | "dates" => note.dates.is_empty(),
            "link" | "links" => note.links.is_empty(),
            "backlink" | "backlinks" => note.backlinks.is_empty(),
            "task" | "tasks" => !note.tasks.iter().any(|t| !t.completed),
            other => fm.get(other).map(|val| val.is_null()).unwrap_or(true),
        }),
        other => filter.values.iter().any(|v| {
            let Some(prop) = fm.get(other) else {
                return false;
            };
            if prop.is_null() {
                return false;
            }
            match prop {
                Value::Number(n) => n.as_f64().map(|f| is_in_range_num(f, v)).unwrap_or(false),
                Value::Bool(b) => b.to_string().eq_ignore_ascii_case(v),
                Value::String(s) => s.to_ascii_lowercase().contains(&v.to_ascii_lowercase()),
                other_val => other_val
                    .to_string()
                    .to_ascii_lowercase()
                    .contains(&v.to_ascii_lowercase()),
            }
        }),
    };

    if filter.exclude {
        !matched
    } else {
        matched
    }
}

pub fn filter_notes(notes: &[Note], filters: &[Filter]) -> Vec<Note> {
    if filters.is_empty() {
        return notes.to_vec();
    }
    notes
        .iter()
        .filter(|note| filters.iter().all(|f| test_note_filter(f, note)))
        .cloned()
        .collect()
}

fn compare_strings_ci(a: &str, b: &str) -> Ordering {
    a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase())
}

pub fn sort_notes(notes: &[Note], sorts: &[Sort]) -> Vec<Note> {
    let mut out = notes.to_vec();
    if sorts.is_empty() {
        return out;
    }
    out.sort_by(|a, b| {
        for sort in sorts {
            let cmp = match sort.key.as_str() {
                "id" => compare_strings_ci(&a.id, &b.id),
                "title" => compare_strings_ci(&a.display_name, &b.display_name),
                "tags" => a.tags.len().cmp(&b.tags.len()),
                "links" => a.links.len().cmp(&b.links.len()),
                "backlinks" => a.backlinks.len().cmp(&b.backlinks.len()),
                "tasks" => {
                    let a_open = a.tasks.iter().filter(|t| !t.completed).count();
                    let b_open = b.tasks.iter().filter(|t| !t.completed).count();
                    a_open.cmp(&b_open)
                }
                "updated_at" => a.updated_at.unwrap_or(0).cmp(&b.updated_at.unwrap_or(0)),
                other => {
                    let a_val = a.frontmatter.get(other).filter(|v| !v.is_null());
                    let b_val = b.frontmatter.get(other).filter(|v| !v.is_null());
                    match (a_val, b_val) {
                        (None, None) => Ordering::Equal,
                        (None, Some(_)) => Ordering::Greater,
                        (Some(_), None) => Ordering::Less,
                        (Some(Value::Number(an)), Some(Value::Number(bn))) => an
                            .as_f64()
                            .unwrap_or(0.0)
                            .partial_cmp(&bn.as_f64().unwrap_or(0.0))
                            .unwrap_or(Ordering::Equal),
                        (Some(av), Some(bv)) => {
                            let as_str = av
                                .as_str()
                                .map(ToString::to_string)
                                .unwrap_or_else(|| av.to_string());
                            let bs_str = bv
                                .as_str()
                                .map(ToString::to_string)
                                .unwrap_or_else(|| bv.to_string());
                            compare_strings_ci(&as_str, &bs_str)
                        }
                    }
                }
            };
            if cmp != Ordering::Equal {
                return match sort.direction {
                    SortDirection::Asc => cmp,
                    SortDirection::Desc => cmp.reverse(),
                };
            }
        }
        Ordering::Equal
    });
    out
}

/// Simple fuzzy score (higher is better; None means no match)
fn fuzzy_score(query: &str, candidates: &[&str]) -> Option<f64> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Some(1.0);
    }
    let tokens: Vec<&str> = q.split_whitespace().collect();
    let mut best: Option<f64> = None;

    for (idx, candidate) in candidates.iter().enumerate() {
        let c = candidate.to_ascii_lowercase();
        if c.is_empty() {
            continue;
        }
        let weight = 1.0 - (idx as f64 * 0.05).min(0.3);
        if c == q {
            best = Some(best.map_or(1.0 * weight, |b| b.max(1.0 * weight)));
            continue;
        }
        if c.contains(&q) {
            let score = (0.85 + 0.1 * (q.len() as f64 / c.len().max(1) as f64)) * weight;
            best = Some(best.map_or(score, |b| b.max(score)));
            continue;
        }
        // All tokens present
        if tokens.len() > 1 && tokens.iter().all(|tok| c.contains(tok)) {
            let score = 0.75 * weight;
            best = Some(best.map_or(score, |b| b.max(score)));
            continue;
        }
        // Subsequence match
        let mut q_chars = q.chars().peekable();
        let mut matched = 0usize;
        for ch in c.chars() {
            if let Some(&qc) = q_chars.peek() {
                if ch == qc {
                    q_chars.next();
                    matched += 1;
                }
            }
        }
        if q_chars.peek().is_none() && matched == q.chars().count() {
            let ratio = matched as f64 / c.chars().count().max(1) as f64;
            let score = (0.4 + 0.3 * ratio) * weight;
            if score >= 0.4 {
                best = Some(best.map_or(score, |b| b.max(score)));
            }
        }
    }
    best
}

pub fn search_notes(notes: &[Note], query_string: &str) -> Vec<Note> {
    let query = parse_query(query_string);
    let mut results = filter_notes(notes, &query.filters);

    if !query.fuzzy.is_empty() {
        let mut scored: Vec<(f64, Note)> = results
            .into_iter()
            .filter_map(|note| {
                let alias_str = note.alias.as_deref().unwrap_or("");
                let tags_str = note.tags.join(" ");
                let score = fuzzy_score(
                    &query.fuzzy,
                    &[&note.display_name, &note.id, alias_str, &tags_str, &note.content],
                )?;
                Some((score, note))
            })
            .collect();
        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(Ordering::Equal));
        results = scored.into_iter().map(|(_, n)| n).collect();
    }

    if !query.sorts.is_empty() {
        results = sort_notes(&results, &query.sorts);
    }

    results
}

fn test_task_filter(filter: &Filter, item: &TaskWithNote) -> bool {
    let task = &item.task;
    let matched = match filter.key.as_str() {
        "completed" => {
            let s = task.completed.to_string();
            filter.values.iter().any(|v| v == &s)
        }
        "priority" => filter.values.iter().any(|v| {
            task.priority
                .map(|p| is_in_range_num(p as f64, v))
                .unwrap_or(false)
        }),
        "date" => filter.values.iter().any(|v| {
            task.date
                .as_deref()
                .map(|d| is_in_range_str(d, v))
                .unwrap_or(false)
        }),
        "tag" => filter
            .values
            .iter()
            .any(|v| task.tags.iter().any(|t| t == v)),
        "tags" => filter
            .values
            .iter()
            .any(|v| is_in_range_num(task.tags.len() as f64, v)),
        "link" => filter
            .values
            .iter()
            .any(|v| task.links.iter().any(|l| l == v)),
        "links" => filter
            .values
            .iter()
            .any(|v| is_in_range_num(task.links.len() as f64, v)),
        "note" => filter.values.iter().any(|v| v == &item.note_id),
        "type" => filter
            .values
            .iter()
            .any(|v| v == item.note_type.as_str()),
        "has" => filter.values.iter().any(|v| match v.as_str() {
            "date" => task.date.is_some(),
            "priority" => task.priority.is_some(),
            "tag" | "tags" => !task.tags.is_empty(),
            "link" | "links" => !task.links.is_empty(),
            _ => false,
        }),
        "no" => filter.values.iter().any(|v| match v.as_str() {
            "date" => task.date.is_none(),
            "priority" => task.priority.is_none(),
            "tag" | "tags" => task.tags.is_empty(),
            "link" | "links" => task.links.is_empty(),
            _ => false,
        }),
        _ => false,
    };

    if filter.exclude {
        !matched
    } else {
        matched
    }
}

pub fn filter_tasks(tasks: &[TaskWithNote], filters: &[Filter]) -> Vec<TaskWithNote> {
    if filters.is_empty() {
        return tasks.to_vec();
    }
    tasks
        .iter()
        .filter(|t| filters.iter().all(|f| test_task_filter(f, t)))
        .cloned()
        .collect()
}

pub fn sort_tasks(tasks: &[TaskWithNote], sorts: &[Sort]) -> Vec<TaskWithNote> {
    let mut out = tasks.to_vec();
    if sorts.is_empty() {
        return out;
    }
    out.sort_by(|a, b| {
        for sort in sorts {
            let cmp = match sort.key.as_str() {
                "completed" => (a.task.completed as u8).cmp(&(b.task.completed as u8)),
                "date" => match (&a.task.date, &b.task.date) {
                    (None, None) => Ordering::Equal,
                    (None, Some(_)) => Ordering::Greater,
                    (Some(_), None) => Ordering::Less,
                    (Some(ad), Some(bd)) => ad.cmp(bd),
                },
                "priority" => match (a.task.priority, b.task.priority) {
                    (None, None) => Ordering::Equal,
                    (None, Some(_)) => Ordering::Greater,
                    (Some(_), None) => Ordering::Less,
                    (Some(ap), Some(bp)) => ap.cmp(&bp),
                },
                "note" => compare_strings_ci(&a.note_display_name, &b.note_display_name),
                "text" => compare_strings_ci(&a.task.text, &b.task.text),
                _ => Ordering::Equal,
            };
            if cmp != Ordering::Equal {
                return match sort.direction {
                    SortDirection::Asc => cmp,
                    SortDirection::Desc => cmp.reverse(),
                };
            }
        }
        Ordering::Equal
    });
    out
}

pub fn search_tasks(tasks: &[TaskWithNote], query_string: &str) -> Vec<TaskWithNote> {
    let query = parse_query(query_string);
    let mut results = filter_tasks(tasks, &query.filters);

    if !query.fuzzy.is_empty() {
        let mut scored: Vec<(f64, TaskWithNote)> = results
            .into_iter()
            .filter_map(|item| {
                let tags_str = item.task.tags.join(" ");
                let score = fuzzy_score(
                    &query.fuzzy,
                    &[&item.task.text, &item.note_display_name, &tags_str],
                )?;
                Some((score, item))
            })
            .collect();
        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(Ordering::Equal));
        results = scored.into_iter().map(|(_, t)| t).collect();
    }

    if !query.sorts.is_empty() {
        results = sort_tasks(&results, &query.sorts);
    }

    results
}
