use crate::lumen::dates::{to_date_string, today_utc};
use crate::lumen::frontmatter::remove_template_frontmatter;
use crate::lumen::schema::{Note, Template, TemplateInput};
use chrono::NaiveDate;
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn extract_template(note: &Note) -> Option<Template> {
    let tpl_val = note.frontmatter.get("template")?;
    let obj = tpl_val.as_object()?;
    let name = obj.get("name")?.as_str()?.to_string();
    let id = obj.get("id").and_then(|v| v.as_str()).map(ToString::to_string);

    let inputs = if let Some(inputs_obj) = obj.get("inputs").and_then(|v| v.as_object()) {
        let mut map = BTreeMap::new();
        for (k, v) in inputs_obj {
            let input_obj = v.as_object()?;
            let input_type = input_obj.get("type")?.as_str()?;
            if input_type != "string" {
                return None;
            }
            map.insert(
                k.clone(),
                TemplateInput {
                    name: input_obj
                        .get("name")
                        .and_then(|x| x.as_str())
                        .map(ToString::to_string),
                    input_type: "string".to_string(),
                    required: input_obj.get("required").and_then(|x| x.as_bool()),
                    default: input_obj
                        .get("default")
                        .and_then(|x| x.as_str())
                        .map(ToString::to_string),
                    description: input_obj
                        .get("description")
                        .and_then(|x| x.as_str())
                        .map(ToString::to_string),
                },
            );
        }
        Some(map)
    } else {
        None
    };

    let body = remove_template_frontmatter(&note.content);
    Some(Template {
        name,
        id,
        inputs,
        body,
    })
}

fn is_truthy(val: &Value) -> bool {
    match val {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0 && !f.is_nan()).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn eval_simple_expr(expr: &str, context: &Map<String, Value>) -> Value {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return Value::String(String::new());
    }

    // Handle fallback: a || b
    if trimmed.contains("||") {
        let parts: Vec<&str> = trimmed.split("||").collect();
        for part in parts {
            let val = eval_simple_expr(part, context);
            if is_truthy(&val) {
                return val;
            }
        }
        return Value::String(String::new());
    }

    // Handle negation: !var
    if let Some(rest) = trimmed.strip_prefix('!') {
        let val = eval_simple_expr(rest, context);
        return Value::Bool(!is_truthy(&val));
    }

    // String literal
    if (trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2)
        || (trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2)
    {
        return Value::String(trimmed[1..trimmed.len() - 1].to_string());
    }

    // Boolean / null / number literals
    if trimmed == "true" {
        return Value::Bool(true);
    }
    if trimmed == "false" {
        return Value::Bool(false);
    }
    if trimmed == "null" || trimmed == "undefined" {
        return Value::Null;
    }
    static NUM_RE: OnceLock<Regex> = OnceLock::new();
    let num_re = NUM_RE.get_or_init(|| Regex::new(r"^-?\d+(\.\d+)?$").unwrap());
    if num_re.is_match(trimmed) {
        if let Ok(i) = trimmed.parse::<i64>() {
            return Value::Number(i.into());
        }
        if let Ok(f) = trimmed.parse::<f64>() {
            if let Some(n) = serde_json::Number::from_f64(f) {
                return Value::Number(n);
            }
        }
    }

    // Dotted variable lookup
    let mut parts = trimmed.split('.');
    let first = parts.next().unwrap_or("");
    let mut current = match context.get(first) {
        Some(v) => v,
        None => return Value::Null,
    };
    for part in parts {
        match current.as_object() {
            Some(obj) => match obj.get(part) {
                Some(v) => current = v,
                None => return Value::Null,
            },
            None => return Value::Null,
        }
    }
    current.clone()
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn value_to_display_string(val: &Value) -> String {
    match val {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub fn render_template_string(template_str: &str, context: &Map<String, Value>) -> String {
    // Process simple <% if (expr) { %> ... <% } else { %> ... <% } %> blocks
    static IF_BLOCK_RE: OnceLock<Regex> = OnceLock::new();
    let if_re = IF_BLOCK_RE.get_or_init(|| {
        Regex::new(
            r"(?s)<%\s*if\s*\(([^)]+)\)\s*\{\s*%>\n?([\s\S]*?)(?:<%\s*\}\s*else\s*\{\s*%>\n?([\s\S]*?))?<%\s*\}\s*%>\n?",
        )
        .unwrap()
    });

    let step1 = if_re.replace_all(template_str, |caps: &regex::Captures| {
        let cond = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let truthy_branch = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        let falsy_branch = caps.get(3).map(|m| m.as_str()).unwrap_or("");
        let val = eval_simple_expr(cond, context);
        if is_truthy(&val) {
            truthy_branch.to_string()
        } else {
            falsy_branch.to_string()
        }
    });

    // Replace <%- expr %> and <%= expr %>
    static OUTPUT_TAG_RE: OnceLock<Regex> = OnceLock::new();
    let out_re = OUTPUT_TAG_RE.get_or_init(|| Regex::new(r"(?s)<%([=-])\s*([\s\S]*?)\s*%>").unwrap());

    let step2 = out_re.replace_all(&step1, |caps: &regex::Captures| {
        let mode = caps.get(1).map(|m| m.as_str()).unwrap_or("=");
        let expr = caps.get(2).map(|m| m.as_str()).unwrap_or("").trim();
        if expr == "cursor" {
            return String::new();
        }
        let val = eval_simple_expr(expr, context);
        if val.is_null() {
            return String::new();
        }
        let str_val = value_to_display_string(&val);
        if mode == "-" {
            str_val
        } else {
            escape_html(&str_val)
        }
    });

    // Strip any remaining standalone comment/whitespace control tags
    static COMMENT_TAG_RE: OnceLock<Regex> = OnceLock::new();
    let comment_re = COMMENT_TAG_RE.get_or_init(|| Regex::new(r"(?s)<%#[\s\S]*?%>").unwrap());
    comment_re.replace_all(&step2, "").into_owned()
}

pub struct RenderedTemplate {
    pub id: String,
    pub content: String,
}

pub fn render_template(
    template: &Template,
    inputs: &BTreeMap<String, String>,
    reference_date: Option<NaiveDate>,
) -> Result<RenderedTemplate, String> {
    let today = reference_date.unwrap_or_else(today_utc);
    let today_str = to_date_string(today);
    let mut context = Map::new();
    context.insert("date".to_string(), Value::String(today_str.clone()));
    context.insert("date_saved".to_string(), Value::String(today_str));
    context.insert("cursor".to_string(), Value::String(String::new()));

    if let Some(tpl_inputs) = &template.inputs {
        for (key, spec) in tpl_inputs {
            if let Some(provided) = inputs.get(key) {
                context.insert(key.clone(), Value::String(provided.clone()));
            } else if let Some(default_val) = &spec.default {
                context.insert(key.clone(), Value::String(default_val.clone()));
            } else if spec.required == Some(true) {
                return Err(format!(
                    "Missing required template input \"{key}\" for template \"{}\".",
                    template.name
                ));
            } else {
                context.insert(key.clone(), Value::String(String::new()));
            }
        }
    }

    for (key, value) in inputs {
        context
            .entry(key.clone())
            .or_insert_with(|| Value::String(value.clone()));
    }

    let fallback_id = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .to_string()
    };

    let raw_id = if let Some(id_tpl) = &template.id {
        let rendered = render_template_string(id_tpl, &context).trim().to_string();
        if rendered.is_empty() {
            fallback_id()
        } else {
            rendered
        }
    } else {
        fallback_id()
    };

    let content = render_template_string(&template.body, &context);
    Ok(RenderedTemplate {
        id: raw_id,
        content,
    })
}
