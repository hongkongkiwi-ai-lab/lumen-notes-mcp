import { McpServer, ResourceTemplate } from "@modelcontextprotocol/sdk/server/mcp.js";
import { z } from "zod";
import { buildNoteUrl } from "../config";
import {
  formatDate,
  formatDateDistance,
  formatWeek,
  formatWeekDistance,
  isValidDateString,
  isValidWeekString,
  resolveNaturalDate,
  resolveNaturalWeek,
} from "../lumen/dates";
import {
  getVisibleFrontmatter,
  updateFrontmatterKey,
  updateFrontmatterValue,
} from "../lumen/frontmatter";
import {
  extractFootnotes,
  getFootnoteContent,
  inlineNoteEmbeds,
  updateTag,
  updateWikilinks,
} from "../lumen/markdown";
import {
  generateNoteId,
  normalizeNoteId,
  validateAttachmentPath,
} from "../lumen/note-id";
import type { Note, NoteSummary, Task, TaskWithNote, VaultStats } from "../lumen/schema";
import { searchNotes, searchTasks } from "../lumen/search";
import { LUMEN_SYNTAX_GUIDE } from "./docs";
import {
  appendTaskToContent,
  deleteTask,
  formatTaskLine,
  prioritizeTask,
  scheduleTask,
  updateTaskCompletion,
  updateTaskText,
} from "../lumen/tasks";
import { extractTemplate, renderTemplate } from "../lumen/templates";
import { type FileChange, type GitHubVaultClient } from "../storage/github";

function toJsonResult(data: unknown) {
  return {
    content: [{ type: "text" as const, text: JSON.stringify(data, null, 2) }],
  };
}

function toErrorResult(error: unknown) {
  const message = error instanceof Error ? error.message : String(error);
  return {
    isError: true as const,
    content: [{ type: "text" as const, text: `Error: ${message}` }],
  };
}

function toNoteSummary(note: Note, lumenUrl: string | null): NoteSummary & { url: string | null } {
  return {
    id: note.id,
    displayName: note.displayName,
    title: note.title,
    type: note.type,
    alias: note.alias,
    pinned: note.pinned,
    updatedAt: note.updatedAt,
    tags: note.tags,
    dates: note.dates,
    linksCount: note.links.length,
    backlinksCount: note.backlinks.length,
    tasksCount: note.tasks.length,
    openTasksCount: note.tasks.filter((t) => !t.completed).length,
    frontmatter: getVisibleFrontmatter(note.frontmatter),
    url: buildNoteUrl(lumenUrl, note.id),
  };
}

function toTaskSummary(item: TaskWithNote, lumenUrl: string | null) {
  return {
    noteId: item.note.id,
    noteTitle: item.note.displayName,
    noteUrl: buildNoteUrl(lumenUrl, item.note.id),
    taskIndex: item.taskIndex,
    completed: item.completed,
    text: item.text,
    priority: item.priority,
    date: item.date,
    tags: item.tags,
    links: item.links,
    startOffset: item.startOffset,
  };
}

function computeVaultStats(
  notes: Note[],
  notesById: Map<string, Note>,
  attachmentCount: number,
): VaultStats {
  const notesByType: VaultStats["notesByType"] = {
    note: 0,
    daily: 0,
    weekly: 0,
    template: 0,
  };
  let pinnedNotes = 0;
  let totalTasks = 0;
  let openTasks = 0;
  let completedTasks = 0;
  let totalLinks = 0;
  let brokenLinks = 0;
  let orphanNotes = 0;
  const tagSet = new Set<string>();

  for (const note of notes) {
    notesByType[note.type] += 1;
    if (note.pinned) pinnedNotes += 1;
    for (const tag of note.tags) tagSet.add(tag);

    totalTasks += note.tasks.length;
    for (const task of note.tasks) {
      if (task.completed) completedTasks += 1;
      else openTasks += 1;
    }

    totalLinks += note.links.length;
    for (const linkId of note.links) {
      if (!notesById.has(linkId) && !isValidDateString(linkId) && !isValidWeekString(linkId)) {
        brokenLinks += 1;
      }
    }

    if (note.links.length === 0 && note.backlinks.length === 0) {
      orphanNotes += 1;
    }
  }

  return {
    totalNotes: notes.length,
    notesByType,
    pinnedNotes,
    totalTasks,
    openTasks,
    completedTasks,
    totalTags: tagSet.size,
    totalLinks,
    brokenLinks,
    orphanNotes,
    attachmentCount,
  };
}

function collectAllTasks(notes: Note[]): TaskWithNote[] {
  const all: TaskWithNote[] = [];
  for (const note of notes) {
    note.tasks.forEach((task, taskIndex) => {
      all.push({ ...task, note, taskIndex });
    });
  }
  return all;
}

function resolveTaskIndex(
  tasks: Task[],
  taskIndex: number | undefined,
  taskText: string | undefined,
): number {
  if (taskIndex !== undefined) {
    if (taskIndex < 0 || taskIndex >= tasks.length) {
      throw new Error(`taskIndex ${taskIndex} out of range (note has ${tasks.length} tasks).`);
    }
    return taskIndex;
  }
  if (!taskText) {
    throw new Error("Provide either taskIndex or taskText to identify the task.");
  }
  const needle = taskText.trim().toLowerCase();
  const exactIdx = tasks.findIndex((t) => t.text.trim().toLowerCase() === needle);
  if (exactIdx !== -1) return exactIdx;
  const partialMatches = tasks
    .map((t, i) => ({ t, i }))
    .filter(({ t }) => t.text.toLowerCase().includes(needle));
  if (partialMatches.length === 1) return partialMatches[0].i;
  if (partialMatches.length === 0) {
    throw new Error(`No task matching "${taskText}" found in note.`);
  }
  throw new Error(
    `Multiple tasks match "${taskText}" (indices: ${partialMatches.map((m) => m.i).join(", ")}). Pass taskIndex instead.`,
  );
}

export function createLumenMcpServer(vault: GitHubVaultClient): McpServer {
  const lumenUrl = vault.config.lumenUrl;

  const server = new McpServer({
    name: "lumen-notes-mcp",
    version: "0.1.0",
  });

  // ---- Resources ----

  server.registerResource(
    "lumen-syntax-guide",
    "lumen://syntax-guide",
    {
      title: "Lumen Markdown & Query Syntax Guide",
      description: "Reference for wikilinks, embeds, tags, tasks, priorities, frontmatter, dates, templates, and search syntax.",
      mimeType: "text/markdown",
    },
    async (uri) => ({
      contents: [{ uri: uri.href, mimeType: "text/markdown", text: LUMEN_SYNTAX_GUIDE }],
    }),
  );

  server.registerResource(
    "lumen-stats",
    "lumen://stats",
    {
      title: "Lumen Vault Statistics",
      description: "Summary counts for notes, tasks, tags, links, and attachments.",
      mimeType: "application/json",
    },
    async (uri) => {
      const data = await vault.loadVault();
      const stats = computeVaultStats(data.notes, data.notesById, data.attachments.length);
      return {
        contents: [
          {
            uri: uri.href,
            mimeType: "application/json",
            text: JSON.stringify(
              {
                lumenUrl,
                repo: `${vault.config.owner}/${vault.config.repo}`,
                branch: vault.config.branch,
                commitSha: data.commitSha,
                ...stats,
              },
              null,
              2,
            ),
          },
        ],
      };
    },
  );

  server.registerResource(
    "lumen-tags",
    "lumen://tags",
    {
      title: "Lumen Vault Tags",
      description: "All tags and their note counts across the vault.",
      mimeType: "application/json",
    },
    async (uri) => {
      const data = await vault.loadVault();
      const counts = new Map<string, number>();
      for (const note of data.notes) {
        for (const tag of note.tags) {
          counts.set(tag, (counts.get(tag) ?? 0) + 1);
        }
      }
      const tags = Array.from(counts.entries())
        .map(([tag, count]) => ({ tag, count }))
        .sort((a, b) => b.count - a.count || a.tag.localeCompare(b.tag));
      return {
        contents: [{ uri: uri.href, mimeType: "application/json", text: JSON.stringify(tags, null, 2) }],
      };
    },
  );

  server.registerResource(
    "lumen-note",
    new ResourceTemplate("lumen://notes/{+id}", {
      list: async () => {
        const data = await vault.loadVault();
        return {
          resources: data.notes.slice(0, 200).map((note) => ({
            uri: `lumen://notes/${note.id}`,
            name: note.displayName,
            description: `${note.type} note (${note.tags.map((t) => `#${t}`).join(" ") || "untagged"})`,
            mimeType: "text/markdown",
          })),
        };
      },
    }),
    {
      title: "Lumen Note",
      description: "Read raw markdown content of a note by its ID.",
      mimeType: "text/markdown",
    },
    async (uri, variables) => {
      const rawId = Array.isArray(variables.id) ? variables.id.join("/") : String(variables.id ?? "");
      const id = normalizeNoteId(decodeURIComponent(rawId));
      const data = await vault.loadVault();
      const note = data.notesById.get(id);
      if (!note) {
        throw new Error(`Note "${id}" not found.`);
      }
      return {
        contents: [{ uri: uri.href, mimeType: "text/markdown", text: note.content }],
      };
    },
  );

  // ---- Tools: Vault & Search ----

  server.registerTool(
    "vault_stats",
    {
      title: "Get Vault Statistics",
      description: "Return counts for notes by type, pinned notes, tasks, tags, links, broken links, orphan notes, attachments, commit SHA, and hardcoded Lumen server URL.",
      annotations: { readOnlyHint: true },
    },
    async () => {
      try {
        const data = await vault.loadVault();
        const stats = computeVaultStats(data.notes, data.notesById, data.attachments.length);
        return toJsonResult({
          lumenUrl,
          repo: `${vault.config.owner}/${vault.config.repo}`,
          branch: vault.config.branch,
          pathPrefix: vault.config.pathPrefix,
          commitSha: data.commitSha,
          ...stats,
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "refresh_vault_cache",
    {
      title: "Refresh Vault Cache",
      description: "Force-refresh the in-memory vault cache from GitHub HEAD.",
      annotations: { readOnlyHint: true },
    },
    async () => {
      try {
        const data = await vault.loadVault({ forceRefresh: true });
        return toJsonResult({
          commitSha: data.commitSha,
          noteCount: data.notes.length,
          attachmentCount: data.attachments.length,
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "list_notes",
    {
      title: "List Notes",
      description: "List notes in the Lumen vault with optional type, pinned, tag filtering, sorting, and pagination.",
      inputSchema: {
        type: z.enum(["note", "daily", "weekly", "template"]).optional(),
        tag: z.string().optional().describe("Filter notes containing this tag (without leading #)"),
        pinned: z.boolean().optional(),
        sort: z.string().optional().describe("Lumen sort expression, e.g. 'updated_at:desc', 'title:asc', 'backlinks:desc'"),
        limit: z.number().int().min(1).max(500).optional(),
        offset: z.number().int().min(0).optional(),
      },
      annotations: { readOnlyHint: true },
    },
    async ({ type, tag, pinned, sort, limit = 50, offset = 0 }) => {
      try {
        const data = await vault.loadVault();
        const clauses: string[] = [];
        if (type) clauses.push(`type:${type}`);
        if (tag) clauses.push(`tag:${tag.replace(/^#/, "")}`);
        if (pinned !== undefined) clauses.push(`pinned:${pinned}`);
        if (sort) clauses.push(`sort:${sort}`);
        const matched = clauses.length > 0 ? searchNotes(data.notes, clauses.join(" ")) : data.notes;
        const page = matched.slice(offset, offset + limit);
        return toJsonResult({
          total: matched.length,
          offset,
          limit,
          notes: page.map((note) => toNoteSummary(note, lumenUrl)),
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "search_notes",
    {
      title: "Search Notes",
      description: "Search notes using Lumen's full query syntax (fuzzy text, tag:, date:, type:, has:, no:, pinned:, links:, backlinks:, tasks:, frontmatter keys, ranges, and sort:). Read lumen://syntax-guide for full syntax.",
      inputSchema: {
        query: z.string().describe("Lumen search query, e.g. 'type:note tag:work has:tasks sort:updated_at:desc'"),
        limit: z.number().int().min(1).max(200).optional(),
        offset: z.number().int().min(0).optional(),
        includeContent: z.boolean().optional().describe("Include full markdown content in each result"),
      },
      annotations: { readOnlyHint: true },
    },
    async ({ query, limit = 50, offset = 0, includeContent = false }) => {
      try {
        const data = await vault.loadVault();
        const matched = searchNotes(data.notes, query);
        const page = matched.slice(offset, offset + limit);
        return toJsonResult({
          query,
          total: matched.length,
          offset,
          limit,
          notes: page.map((note) => ({
            ...toNoteSummary(note, lumenUrl),
            ...(includeContent ? { content: note.content } : {}),
          })),
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  // ---- Tools: Note CRUD & Graph ----

  server.registerTool(
    "get_note",
    {
      title: "Get Note",
      description: "Fetch a note by ID (or natural date/week for daily/weekly notes), returning raw markdown, optional expanded embeds, frontmatter, tags, links, backlinks, tasks, footnotes, Git blob sha, and Lumen URL.",
      inputSchema: {
        id: z.string().describe("Note ID (without .md), or natural date/week like 'today' / 'this week'"),
        resolveEmbeds: z.boolean().optional().describe("Expand inline ![[embed]] transclusions"),
        embedMaxDepth: z.number().int().min(1).max(5).optional(),
      },
      annotations: { readOnlyHint: true },
    },
    async ({ id, resolveEmbeds = false, embedMaxDepth = 3 }) => {
      try {
        const data = await vault.loadVault();
        let normalizedId = normalizeNoteId(id);
        let note = data.notesById.get(normalizedId);

        if (!note) {
          const naturalDate = resolveNaturalDate(id);
          if (naturalDate && data.notesById.has(naturalDate)) {
            normalizedId = naturalDate;
            note = data.notesById.get(normalizedId);
          } else {
            const naturalWeek = resolveNaturalWeek(id);
            if (naturalWeek && data.notesById.has(naturalWeek)) {
              normalizedId = naturalWeek;
              note = data.notesById.get(normalizedId);
            }
          }
        }

        if (!note) {
          return toErrorResult(new Error(`Note "${id}" not found.`));
        }

        const file = await vault.getNoteFile(note.id);
        const expandedContent = resolveEmbeds
          ? inlineNoteEmbeds(
              note.content,
              (targetId) => data.notesById.get(targetId)?.content,
              embedMaxDepth,
            )
          : undefined;

        return toJsonResult({
          id: note.id,
          path: file?.path ?? null,
          sha: file?.sha ?? null,
          url: buildNoteUrl(lumenUrl, note.id),
          displayName: note.displayName,
          title: note.title,
          type: note.type,
          alias: note.alias,
          pinned: note.pinned,
          updatedAt: note.updatedAt,
          frontmatter: note.frontmatter,
          visibleFrontmatter: getVisibleFrontmatter(note.frontmatter),
          tags: note.tags,
          dates: note.dates,
          links: note.links,
          backlinks: note.backlinks,
          tasks: note.tasks.map((task, taskIndex) => ({ taskIndex, ...task })),
          footnotes: extractFootnotes(note.content),
          content: note.content,
          ...(expandedContent !== undefined ? { expandedContent } : {}),
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "create_note",
    {
      title: "Create Note",
      description: "Create a new Lumen markdown note in GitHub. Supports setting ID (auto-generated if omitted), content, and frontmatter properties (pinned, alias, width, tags, birthday, isbn, image, or custom keys).",
      inputSchema: {
        id: z.string().optional().describe("Note ID without .md extension. Auto-generated timestamp if omitted."),
        content: z.string().describe("Markdown body (may include YAML frontmatter)."),
        frontmatter: z.record(z.string(), z.unknown()).optional().describe("Frontmatter key/value pairs to merge into the note."),
        overwrite: z.boolean().optional().describe("Allow overwriting if the note already exists."),
        commitMessage: z.string().optional(),
      },
    },
    async ({ id, content, frontmatter, overwrite = false, commitMessage }) => {
      try {
        const noteId = id ? normalizeNoteId(id) : generateNoteId();
        let finalContent = content;
        if (frontmatter && Object.keys(frontmatter).length > 0) {
          finalContent = updateFrontmatterValue({ content: finalContent, properties: frontmatter });
        }
        const message = commitMessage?.trim() || `Create note ${noteId}`;
        const result = await vault.writeNoteFile({
          id: noteId,
          content: finalContent,
          message,
          createOnly: !overwrite,
        });
        return toJsonResult({
          id: noteId,
          path: result.path,
          sha: result.sha,
          commitSha: result.commitSha,
          url: buildNoteUrl(lumenUrl, noteId),
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "update_note",
    {
      title: "Update Note",
      description: "Update an existing note via full replacement, append, prepend, or exact find/replace patch. Optionally guard against conflicts using expectedSha.",
      inputSchema: {
        id: z.string(),
        mode: z.enum(["replace", "append", "prepend", "patch"]).default("replace"),
        content: z.string().optional().describe("New content for replace/append/prepend modes."),
        find: z.string().optional().describe("Exact text to match in patch mode."),
        replace: z.string().optional().describe("Replacement text in patch mode."),
        replaceAll: z.boolean().optional().describe("Replace all occurrences in patch mode (default false)."),
        expectedSha: z.string().optional().describe("Optional Git blob SHA for optimistic concurrency."),
        commitMessage: z.string().optional(),
      },
    },
    async ({ id, mode, content, find, replace, replaceAll = false, expectedSha, commitMessage }) => {
      try {
        const noteId = normalizeNoteId(id);
        const existing = await vault.getNoteFile(noteId);
        if (!existing) {
          return toErrorResult(new Error(`Note "${noteId}" not found.`));
        }

        let nextContent: string;
        if (mode === "replace") {
          if (content === undefined) throw new Error('mode "replace" requires content.');
          nextContent = content;
        } else if (mode === "append") {
          if (content === undefined) throw new Error('mode "append" requires content.');
          const sep = existing.content.endsWith("\n") || existing.content === "" ? "\n" : "\n\n";
          nextContent = `${existing.content}${sep}${content}`;
        } else if (mode === "prepend") {
          if (content === undefined) throw new Error('mode "prepend" requires content.');
          nextContent = `${content}\n\n${existing.content}`;
        } else {
          if (find === undefined || replace === undefined) {
            throw new Error('mode "patch" requires both find and replace.');
          }
          if (!existing.content.includes(find)) {
            throw new Error(`Target text not found in note "${noteId}".`);
          }
          nextContent = replaceAll
            ? existing.content.split(find).join(replace)
            : existing.content.replace(find, replace);
        }

        const result = await vault.writeNoteFile({
          id: noteId,
          content: nextContent,
          expectedSha: expectedSha ?? existing.sha,
          message: commitMessage?.trim() || `Update note ${noteId}`,
        });

        return toJsonResult({
          id: noteId,
          path: result.path,
          sha: result.sha,
          commitSha: result.commitSha,
          url: buildNoteUrl(lumenUrl, noteId),
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "delete_note",
    {
      title: "Delete Note",
      description: "Delete a note from the GitHub vault.",
      inputSchema: {
        id: z.string(),
        expectedSha: z.string().optional(),
        commitMessage: z.string().optional(),
      },
      annotations: { destructiveHint: true },
    },
    async ({ id, expectedSha, commitMessage }) => {
      try {
        const noteId = normalizeNoteId(id);
        const result = await vault.deleteNoteFile({
          id: noteId,
          expectedSha,
          message: commitMessage?.trim() || `Delete note ${noteId}`,
        });
        return toJsonResult({
          deleted: true,
          id: noteId,
          path: result.path,
          commitSha: result.commitSha,
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "rename_note",
    {
      title: "Rename Note & Update Backlinks",
      description: "Rename a note ID and atomically rewrite all [[oldId]], [[oldId|Label]], and ![[oldId]] references across the entire vault in a single Git commit.",
      inputSchema: {
        oldId: z.string(),
        newId: z.string(),
        updateReferences: z.boolean().optional().describe("Update wikilinks and embeds in other notes (default true)."),
        commitMessage: z.string().optional(),
      },
    },
    async ({ oldId, newId, updateReferences = true, commitMessage }) => {
      try {
        const fromId = normalizeNoteId(oldId);
        const toId = normalizeNoteId(newId);
        if (fromId === toId) {
          throw new Error("oldId and newId are identical.");
        }

        const data = await vault.loadVault({ forceRefresh: true });
        const sourceNote = data.notesById.get(fromId);
        if (!sourceNote) throw new Error(`Note "${fromId}" not found.`);
        if (data.notesById.has(toId)) throw new Error(`Target note "${toId}" already exists.`);

        const prefix = vault.config.pathPrefix ? `${vault.config.pathPrefix}/` : "";
        const oldPath = `${prefix}${fromId}.md`;
        const newPath = `${prefix}${toId}.md`;

        const changes: FileChange[] = [
          { path: oldPath, content: null },
          { path: newPath, content: sourceNote.content },
        ];
        const updatedRefNotes: string[] = [];

        if (updateReferences) {
          for (const note of data.notes) {
            if (note.id === fromId) continue;
            const rewritten = updateWikilinks({
              fileContent: note.content,
              oldId: fromId,
              newId: toId,
            });
            if (rewritten !== note.content) {
              changes.push({
                path: `${prefix}${note.id}.md`,
                content: rewritten,
              });
              updatedRefNotes.push(note.id);
            }
          }
        }

        const committed = await vault.commitChanges({
          changes,
          message: commitMessage?.trim() || `Rename note ${fromId} -> ${toId}`,
        });

        return toJsonResult({
          oldId: fromId,
          newId: toId,
          newUrl: buildNoteUrl(lumenUrl, toId),
          updatedReferencesCount: updatedRefNotes.length,
          updatedReferences: updatedRefNotes,
          commitSha: committed.commitSha,
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "update_frontmatter",
    {
      title: "Update Note Frontmatter",
      description: "Set, remove (pass null), or rename YAML frontmatter keys while preserving existing formatting. Supports pinned, alias, width, tags, birthday, isbn, image, and arbitrary custom fields.",
      inputSchema: {
        id: z.string(),
        set: z.record(z.string(), z.unknown()).optional().describe("Properties to add/update; set value to null to remove a key."),
        rename: z.object({ oldKey: z.string(), newKey: z.string() }).optional(),
        expectedSha: z.string().optional(),
        commitMessage: z.string().optional(),
      },
    },
    async ({ id, set, rename, expectedSha, commitMessage }) => {
      try {
        const noteId = normalizeNoteId(id);
        const existing = await vault.getNoteFile(noteId);
        if (!existing) throw new Error(`Note "${noteId}" not found.`);

        let updated = existing.content;
        if (rename) {
          updated = updateFrontmatterKey({
            content: updated,
            oldKey: rename.oldKey,
            newKey: rename.newKey,
          });
        }
        if (set && Object.keys(set).length > 0) {
          updated = updateFrontmatterValue({ content: updated, properties: set });
        }

        const result = await vault.writeNoteFile({
          id: noteId,
          content: updated,
          expectedSha: expectedSha ?? existing.sha,
          message: commitMessage?.trim() || `Update frontmatter on ${noteId}`,
        });

        return toJsonResult({
          id: noteId,
          path: result.path,
          sha: result.sha,
          commitSha: result.commitSha,
          url: buildNoteUrl(lumenUrl, noteId),
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  // ---- Tools: Daily & Weekly Notes ----

  server.registerTool(
    "get_or_create_daily_note",
    {
      title: "Get or Create Daily Note",
      description: "Resolve a date ('today', 'tomorrow', 'yesterday', 'next monday', '2026-12-24') to YYYY-MM-DD and fetch the daily note, creating it if missing (optionally from a template).",
      inputSchema: {
        date: z.string().optional().describe("Natural or ISO date (default: 'today')."),
        createIfMissing: z.boolean().optional(),
        initialContent: z.string().optional(),
        templateNameOrId: z.string().optional(),
      },
    },
    async ({ date = "today", createIfMissing = true, initialContent, templateNameOrId }) => {
      try {
        const dateId = resolveNaturalDate(date);
        if (!dateId) {
          throw new Error(`Could not resolve date "${date}". Use YYYY-MM-DD or natural language like "today".`);
        }
        const data = await vault.loadVault();
        const existing = data.notesById.get(dateId);
        if (existing) {
          return toJsonResult({
            created: false,
            id: existing.id,
            formattedDate: formatDate(dateId),
            distance: formatDateDistance(dateId),
            url: buildNoteUrl(lumenUrl, existing.id),
            content: existing.content,
            tasks: existing.tasks.map((task, taskIndex) => ({ taskIndex, ...task })),
            backlinks: existing.backlinks,
          });
        }
        if (!createIfMissing) {
          return toJsonResult({
            created: false,
            exists: false,
            id: dateId,
            formattedDate: formatDate(dateId),
            distance: formatDateDistance(dateId),
            url: buildNoteUrl(lumenUrl, dateId),
          });
        }

        let content = initialContent ?? "";
        if (templateNameOrId) {
          const tplNote = data.notes.find((n) => {
            const tpl = extractTemplate(n);
            return tpl && (n.id === templateNameOrId || tpl.name.toLowerCase() === templateNameOrId.toLowerCase());
          });
          if (!tplNote) throw new Error(`Template "${templateNameOrId}" not found.`);
          const tpl = extractTemplate(tplNote)!;
          content = renderTemplate({ template: tpl, inputs: { date: dateId } }).content;
        }

        const result = await vault.writeNoteFile({
          id: dateId,
          content,
          message: `Create daily note ${dateId}`,
          createOnly: true,
        });

        return toJsonResult({
          created: true,
          id: dateId,
          formattedDate: formatDate(dateId),
          distance: formatDateDistance(dateId),
          path: result.path,
          sha: result.sha,
          commitSha: result.commitSha,
          url: buildNoteUrl(lumenUrl, dateId),
          content,
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "get_or_create_weekly_note",
    {
      title: "Get or Create Weekly Note",
      description: "Resolve a week ('this week', 'next week', 'last week', '2026-W52') and fetch the weekly note, creating it if missing.",
      inputSchema: {
        week: z.string().optional().describe("Natural or ISO week (default: 'this week')."),
        createIfMissing: z.boolean().optional(),
        initialContent: z.string().optional(),
      },
    },
    async ({ week = "this week", createIfMissing = true, initialContent = "" }) => {
      try {
        const weekId = resolveNaturalWeek(week);
        if (!weekId) {
          throw new Error(`Could not resolve week "${week}". Use YYYY-Www or natural language like "this week".`);
        }
        const data = await vault.loadVault();
        const existing = data.notesById.get(weekId);
        if (existing) {
          return toJsonResult({
            created: false,
            id: existing.id,
            formattedWeek: formatWeek(weekId),
            distance: formatWeekDistance(weekId),
            url: buildNoteUrl(lumenUrl, existing.id),
            content: existing.content,
            tasks: existing.tasks.map((task, taskIndex) => ({ taskIndex, ...task })),
            backlinks: existing.backlinks,
          });
        }
        if (!createIfMissing) {
          return toJsonResult({
            created: false,
            exists: false,
            id: weekId,
            formattedWeek: formatWeek(weekId),
            distance: formatWeekDistance(weekId),
            url: buildNoteUrl(lumenUrl, weekId),
          });
        }

        const result = await vault.writeNoteFile({
          id: weekId,
          content: initialContent,
          message: `Create weekly note ${weekId}`,
          createOnly: true,
        });

        return toJsonResult({
          created: true,
          id: weekId,
          formattedWeek: formatWeek(weekId),
          distance: formatWeekDistance(weekId),
          path: result.path,
          sha: result.sha,
          commitSha: result.commitSha,
          url: buildNoteUrl(lumenUrl, weekId),
          content: initialContent,
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  // ---- Tools: Tags & Graph ----

  server.registerTool(
    "list_tags",
    {
      title: "List Tags",
      description: "List all tags (including hierarchical parent/child tags) and note counts.",
      inputSchema: {
        prefix: z.string().optional().describe("Optional tag prefix filter (without #)"),
      },
      annotations: { readOnlyHint: true },
    },
    async ({ prefix }) => {
      try {
        const data = await vault.loadVault();
        const cleanPrefix = prefix?.replace(/^#/, "");
        const counts = new Map<string, number>();
        for (const note of data.notes) {
          for (const tag of note.tags) {
            if (cleanPrefix && tag !== cleanPrefix && !tag.startsWith(`${cleanPrefix}/`)) {
              continue;
            }
            counts.set(tag, (counts.get(tag) ?? 0) + 1);
          }
        }
        const tags = Array.from(counts.entries())
          .map(([tag, count]) => ({ tag, count }))
          .sort((a, b) => b.count - a.count || a.tag.localeCompare(b.tag));
        return toJsonResult({ total: tags.length, tags });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "rename_or_delete_tag",
    {
      title: "Rename or Delete Tag Across Vault",
      description: "Rename or delete a tag (including nested child tags like foo/bar) in both frontmatter and inline #tags across all matching notes in one atomic Git commit.",
      inputSchema: {
        oldTag: z.string().describe("Existing tag name (without leading #)"),
        newTag: z.string().nullable().describe("New tag name (without #), or null to delete the tag."),
        commitMessage: z.string().optional(),
      },
      annotations: { destructiveHint: true },
    },
    async ({ oldTag, newTag, commitMessage }) => {
      try {
        const cleanOld = oldTag.replace(/^#/, "").trim();
        const cleanNew = newTag === null ? null : newTag.replace(/^#/, "").trim();
        if (!cleanOld) throw new Error("oldTag cannot be empty.");

        const data = await vault.loadVault({ forceRefresh: true });
        const prefix = vault.config.pathPrefix ? `${vault.config.pathPrefix}/` : "";
        const changes: FileChange[] = [];
        const updatedNotes: string[] = [];

        for (const note of data.notes) {
          const rewritten = updateTag({
            fileContent: note.content,
            oldName: cleanOld,
            newName: cleanNew,
          });
          if (rewritten !== note.content) {
            changes.push({
              path: `${prefix}${note.id}.md`,
              content: rewritten,
            });
            updatedNotes.push(note.id);
          }
        }

        if (changes.length === 0) {
          return toJsonResult({
            updatedCount: 0,
            updatedNotes: [],
            oldTag: cleanOld,
            newTag: cleanNew,
          });
        }

        const msg =
          commitMessage?.trim() ||
          (cleanNew === null ? `Delete tag #${cleanOld}` : `Rename tag #${cleanOld} -> #${cleanNew}`);
        const committed = await vault.commitChanges({ changes, message: msg });

        return toJsonResult({
          oldTag: cleanOld,
          newTag: cleanNew,
          updatedCount: updatedNotes.length,
          updatedNotes,
          commitSha: committed.commitSha,
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "get_note_graph",
    {
      title: "Get Backlinks, Links, Broken Links & Orphans",
      description: "Inspect outbound links and backlinks for a single note, or return vault-wide broken links and orphan notes when id is omitted.",
      inputSchema: {
        id: z.string().optional().describe("Optional note ID. Omit for vault-wide broken links and orphan notes."),
      },
      annotations: { readOnlyHint: true },
    },
    async ({ id }) => {
      try {
        const data = await vault.loadVault();
        if (id) {
          const noteId = normalizeNoteId(id);
          const note = data.notesById.get(noteId);
          if (!note) throw new Error(`Note "${noteId}" not found.`);
          return toJsonResult({
            id: note.id,
            url: buildNoteUrl(lumenUrl, note.id),
            links: note.links.map((linkId) => ({
              id: linkId,
              exists: data.notesById.has(linkId) || isValidDateString(linkId) || isValidWeekString(linkId),
              url: buildNoteUrl(lumenUrl, linkId),
            })),
            backlinks: note.backlinks.map((backId) => ({
              id: backId,
              displayName: data.notesById.get(backId)?.displayName ?? backId,
              url: buildNoteUrl(lumenUrl, backId),
            })),
          });
        }

        const brokenLinks: Array<{ sourceId: string; targetId: string }> = [];
        const orphanNotes: Array<{ id: string; displayName: string; url: string | null }> = [];
        for (const note of data.notes) {
          for (const targetId of note.links) {
            if (!data.notesById.has(targetId) && !isValidDateString(targetId) && !isValidWeekString(targetId)) {
              brokenLinks.push({ sourceId: note.id, targetId });
            }
          }
          if (note.links.length === 0 && note.backlinks.length === 0) {
            orphanNotes.push({
              id: note.id,
              displayName: note.displayName,
              url: buildNoteUrl(lumenUrl, note.id),
            });
          }
        }
        return toJsonResult({ brokenLinks, orphanNotes });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  // ---- Tools: Tasks ----

  server.registerTool(
    "search_tasks",
    {
      title: "Search Tasks",
      description: "Search tasks across all notes using Lumen's task query syntax (completed:false, priority:1, date:<tomorrow, tag:work, link:note-id, note:note-id, sort:priority,date).",
      inputSchema: {
        query: z.string().optional().describe("Task query string (empty returns all tasks)."),
        limit: z.number().int().min(1).max(500).optional(),
        offset: z.number().int().min(0).optional(),
      },
      annotations: { readOnlyHint: true },
    },
    async ({ query = "", limit = 100, offset = 0 }) => {
      try {
        const data = await vault.loadVault();
        const allTasks = collectAllTasks(data.notes);
        const matched = query.trim() ? searchTasks(allTasks, query) : allTasks;
        const page = matched.slice(offset, offset + limit);
        return toJsonResult({
          query,
          total: matched.length,
          offset,
          limit,
          tasks: page.map((item) => toTaskSummary(item, lumenUrl)),
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "manage_task",
    {
      title: "Create or Update Task",
      description: "Add, complete/reopen, reschedule, reprioritize, edit text, or delete a task inside a note.",
      inputSchema: {
        noteId: z.string(),
        action: z.enum(["add", "toggle", "complete", "reopen", "schedule", "prioritize", "edit", "delete"]),
        taskIndex: z.number().int().min(0).optional().describe("Zero-based task index inside the note (from get_note or search_tasks)."),
        taskText: z.string().optional().describe("Task text (for action='add', 'edit', or matching an existing task when taskIndex is omitted)."),
        matchText: z.string().optional().describe("Substring to identify existing task when action='edit' and taskIndex is omitted."),
        completed: z.boolean().optional().describe("Initial completed state for action='add'."),
        date: z.string().nullable().optional().describe("Date for add/schedule ('today', '2026-12-24', or null to clear)."),
        priority: z.union([z.literal(1), z.literal(2), z.literal(3), z.null()]).optional().describe("Priority 1 (!!1 highest), 2 (!!2), 3 (!!3), or null."),
        tags: z.array(z.string()).optional().describe("Tags to include when action='add'."),
        section: z.string().optional().describe("Optional markdown heading to append under when action='add'."),
        expectedSha: z.string().optional(),
        commitMessage: z.string().optional(),
      },
    },
    async ({
      noteId,
      action,
      taskIndex,
      taskText,
      matchText,
      completed = false,
      date,
      priority = null,
      tags = [],
      section,
      expectedSha,
      commitMessage,
    }) => {
      try {
        const cleanId = normalizeNoteId(noteId);
        const data = await vault.loadVault({ forceRefresh: true });
        const note = data.notesById.get(cleanId);
        if (!note) throw new Error(`Note "${cleanId}" not found.`);
        const file = await vault.getNoteFile(cleanId);
        if (!file) throw new Error(`Note file "${cleanId}" not found.`);

        let nextContent = file.content;

        if (action === "add") {
          if (!taskText?.trim()) throw new Error("action='add' requires taskText.");
          const resolvedDate =
            date === undefined || date === null ? null : resolveNaturalDate(date);
          if (date && !resolvedDate) {
            throw new Error(`Could not resolve date "${date}".`);
          }
          const line = formatTaskLine({
            text: taskText.trim(),
            completed,
            priority,
            date: resolvedDate,
            tags,
          });
          nextContent = appendTaskToContent({ content: file.content, taskLine: line, section });
        } else {
          const idx = resolveTaskIndex(
            note.tasks,
            taskIndex,
            action === "edit" ? matchText : taskText,
          );
          const task = note.tasks[idx];
          if (action === "toggle") {
            nextContent = updateTaskCompletion({ content: file.content, task, completed: !task.completed });
          } else if (action === "complete") {
            nextContent = updateTaskCompletion({ content: file.content, task, completed: true });
          } else if (action === "reopen") {
            nextContent = updateTaskCompletion({ content: file.content, task, completed: false });
          } else if (action === "schedule") {
            const resolvedDate =
              date === undefined || date === null ? null : resolveNaturalDate(date);
            if (date && !resolvedDate) {
              throw new Error(`Could not resolve date "${date}".`);
            }
            nextContent = scheduleTask({ content: file.content, task, date: resolvedDate });
          } else if (action === "prioritize") {
            nextContent = prioritizeTask({ content: file.content, task, priority: priority ?? null });
          } else if (action === "edit") {
            if (!taskText?.trim()) throw new Error("action='edit' requires taskText (new text).");
            nextContent = updateTaskText({ content: file.content, task, text: taskText.trim() });
          } else {
            nextContent = deleteTask({ content: file.content, task });
          }
        }

        const result = await vault.writeNoteFile({
          id: cleanId,
          content: nextContent,
          expectedSha: expectedSha ?? file.sha,
          message: commitMessage?.trim() || `Update task (${action}) in ${cleanId}`,
        });

        return toJsonResult({
          noteId: cleanId,
          action,
          path: result.path,
          sha: result.sha,
          commitSha: result.commitSha,
          url: buildNoteUrl(lumenUrl, cleanId),
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  // ---- Tools: Templates, Embeds, Footnotes ----

  server.registerTool(
    "list_templates",
    {
      title: "List Templates",
      description: "List all template notes in the vault with their parsed metadata and input definitions.",
      annotations: { readOnlyHint: true },
    },
    async () => {
      try {
        const data = await vault.loadVault();
        const templates = data.notes
          .map((note) => {
            const tpl = extractTemplate(note);
            if (!tpl) return null;
            return {
              noteId: note.id,
              url: buildNoteUrl(lumenUrl, note.id),
              name: tpl.name,
              idPattern: tpl.id ?? null,
              inputs: tpl.inputs ?? {},
            };
          })
          .filter((t): t is NonNullable<typeof t> => t !== null);
        return toJsonResult({ total: templates.length, templates });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "create_note_from_template",
    {
      title: "Create Note from Template",
      description: "Render a Lumen template note (EJS-compatible, Workers-safe) using supplied inputs and create the resulting note.",
      inputSchema: {
        template: z.string().describe("Template note ID or template.name"),
        inputs: z.record(z.string(), z.string()).optional(),
        noteId: z.string().optional().describe("Override rendered note ID"),
        overwrite: z.boolean().optional(),
        commitMessage: z.string().optional(),
      },
    },
    async ({ template: templateRef, inputs = {}, noteId, overwrite = false, commitMessage }) => {
      try {
        const data = await vault.loadVault();
        const tplNote = data.notes.find((n) => {
          const tpl = extractTemplate(n);
          return tpl && (n.id === templateRef || tpl.name.toLowerCase() === templateRef.toLowerCase());
        });
        if (!tplNote) throw new Error(`Template "${templateRef}" not found.`);
        const tpl = extractTemplate(tplNote)!;
        const rendered = renderTemplate({ template: tpl, inputs });
        const targetId = normalizeNoteId(noteId || rendered.id);

        const result = await vault.writeNoteFile({
          id: targetId,
          content: rendered.content,
          createOnly: !overwrite,
          message: commitMessage?.trim() || `Create note ${targetId} from template "${tpl.name}"`,
        });

        return toJsonResult({
          id: targetId,
          template: tpl.name,
          path: result.path,
          sha: result.sha,
          commitSha: result.commitSha,
          url: buildNoteUrl(lumenUrl, targetId),
          content: rendered.content,
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "resolve_note_embeds",
    {
      title: "Resolve Note Embeds",
      description: "Expand all inline ![[note-id]] embed transclusions inside a note up to maxDepth.",
      inputSchema: {
        id: z.string(),
        maxDepth: z.number().int().min(1).max(5).optional(),
      },
      annotations: { readOnlyHint: true },
    },
    async ({ id, maxDepth = 3 }) => {
      try {
        const noteId = normalizeNoteId(id);
        const data = await vault.loadVault();
        const note = data.notesById.get(noteId);
        if (!note) throw new Error(`Note "${noteId}" not found.`);
        const expanded = inlineNoteEmbeds(
          note.content,
          (targetId) => data.notesById.get(targetId)?.content,
          maxDepth,
        );
        return toJsonResult({
          id: note.id,
          url: buildNoteUrl(lumenUrl, note.id),
          expandedContent: expanded,
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "get_footnotes",
    {
      title: "Get Footnotes",
      description: "List all footnotes in a note, or fetch a single footnote definition by ID.",
      inputSchema: {
        noteId: z.string(),
        footnoteId: z.string().optional(),
      },
      annotations: { readOnlyHint: true },
    },
    async ({ noteId, footnoteId }) => {
      try {
        const cleanId = normalizeNoteId(noteId);
        const data = await vault.loadVault();
        const note = data.notesById.get(cleanId);
        if (!note) throw new Error(`Note "${cleanId}" not found.`);
        if (footnoteId) {
          const content = getFootnoteContent(note.content, footnoteId);
          if (content === null) {
            return toErrorResult(new Error(`Footnote "${footnoteId}" not found in "${cleanId}".`));
          }
          return toJsonResult({ noteId: cleanId, footnoteId, content });
        }
        return toJsonResult({
          noteId: cleanId,
          footnotes: extractFootnotes(note.content),
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  // ---- Tools: Attachments ----

  server.registerTool(
    "list_attachments",
    {
      title: "List Attachments",
      description: "List non-markdown attachment files stored in the GitHub vault.",
      inputSchema: {
        limit: z.number().int().min(1).max(500).optional(),
      },
      annotations: { readOnlyHint: true },
    },
    async ({ limit = 100 }) => {
      try {
        const data = await vault.loadVault();
        return toJsonResult({
          total: data.attachments.length,
          attachments: data.attachments.slice(0, limit),
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  server.registerTool(
    "upload_attachment",
    {
      title: "Upload Attachment",
      description: "Upload a binary or text attachment file (base64-encoded) into the GitHub vault.",
      inputSchema: {
        path: z.string().describe("Relative attachment path inside the vault, e.g. 'assets/diagram.png'"),
        contentBase64: z.string().describe("Base64-encoded file bytes (or data URI)"),
        overwrite: z.boolean().optional(),
        commitMessage: z.string().optional(),
      },
    },
    async ({ path, contentBase64, overwrite = false, commitMessage }) => {
      try {
        const validatedPath = validateAttachmentPath(path, vault.config.pathPrefix);
        const result = await vault.uploadAttachment({
          path: validatedPath,
          contentBase64,
          overwrite,
          message: commitMessage?.trim() || `Upload attachment ${validatedPath}`,
        });
        return toJsonResult({
          path: result.path,
          sha: result.sha,
          commitSha: result.commitSha,
        });
      } catch (error) {
        return toErrorResult(error);
      }
    },
  );

  return server;
}
