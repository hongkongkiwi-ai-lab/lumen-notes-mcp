use chrono::NaiveDate;
use lumen_notes_mcp::config::{build_note_url, normalize_lumen_url, parse_repo_slug};
use lumen_notes_mcp::lumen::dates::{
    format_date_with_reference, resolve_natural_date, resolve_natural_week,
};
use lumen_notes_mcp::lumen::frontmatter::{
    get_visible_frontmatter, update_frontmatter_key, update_frontmatter_value,
};
use lumen_notes_mcp::lumen::markdown::{
    attach_backlinks, extract_footnotes, inline_note_embeds, parse_note, update_tag,
    update_wikilinks,
};
use lumen_notes_mcp::lumen::note_id::{
    file_path_to_note_id, is_valid_note_id, note_id_to_file_path, validate_attachment_path,
};
use lumen_notes_mcp::lumen::schema::TaskWithNote;
use lumen_notes_mcp::lumen::search::{search_notes, search_tasks};
use lumen_notes_mcp::lumen::tasks::{
    append_task_to_content, delete_task, prioritize_task, schedule_task, update_task_completion,
};
use lumen_notes_mcp::lumen::templates::{extract_template, render_template};
use serde_json::{json, Map};
use std::collections::{BTreeMap, HashMap};

#[test]
fn config_url_and_repo_slug_helpers() {
    assert_eq!(
        build_note_url(Some("https://notes.example.com"), "my-note").as_deref(),
        Some("https://notes.example.com/notes/my-note")
    );
    assert_eq!(
        build_note_url(Some("https://notes.example.com"), "projects/q4 plan").as_deref(),
        Some("https://notes.example.com/notes/projects/q4%20plan")
    );
    assert_eq!(build_note_url(None, "my-note"), None);

    assert_eq!(
        normalize_lumen_url(Some("https://notes.example.com///")).as_deref(),
        Some("https://notes.example.com")
    );
    assert_eq!(normalize_lumen_url(None), None);

    assert_eq!(
        parse_repo_slug("https://github.com/owner/repo.git/").unwrap(),
        ("owner".to_string(), "repo".to_string())
    );
    assert_eq!(
        parse_repo_slug("owner/repo").unwrap(),
        ("owner".to_string(), "repo".to_string())
    );
    assert!(parse_repo_slug("invalid-slug").is_err());
}

#[test]
fn note_id_validation_and_paths() {
    assert!(is_valid_note_id("projects/roadmap-2026"));
    assert!(!is_valid_note_id("/leading"));
    assert!(!is_valid_note_id("trailing/"));
    assert!(!is_valid_note_id("a//b"));
    assert!(!is_valid_note_id("a/../b"));
    assert!(!is_valid_note_id("bad id with spaces"));

    assert_eq!(
        note_id_to_file_path("projects/roadmap.md", "vault/").unwrap(),
        "vault/projects/roadmap.md"
    );
    assert_eq!(
        file_path_to_note_id("vault/projects/roadmap.md", "vault").as_deref(),
        Some("projects/roadmap")
    );
    assert_eq!(
        validate_attachment_path("assets/img.png", "vault").unwrap(),
        "vault/assets/img.png"
    );
    assert!(validate_attachment_path("../escape.png", "").is_err());
}

#[test]
fn parses_frontmatter_tags_links_tasks_dates_and_backlinks() {
    let a = parse_note(
        "alpha",
        "---\npinned: true\ntags: [work/mcp, dev]\nisbn: \"12345\"\n---\n# Alpha Note\nSee [[beta|Beta]] on [[2026-12-24]] #inline/sub.\n- [ ] Ship worker !!1 [[2026-12-24]] #urgent\n[^fn1]: Footnote detail",
    );
    let b = parse_note("beta", "# Beta Note\nBack to [[alpha]].");
    let with_backlinks = attach_backlinks(vec![a, b]);
    let alpha = with_backlinks.iter().find(|n| n.id == "alpha").unwrap();
    let beta = with_backlinks.iter().find(|n| n.id == "beta").unwrap();

    assert!(alpha.pinned);
    assert_eq!(alpha.title, "Alpha Note");
    assert!(alpha.tags.contains(&"work".to_string()));
    assert!(alpha.tags.contains(&"work/mcp".to_string()));
    assert!(alpha.tags.contains(&"inline/sub".to_string()));
    assert!(alpha.dates.contains(&"2026-12-24".to_string()));
    assert_eq!(alpha.tasks.len(), 1);
    assert_eq!(alpha.tasks[0].priority, Some(1));
    assert_eq!(alpha.tasks[0].date.as_deref(), Some("2026-12-24"));
    assert_eq!(beta.backlinks, vec!["alpha".to_string()]);
    assert!(!get_visible_frontmatter(&alpha.frontmatter).contains_key("pinned"));

    let footnotes = extract_footnotes(&alpha.content);
    assert_eq!(footnotes.len(), 1);
    assert_eq!(footnotes[0].id, "fn1");
    assert_eq!(footnotes[0].content, "Footnote detail");
}

#[test]
fn updates_and_renames_frontmatter_keys_preserving_formatting() {
    let raw = "---\nauthor: Alice\nread: false\n---\nBody text";
    let mut props = Map::new();
    props.insert("read".to_string(), json!(true));
    props.insert("rating".to_string(), json!(5));
    props.insert("author".to_string(), json!(null));

    let updated = update_frontmatter_value(raw, &props);
    assert!(updated.contains("read: true"));
    assert!(updated.contains("rating: 5"));
    assert!(!updated.contains("author:"));

    let renamed = update_frontmatter_key(&updated, "rating", "score");
    assert!(renamed.contains("score: 5"));
}

#[test]
fn rewrites_wikilinks_embeds_and_tags() {
    let content = "---\ntags: [work/old, keep]\n---\nLink [[old-id]], alias [[old-id|Label]], embed ![[old-id]] #work/old";
    let relinked = update_wikilinks(content, "old-id", "new-id");
    assert!(relinked.contains("[[new-id]]"));
    assert!(relinked.contains("[[new-id|Label]]"));
    assert!(relinked.contains("![[new-id]]"));

    let retagged = update_tag(&relinked, "work/old", Some("work/new"));
    assert!(retagged.contains("work/new"));
    assert!(!retagged.contains("work/old"));
}

#[test]
fn expands_embeds_recursively_without_infinite_loops() {
    let mut notes = HashMap::new();
    notes.insert("root".to_string(), "Intro\n![[child]]".to_string());
    notes.insert("child".to_string(), "Child body\n![[root]]".to_string());

    let expanded = inline_note_embeds(
        notes.get("root").unwrap(),
        &|id| notes.get(id).cloned(),
        3,
    );
    assert!(expanded.contains("> Child body"));
}

#[test]
fn supports_full_task_lifecycle_mutations() {
    let base = "# Tasks\n\n## Todo\n- [ ] Write docs\n";
    let added = append_task_to_content(base, "- [ ] !!1 Deploy MCP #ops [[2026-12-24]]", Some("Todo"));
    assert!(added.contains("- [ ] !!1 Deploy MCP #ops [[2026-12-24]]"));

    let parsed = parse_note("list", &added);
    assert_eq!(parsed.tasks.len(), 2);

    let done = update_task_completion(&added, &parsed.tasks[0], true);
    assert!(done.contains("- [x] Write docs"));

    let parsed_done = parse_note("list", &done);
    let rescheduled = schedule_task(&done, &parsed_done.tasks[1], Some("2026-12-30"));
    assert!(rescheduled.contains("[[2026-12-30]]"));

    let parsed_resched = parse_note("list", &rescheduled);
    let reprioritized = prioritize_task(&rescheduled, &parsed_resched.tasks[1], Some(2));
    assert!(reprioritized.contains("!!2"));

    let parsed_repri = parse_note("list", &reprioritized);
    let deleted = delete_task(&reprioritized, &parsed_repri.tasks[0]);
    assert!(!deleted.contains("Write docs"));
}

#[test]
fn searches_notes_and_tasks_with_lumen_query_syntax() {
    let notes = attach_backlinks(vec![
        parse_note(
            "n1",
            "---\npinned: true\nread: true\n---\n# Roadmap\n- [ ] !!1 Launch #work",
        ),
        parse_note("n2", "# Archive\n- [x] Old task #archive"),
    ]);

    let found_notes = search_notes(&notes, "type:note pinned:true read:true");
    let ids: Vec<&str> = found_notes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, vec!["n1"]);

    let all_tasks: Vec<TaskWithNote> = notes
        .iter()
        .flat_map(|note| {
            note.tasks.iter().enumerate().map(|(idx, task)| TaskWithNote {
                task: task.clone(),
                note_id: note.id.clone(),
                note_type: note.note_type,
                note_display_name: note.display_name.clone(),
                task_index: idx,
            })
        })
        .collect();

    let found_tasks = search_tasks(&all_tasks, "completed:false priority:1");
    let task_note_ids: Vec<&str> = found_tasks.iter().map(|t| t.note_id.as_str()).collect();
    assert_eq!(task_note_ids, vec!["n1"]);
}

#[test]
fn resolves_natural_dates_weeks_and_renders_templates() {
    let ref_date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
    assert_eq!(
        resolve_natural_date("today", Some(ref_date)).as_deref(),
        Some("2026-12-24")
    );
    assert_eq!(
        resolve_natural_date("tomorrow", Some(ref_date)).as_deref(),
        Some("2026-12-25")
    );
    assert!(format_date_with_reference("2026-12-24", false, false, ref_date).contains("Dec 24"));
    assert_eq!(
        resolve_natural_week("this week", Some(ref_date)).as_deref(),
        Some("2026-W52")
    );

    let tpl_note = parse_note(
        "tpl-book",
        "---\ntemplate:\n  name: Book\n  id: \"book-<%- date %>\"\n  inputs:\n    title:\n      type: string\n      required: true\n---\n# <%- title %>\n<% if (author) { %>By: <%- author %><% } else { %>Unknown author<% } %>",
    );
    let tpl = extract_template(&tpl_note).expect("valid template");
    let mut inputs = BTreeMap::new();
    inputs.insert("title".to_string(), "Dune".to_string());
    let rendered = render_template(&tpl, &inputs, Some(ref_date)).unwrap();
    assert_eq!(rendered.id, "book-2026-12-24");
    assert!(rendered.content.contains("# Dune"));
    assert!(rendered.content.contains("Unknown author"));
}
