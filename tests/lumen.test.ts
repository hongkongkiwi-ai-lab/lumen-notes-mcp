import { describe, expect, it } from "vitest";
import { buildNoteUrl, normalizeLumenUrl, resolveVaultConfig } from "../src/config";
import { formatDate, resolveNaturalDate, resolveNaturalWeek } from "../src/lumen/dates";
import {
  getVisibleFrontmatter,
  updateFrontmatterKey,
  updateFrontmatterValue,
} from "../src/lumen/frontmatter";
import {
  attachBacklinks,
  extractFootnotes,
  inlineNoteEmbeds,
  parseNote,
  updateTag,
  updateWikilinks,
} from "../src/lumen/markdown";
import { searchNotes, searchTasks } from "../src/lumen/search";
import {
  appendTaskToContent,
  deleteTask,
  formatTaskLine,
  prioritizeTask,
  scheduleTask,
  updateTaskCompletion,
} from "../src/lumen/tasks";
import { extractTemplate, renderTemplate } from "../src/lumen/templates";

describe("config (hardcoded LUMEN_URL)", () => {
  it("builds deep links using /notes/<id> and encodes nested segments", () => {
    expect(buildNoteUrl("https://notes.example.com", "my-note")).toBe(
      "https://notes.example.com/notes/my-note",
    );
    expect(buildNoteUrl("https://notes.example.com", "projects/q4 plan")).toBe(
      "https://notes.example.com/notes/projects/q4%20plan",
    );
    expect(buildNoteUrl(null, "my-note")).toBeNull();
  });

  it("normalizes trailing slashes and ignores empty LUMEN_URL", () => {
    expect(normalizeLumenUrl("https://notes.example.com///")).toBe("https://notes.example.com");
    expect(normalizeLumenUrl("   ")).toBeNull();
    expect(normalizeLumenUrl(undefined)).toBeNull();
  });

  it("keeps LUMEN_URL hardcoded from env and ignores x-lumen-url header override", () => {
    const req = new Request("https://worker.example.com/mcp", {
      headers: {
        "x-lumen-url": "https://attacker.example.com",
      },
    });
    const config = resolveVaultConfig(req, {
      GITHUB_TOKEN: "ghp_test",
      GITHUB_REPO: "owner/repo",
      LUMEN_URL: "https://lumen.internal/",
    });
    expect(config.lumenUrl).toBe("https://lumen.internal");
  });
});

describe("markdown, frontmatter, links, tags, embeds, and footnotes", () => {
  it("parses frontmatter, tags, links, tasks, dates, and attaches backlinks", () => {
    const a = parseNote(
      "alpha",
      `---
pinned: true
tags: [work/mcp, dev]
isbn: "12345"
---
# Alpha Note
See [[beta|Beta]] on [[2026-12-24]] #inline/sub.
- [ ] Ship worker !!1 [[2026-12-24]] #urgent
[^fn1]: Footnote detail
`,
    );
    const b = parseNote("beta", "# Beta Note\nBack to [[alpha]].");
    const withBacklinks = attachBacklinks([a, b]);
    const alpha = withBacklinks.find((n) => n.id === "alpha")!;
    const beta = withBacklinks.find((n) => n.id === "beta")!;

    expect(alpha.pinned).toBe(true);
    expect(alpha.title).toBe("Alpha Note");
    expect(alpha.tags).toContain("work");
    expect(alpha.tags).toContain("work/mcp");
    expect(alpha.tags).toContain("inline/sub");
    expect(alpha.links).toEqual(expect.arrayContaining(["beta", "2026-12-24"]));
    expect(alpha.dates).toContain("2026-12-24");
    expect(alpha.tasks).toHaveLength(1);
    expect(alpha.tasks[0].priority).toBe(1);
    expect(alpha.tasks[0].date).toBe("2026-12-24");
    expect(beta.backlinks).toEqual(["alpha"]);
    expect(getVisibleFrontmatter(alpha.frontmatter)).not.toHaveProperty("pinned");
    expect(extractFootnotes(alpha.content)).toEqual([{ id: "fn1", content: "Footnote detail" }]);
  });

  it("updates and renames frontmatter keys while preserving formatting", () => {
    const raw = `---\nauthor: Alice\nread: false\n---\nBody text`;
    const updated = updateFrontmatterValue({
      content: raw,
      properties: { read: true, rating: 5, author: null },
    });
    expect(updated).toContain("read: true");
    expect(updated).toContain("rating: 5");
    expect(updated).not.toContain("author:");
    const renamed = updateFrontmatterKey({ content: updated, oldKey: "rating", newKey: "score" });
    expect(renamed).toContain("score: 5");
    expect(renamed).not.toContain("rating:");
  });

  it("rewrites wikilinks, embeds, and hierarchical tags", () => {
    const content = `---\ntags: [work/old, misc]\n---\nLink [[old-id]] and [[old-id|Label]] and ![[old-id]] #work/old`;
    const relinked = updateWikilinks({ fileContent: content, oldId: "old-id", newId: "new-id" });
    expect(relinked).toContain("[[new-id]]");
    expect(relinked).toContain("[[new-id|Label]]");
    expect(relinked).toContain("![[new-id]]");

    const retagged = updateTag({ fileContent: relinked, oldName: "work/old", newName: "work/new" });
    expect(retagged).toContain("work/new");
    expect(retagged).not.toContain("work/old");
  });

  it("expands embeds recursively without infinite loops", () => {
    const notes: Record<string, string> = {
      root: "Intro\n![[child]]",
      child: "Child body\n![[root]]",
    };
    const expanded = inlineNoteEmbeds(notes.root, (id) => notes[id], 3);
    expect(expanded).toContain("> Child body");
  });
});

describe("tasks, search, dates, and templates", () => {
  it("supports full task lifecycle mutations", () => {
    const base = "# List\n\n## Tasks\n- [ ] Write docs\n";
    const line = formatTaskLine({
      text: "Deploy MCP",
      priority: 1,
      date: "2026-12-24",
      tags: ["ops"],
    });
    const added = appendTaskToContent({ content: base, taskLine: line, section: "Tasks" });
    expect(added).toContain("- [ ] !!1 Deploy MCP #ops [[2026-12-24]]");

    const parsed = parseNote("list", added);
    expect(parsed.tasks).toHaveLength(2);
    const done = updateTaskCompletion({ content: added, task: parsed.tasks[0], completed: true });
    expect(done).toContain("- [x] Write docs");

    const rescheduled = scheduleTask({ content: done, task: parseNote("list", done).tasks[1], date: "2026-12-30" });
    expect(rescheduled).toContain("[[2026-12-30]]");

    const reprioritized = prioritizeTask({ content: rescheduled, task: parseNote("list", rescheduled).tasks[1], priority: 2 });
    expect(reprioritized).toContain("!!2");

    const deleted = deleteTask({ content: reprioritized, task: parseNote("list", reprioritized).tasks[0] });
    expect(deleted).not.toContain("Write docs");
  });

  it("searches notes and tasks with Lumen query syntax", () => {
    const notes = attachBacklinks([
      parseNote("n1", "---\nread: true\ntags: [book]\n---\n# Dune\n- [ ] !!1 Finish Dune"),
      parseNote("n2", "---\ntags: [work]\n---\n# Roadmap\n- [x] Plan sprint"),
    ]);
    expect(searchNotes(notes, "type:note tag:book read:true").map((n) => n.id)).toEqual(["n1"]);
    const allTasks = notes.flatMap((note) =>
      note.tasks.map((task, taskIndex) => ({ ...task, note, taskIndex })),
    );
    expect(searchTasks(allTasks, "completed:false priority:1").map((t) => t.note.id)).toEqual(["n1"]);
  });

  it("resolves natural dates/weeks and renders EJS-compatible templates without eval", () => {
    const ref = new Date("2026-12-24T12:00:00Z");
    expect(resolveNaturalDate("today", ref)).toBe("2026-12-24");
    expect(resolveNaturalDate("tomorrow", ref)).toBe("2026-12-25");
    expect(formatDate("2026-12-24")).toContain("Dec 24");
    expect(resolveNaturalWeek("this week", ref)).toMatch(/^\d{4}-W\d{2}$/);

    const tplNote = parseNote(
      "tpl-book",
      `---\ntemplate:\n  name: Book\n  id: "book-<%= date %>"\n  inputs:\n    title:\n      name: Title\n      type: string\n      required: true\n---\n# <%= title %>\nSaved: <%= date_saved %>\n<% if (author) { %>By: <%= author %><% } else { %>Unknown author<% } %>\n`,
    );
    const tpl = extractTemplate(tplNote)!;
    const rendered = renderTemplate({ template: tpl, inputs: { title: "Dune" }, now: ref });
    expect(rendered.id).toBe("book-2026-12-24");
    expect(rendered.content).toContain("# Dune");
    expect(rendered.content).toContain("Unknown author");
  });
});
