import { fromMarkdown } from "mdast-util-from-markdown";
import { gfmTaskListItemFromMarkdown } from "mdast-util-gfm-task-list-item";
import { toString as mdastToString } from "mdast-util-to-string";
import { gfmTaskListItem } from "micromark-extension-gfm-task-list-item";
import { normalizeIdentifier } from "micromark-util-normalize-identifier";
import { normalizeUri } from "micromark-util-sanitize-uri";
import { visit } from "unist-util-visit";
import { z } from "zod";
import {
  formatDate,
  formatWeek,
  getNextBirthday,
  isValidDateString,
  isValidUnixTimestamp,
  isValidWeekString,
  toDateStringUTC,
} from "./dates";
import { parseFrontmatter } from "./frontmatter";
import {
  embed,
  embedFromMarkdown,
  priority,
  priorityFromMarkdown,
  tag,
  tagFromMarkdown,
  wikilink,
  wikilinkFromMarkdown,
} from "./remark-plugins";
import {
  type FootnoteEntry,
  type Note,
  type NoteId,
  type NoteType,
  type Task,
  templateSchema,
} from "./schema";
import { getTaskContent, getTaskDate, getTaskLinks, getTaskPriority, getTaskTags } from "./tasks";

const LEADING_EMOJI_REGEX =
  /^(?:\p{Extended_Pictographic}(?:\uFE0F|\u200D\p{Extended_Pictographic})*\s*)/u;

export function removeLeadingEmoji(str: string): string {
  return str.replace(LEADING_EMOJI_REGEX, "").trim();
}

export function expandTagHierarchy(rawTag: string): string[] {
  const parts = rawTag.split("/").filter(Boolean);
  const result: string[] = [];
  for (let i = 0; i < parts.length; i += 1) {
    result.push(parts.slice(0, i + 1).join("/"));
  }
  return result;
}

export function parseMarkdownAst(content: string) {
  return fromMarkdown(content, {
    extensions: [gfmTaskListItem(), embed(), wikilink(), tag(), priority()],
    mdastExtensions: [
      gfmTaskListItemFromMarkdown(),
      embedFromMarkdown(),
      wikilinkFromMarkdown(),
      tagFromMarkdown(),
      priorityFromMarkdown(),
    ],
  });
}

function getExtensions() {
  return {
    extensions: [gfmTaskListItem(), embed(), wikilink(), tag(), priority()],
    mdastExtensions: [
      gfmTaskListItemFromMarkdown(),
      embedFromMarkdown(),
      wikilinkFromMarkdown(),
      tagFromMarkdown(),
      priorityFromMarkdown(),
    ],
  };
}

export function parseNote(id: NoteId, content: string): Note {
  const normalizedContent = content.replace(/\r\n/g, "\n");
  const { frontmatter, content: contentWithoutFrontmatter } = parseFrontmatter(normalizedContent);
  const frontmatterLength = normalizedContent.length - contentWithoutFrontmatter.length;

  let type: NoteType = "note";
  let title = "";
  let displayName = "";
  let url: string | null = null;
  const dates = new Set<string>();
  const tags = new Set<string>();
  const links = new Set<NoteId>();
  const tasks: Task[] = [];

  const mdast = fromMarkdown(contentWithoutFrontmatter, getExtensions());

  visit(mdast, (node) => {
    const anyNode = node as {
      type: string;
      depth?: number;
      checked?: boolean | null;
      children?: Array<{ type: string; url?: string }>;
      data?: { id?: string; text?: string; name?: string };
      position?: { start?: { offset?: number }; end?: { offset?: number } };
    };

    if (anyNode.type === "heading" && anyNode.depth === 1 && !title) {
      title = mdastToString(node).trim();
      if (anyNode.children?.length === 1 && anyNode.children[0].type === "link") {
        url = anyNode.children[0].url ?? null;
      }
    }

    if ((anyNode.type === "wikilink" || anyNode.type === "embed") && anyNode.data?.id) {
      const targetId = anyNode.data.id;
      links.add(targetId);
      if (isValidDateString(targetId)) {
        dates.add(targetId);
      }
    }

    if (anyNode.type === "tag" && anyNode.data?.name) {
      for (const expanded of expandTagHierarchy(anyNode.data.name)) {
        tags.add(expanded);
      }
    }

    if (anyNode.type === "listItem" && typeof anyNode.checked === "boolean") {
      const { text: taskContent, node: taskNode } = getTaskContent(
        node as Parameters<typeof getTaskContent>[0],
        contentWithoutFrontmatter,
      );
      const taskLinks = getTaskLinks(taskNode);
      const taskTags = getTaskTags(taskNode);
      const taskDate = getTaskDate(taskLinks, taskContent);
      const taskPriority = getTaskPriority(taskNode);
      const startOffset = frontmatterLength + (anyNode.position?.start?.offset ?? 0);

      tasks.push({
        completed: anyNode.checked,
        text: taskContent,
        links: taskLinks,
        tags: taskTags,
        date: taskDate,
        priority: taskPriority,
        startOffset,
      });
    }
  });

  // Extract dates and tags from frontmatter
  for (const [key, value] of Object.entries(frontmatter)) {
    if (key === "updated_at") continue;
    if (value instanceof Date) {
      dates.add(toDateStringUTC(value));
    } else if (typeof value === "string" && isValidDateString(value)) {
      dates.add(value);
    }
  }

  if (frontmatter.birthday instanceof Date) {
    dates.add(toDateStringUTC(getNextBirthday(frontmatter.birthday)));
  } else if (typeof frontmatter.birthday === "string" && /^\d{4}-\d{2}-\d{2}$/.test(frontmatter.birthday)) {
    const parsedBirthday = new Date(frontmatter.birthday);
    if (!Number.isNaN(parsedBirthday.getTime())) {
      dates.add(toDateStringUTC(getNextBirthday(parsedBirthday)));
    }
  }

  if (frontmatter.tags !== undefined) {
    const tagListSchema = z.array(z.string().regex(/^[\p{L}\p{N}_/-]+$/u));
    const parsedTags = tagListSchema.safeParse(frontmatter.tags);
    if (parsedTags.success) {
      for (const t of parsedTags.data) {
        for (const expanded of expandTagHierarchy(t)) {
          tags.add(expanded);
        }
      }
    }
  }

  // Determine note type & display name (exact Lumen precedence)
  const parsedTemplate = templateSchema.omit({ body: true }).safeParse(frontmatter.template);
  if (isValidDateString(id)) {
    type = "daily";
    dates.add(id);
    displayName = title ? removeLeadingEmoji(title) : formatDate(id);
  } else if (isValidWeekString(id)) {
    type = "weekly";
    displayName = title ? removeLeadingEmoji(title) : formatWeek(id);
  } else if (parsedTemplate.success) {
    type = "template";
    displayName = parsedTemplate.data.name;
  } else {
    type = "note";
    if (title) {
      displayName = removeLeadingEmoji(title);
    } else if (!isValidUnixTimestamp(id)) {
      displayName = id;
    } else {
      const plainText = mdastToString(mdast).trim();
      const words = plainText ? plainText.split(/\s+/) : [];
      if (words.length > 0) {
        const preview = words.slice(0, 8).join(" ");
        displayName = words.length > 8 ? `${preview}…` : preview;
      } else {
        displayName = "Empty note";
      }
    }
  }

  let updatedAt: number | null = null;
  if (frontmatter.updated_at instanceof Date) {
    updatedAt = frontmatter.updated_at.getTime();
  } else if (typeof frontmatter.updated_at === "string") {
    const parsed = Date.parse(frontmatter.updated_at);
    if (!Number.isNaN(parsed)) {
      updatedAt = parsed;
    }
  } else if (typeof frontmatter.updated_at === "number" && Number.isFinite(frontmatter.updated_at)) {
    updatedAt = frontmatter.updated_at;
  }

  return {
    id,
    content: normalizedContent,
    frontmatter,
    title,
    url,
    type,
    displayName,
    alias: typeof frontmatter.alias === "string" ? frontmatter.alias : null,
    pinned: frontmatter.pinned === true,
    updatedAt,
    dates: Array.from(dates).sort(),
    tags: Array.from(tags).sort(),
    links: Array.from(links).sort(),
    tasks,
    backlinks: [],
  };
}

export function attachBacklinks(notes: Note[]): Note[] {
  const backlinkMap = new Map<NoteId, Set<NoteId>>();
  for (const note of notes) {
    for (const targetId of note.links) {
      if (!backlinkMap.has(targetId)) {
        backlinkMap.set(targetId, new Set());
      }
      backlinkMap.get(targetId)!.add(note.id);
    }
  }
  return notes.map((note) => ({
    ...note,
    backlinks: Array.from(backlinkMap.get(note.id) ?? []).sort(),
  }));
}

export function stripWikilinks(content: string): string {
  const replacements: Array<{ start: number; end: number; text: string }> = [];
  const mdast = fromMarkdown(content, {
    extensions: [wikilink()],
    mdastExtensions: [wikilinkFromMarkdown()],
  });

  visit(mdast, (node) => {
    const anyNode = node as {
      type: string;
      data?: { id?: string; text?: string };
      position?: { start?: { offset?: number }; end?: { offset?: number } };
    };
    if (anyNode.type !== "wikilink" || !anyNode.position?.start || !anyNode.position?.end) return;
    const targetId = anyNode.data?.id ?? "";
    let text = anyNode.data?.text;
    if (!text) {
      if (isValidDateString(targetId)) {
        text = formatDate(targetId, { alwaysIncludeYear: true });
      } else if (isValidWeekString(targetId)) {
        text = formatWeek(targetId);
      } else {
        text = targetId;
      }
    }
    replacements.push({
      start: anyNode.position.start.offset!,
      end: anyNode.position.end.offset!,
      text,
    });
  });

  replacements.sort((a, b) => b.start - a.start);
  let result = content;
  for (const r of replacements) {
    result = result.slice(0, r.start) + r.text + result.slice(r.end);
  }
  return result;
}

const WIKILINK_REGEX = /(!?)\[\[([^\]|]+)(\|[^\]]+)?\]\]/g;

export function updateWikilinks({
  fileContent,
  oldId,
  newId,
}: {
  fileContent: string;
  oldId: string;
  newId: string;
}): string {
  if (!oldId || oldId === newId) return fileContent;
  return fileContent.replace(WIKILINK_REGEX, (match, prefix: string, id: string, label?: string) => {
    if (id !== oldId) return match;
    return `${prefix}[[${newId}${label ?? ""}]]`;
  });
}

function escapeRegExp(str: string): string {
  return str.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

export function updateTag({
  fileContent,
  oldName,
  newName,
}: {
  fileContent: string;
  oldName: string;
  newName: string | null;
}): string {
  // Replace inline #oldName (and nested #oldName/child) outside word chars
  const inlineRegex = new RegExp(`(^|[\\s([,;])#${escapeRegExp(oldName)}(\\/[\\p{L}\\p{N}_/-]+)?(?=$|[^\\p{L}\\p{N}_/-])`, "gu");
  let updatedContent = fileContent.replace(inlineRegex, (_match, prefix: string, suffix?: string) => {
    if (!newName) {
      return prefix;
    }
    return `${prefix}#${newName}${suffix ?? ""}`;
  });

  // Replace in frontmatter inline tags array: tags: [a, b, c]
  const frontmatterMatch = updatedContent.match(/^---\n([\s\S]*?)\n---(?:\n|$)/);
  if (frontmatterMatch) {
    const fmBlock = frontmatterMatch[1];
    const inlineTagsRegex = /^(tags:\s*)\[(.*?)\](\s*)$/m;
    const inlineMatch = inlineTagsRegex.exec(fmBlock);
    let updatedFm = fmBlock;

    if (inlineMatch) {
      const tagsList = inlineMatch[2]
        .split(",")
        .map((t) => t.trim().replace(/^["']|["']$/g, ""))
        .filter(Boolean);
      const updatedTags = tagsList
        .map((t) => {
          if (t === oldName) return newName;
          if (t.startsWith(`${oldName}/`)) {
            return newName ? `${newName}${t.slice(oldName.length)}` : null;
          }
          return t;
        })
        .filter((t): t is string => Boolean(t));

      const uniqueTags = Array.from(new Set(updatedTags));
      updatedFm = fmBlock.replace(
        inlineTagsRegex,
        `${inlineMatch[1]}[${uniqueTags.join(", ")}]${inlineMatch[3]}`,
      );
    }

    if (updatedFm !== fmBlock) {
      updatedContent =
        `---\n${updatedFm}\n---\n` + updatedContent.slice(frontmatterMatch[0].length);
    }
  }

  return updatedContent;
}

const FOOTNOTE_DEFINITION_REGEX = /^[ \t]{0,3}\[\^([^\]]+)\]:[ \t]*(.*)$/;

function normalizeFootnoteId(id: string): string {
  return normalizeUri(normalizeIdentifier(id).toLowerCase());
}

export function getFootnoteContent(markdown: string, id: string): string | null {
  const targetId = normalizeFootnoteId(id);
  const lines = markdown.replace(/\r\n/g, "\n").split("\n");

  for (let i = 0; i < lines.length; i += 1) {
    const match = lines[i].match(FOOTNOTE_DEFINITION_REGEX);
    if (!match) continue;
    const defId = match[1];
    if (normalizeFootnoteId(defId) !== targetId) continue;

    const result: string[] = [match[2] ?? ""];
    for (let j = i + 1; j < lines.length; j += 1) {
      const line = lines[j];
      if (line.startsWith("    ")) {
        result.push(line.slice(4));
      } else if (line.startsWith("\t")) {
        result.push(line.slice(1));
      } else if (line.trim() === "") {
        result.push("");
      } else {
        break;
      }
    }
    return result.join("\n").trim() || null;
  }

  return null;
}

export function extractFootnotes(markdown: string): FootnoteEntry[] {
  const lines = markdown.replace(/\r\n/g, "\n").split("\n");
  const footnotes: FootnoteEntry[] = [];

  for (let i = 0; i < lines.length; i += 1) {
    const match = lines[i].match(FOOTNOTE_DEFINITION_REGEX);
    if (!match) continue;
    const defId = match[1];
    const result: string[] = [match[2] ?? ""];
    for (let j = i + 1; j < lines.length; j += 1) {
      const line = lines[j];
      if (line.startsWith("    ")) {
        result.push(line.slice(4));
      } else if (line.startsWith("\t")) {
        result.push(line.slice(1));
      } else if (line.trim() === "") {
        result.push("");
      } else {
        break;
      }
    }
    const content = result.join("\n").trim();
    if (content) {
      footnotes.push({ id: defId, content });
    }
  }

  return footnotes;
}

function contentToBlockquote(content: string, linePrefix: string): string {
  if (!content) return "";
  return content
    .split("\n")
    .map((line) => `${linePrefix}${line}`)
    .join("\n");
}

export function inlineNoteEmbeds(
  content: string,
  lookupNote: (id: NoteId) => string | undefined,
  maxDepth = 3,
): string {
  return inlineNoteEmbedsRecursive(content, lookupNote, 0, maxDepth, new Set());
}

function inlineNoteEmbedsRecursive(
  content: string,
  lookupNote: (id: NoteId) => string | undefined,
  currentDepth: number,
  maxDepth: number,
  visitedNotes: Set<NoteId>,
): string {
  if (currentDepth >= maxDepth) return content;

  const mdast = fromMarkdown(content, {
    extensions: [embed()],
    mdastExtensions: [embedFromMarkdown()],
  });

  const replacements: Array<{ start: number; end: number; text: string }> = [];

  visit(mdast, (node) => {
    const anyNode = node as {
      type: string;
      data?: { id?: string };
      position?: { start?: { offset?: number }; end?: { offset?: number } };
    };
    if (anyNode.type !== "embed" || !anyNode.position?.start || !anyNode.position?.end) return;

    const embedId = anyNode.data?.id ?? "";
    const embeddedRaw = lookupNote(embedId);
    if (!embeddedRaw || visitedNotes.has(embedId)) return;

    const startOffset = anyNode.position.start.offset!;
    const endOffset = anyNode.position.end.offset!;
    const lineStart = content.lastIndexOf("\n", startOffset - 1) + 1;
    const lineEndIndex = content.indexOf("\n", endOffset);
    const lineEnd = lineEndIndex === -1 ? content.length : lineEndIndex;
    const line = content.slice(lineStart, lineEnd);

    const quoteMatch = line.match(/^(\s*(?:>\s*)*)/);
    const quotePrefix = quoteMatch ? quoteMatch[1] : "";
    const lineAfterQuote = line.slice(quotePrefix.length);
    const linePrefixAfterQuote = line.slice(quotePrefix.length, startOffset - lineStart);
    const listMarkerMatch = lineAfterQuote.match(/^([-*+]|\d+\.)\s+/);
    const listMarkerLength = listMarkerMatch ? listMarkerMatch[0].length : 0;
    const hasListMarkerBeforeEmbed = listMarkerMatch && linePrefixAfterQuote.length >= listMarkerLength;
    const indentPrefix = hasListMarkerBeforeEmbed ? " ".repeat(listMarkerLength) : "";
    const prefixAfterStructure = linePrefixAfterQuote.slice(indentPrefix.length);
    const hasContentBefore = prefixAfterStructure.trim().length > 0;
    const lineSuffix = content.slice(endOffset, lineEnd);
    const hasContentAfter = /\S/.test(lineSuffix);
    const contextPrefix = `${quotePrefix}${indentPrefix}`;
    const continuationPrefix = hasContentAfter ? `${contextPrefix}` : "";

    const nextVisited = new Set(visitedNotes);
    nextVisited.add(embedId);
    const { content: embeddedBody } = parseFrontmatter(embeddedRaw);
    const processed = inlineNoteEmbedsRecursive(
      embeddedBody.trim(),
      lookupNote,
      currentDepth + 1,
      maxDepth,
      nextVisited,
    );

    const blockquoteContent = contentToBlockquote(processed, `${contextPrefix}> `);
    const breakBefore = hasContentBefore ? "\n" : "";
    const breakAfter = hasContentAfter ? "\n" : "";
    const replacementText = `${breakBefore}${blockquoteContent}${breakAfter}${continuationPrefix}`;

    let replacementStart = startOffset;
    if (hasContentBefore) {
      while (replacementStart > lineStart && /[ \t]/.test(content[replacementStart - 1])) {
        replacementStart -= 1;
      }
    }

    let replacementEnd = endOffset;
    if (hasContentAfter && !lineSuffix.trimStart().startsWith("![[")) {
      const wsMatch = lineSuffix.match(/^\s+/);
      if (wsMatch) {
        replacementEnd += wsMatch[0].length;
      }
    }

    replacements.push({ start: replacementStart, end: replacementEnd, text: replacementText });
  });

  replacements.sort((a, b) => b.start - a.start);
  let result = content;
  for (const r of replacements) {
    result = result.slice(0, r.start) + r.text + result.slice(r.end);
  }
  return result;
}
