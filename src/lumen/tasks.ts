import { toString as mdastToString } from "mdast-util-to-string";
import { visit } from "unist-util-visit";
import { isValidDateString } from "./dates";
import type { NoteId, Task, TaskPriority } from "./schema";

interface MinimalListItem {
  position?: { start?: { offset?: number }; end?: { offset?: number } };
  children?: Array<{
    type: string;
    position?: { start?: { offset?: number }; end?: { offset?: number } };
  }>;
}

export function getTaskContent(node: MinimalListItem, value: string) {
  const firstContentChild = node.children?.find((child) => child.type !== "list") ?? node;
  const start = firstContentChild.position?.start?.offset;
  const end = firstContentChild.position?.end?.offset;
  const text =
    typeof start === "number" && typeof end === "number" && start < end
      ? value.slice(start, end)
      : mdastToString(firstContentChild as Parameters<typeof mdastToString>[0]);
  const trimmedText = text.replace(/^\s*\[(\s|x|X)\]\s*/, "").trim();
  return { text: trimmedText, node: firstContentChild };
}

export function getTaskLinks(node: unknown): NoteId[] {
  const noteIds = new Set<NoteId>();
  visit(node as Parameters<typeof visit>[0], (child) => {
    const anyChild = child as { type?: string; data?: { id?: unknown } };
    if (
      (anyChild.type === "wikilink" || anyChild.type === "embed") &&
      typeof anyChild.data?.id === "string"
    ) {
      noteIds.add(anyChild.data.id);
    }
  });
  return Array.from(noteIds);
}

export function getTaskTags(node: unknown): string[] {
  const tags = new Set<string>();
  visit(node as Parameters<typeof visit>[0], (child) => {
    const anyChild = child as { type?: string; data?: { name?: unknown } };
    if (anyChild.type === "tag" && typeof anyChild.data?.name === "string") {
      const parts = anyChild.data.name.split("/").filter(Boolean);
      for (let i = 0; i < parts.length; i += 1) {
        tags.add(parts.slice(0, i + 1).join("/"));
      }
    }
  });
  return Array.from(tags);
}

export function getTaskPriority(node: unknown): TaskPriority {
  let result: TaskPriority = null;
  visit(node as Parameters<typeof visit>[0], (child) => {
    const anyChild = child as { type?: string; data?: { level?: unknown } };
    if (
      anyChild.type === "priority" &&
      typeof anyChild.data?.level === "number" &&
      anyChild.data.level >= 1 &&
      anyChild.data.level <= 3
    ) {
      result = anyChild.data.level as 1 | 2 | 3;
    }
  });
  return result;
}

export function getTaskDate(links: NoteId[], text: string): string | null {
  const dateLinks = links.filter((link) => isValidDateString(link));
  if (dateLinks.length === 0) return null;
  const startsWithDate = /^\s*\[\[\d{4}-\d{2}-\d{2}\]\]/.test(text);
  return startsWithDate ? dateLinks[0] : dateLinks[dateLinks.length - 1];
}

export function removeDateFromTaskText(text: string, taskDate: string | null): string {
  if (!taskDate) return text;
  const escapedDate = taskDate.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const pattern = new RegExp(`(^|\\s)\\[\\[${escapedDate}\\]\\](\\s|$)`, "g");
  return text.replace(pattern, " ").replace(/\s+/g, " ").trim();
}

export function removePriorityFromTaskText(text: string, priority: 1 | 2 | 3): string {
  const pattern = new RegExp(`(^|\\s)!!${priority}(\\s|$)`, "g");
  return text.replace(pattern, " ").replace(/\s+/g, " ").trim();
}

export function updateTaskCompletion({
  content,
  task,
  completed,
}: {
  content: string;
  task: Task;
  completed: boolean;
}): string {
  if (task.completed === completed) return content;
  const newCheckbox = completed ? "- [x]" : "- [ ]";
  return content.slice(0, task.startOffset) + newCheckbox + content.slice(task.startOffset + 5);
}

export function updateTaskText({
  content,
  task,
  text,
}: {
  content: string;
  task: Task;
  text: string;
}): string {
  const checkboxLength = 5;
  const originalTextStart = task.startOffset + checkboxLength;
  const restOfContent = content.slice(originalTextStart);
  const newlineIndex = restOfContent.indexOf("\n");
  const originalTextEnd =
    newlineIndex === -1 ? content.length : originalTextStart + newlineIndex;
  const checkbox = content.slice(task.startOffset, originalTextStart);
  const textWithSpace = text.trim() ? ` ${text.trim()}` : "";
  return content.slice(0, task.startOffset) + checkbox + textWithSpace + content.slice(originalTextEnd);
}

export function scheduleTask({
  content,
  task,
  date,
}: {
  content: string;
  task: Task;
  date: string | null;
}): string {
  if (date === task.date) return content;

  let newText: string;
  if (task.date) {
    const startsWithDate = /^\s*\[\[\d{4}-\d{2}-\d{2}\]\]/.test(task.text);
    const datePattern = `[[${task.date}]]`;
    const index = startsWithDate
      ? task.text.indexOf(datePattern)
      : task.text.lastIndexOf(datePattern);
    if (date && index !== -1) {
      newText =
        task.text.slice(0, index) + `[[${date}]]` + task.text.slice(index + datePattern.length);
    } else {
      newText = removeDateFromTaskText(task.text, task.date);
      if (date) {
        newText = `${newText} [[${date}]]`.trim();
      }
    }
  } else {
    newText = date ? `${task.text} [[${date}]]`.trim() : task.text;
  }

  return updateTaskText({ content, task, text: newText });
}

export function prioritizeTask({
  content,
  task,
  priority,
}: {
  content: string;
  task: Task;
  priority: TaskPriority;
}): string {
  if (priority === task.priority) return content;

  let newText: string;
  if (task.priority) {
    const priorityPattern = `!!${task.priority}`;
    const index = task.text.indexOf(priorityPattern);
    if (priority && index !== -1) {
      newText =
        task.text.slice(0, index) +
        `!!${priority}` +
        task.text.slice(index + priorityPattern.length);
    } else {
      newText = removePriorityFromTaskText(task.text, task.priority);
      if (priority) {
        newText = `!!${priority} ${newText}`.trim();
      }
    }
  } else {
    newText = priority ? `!!${priority} ${task.text}`.trim() : task.text;
  }

  return updateTaskText({ content, task, text: newText });
}

export function deleteTask({ content, task }: { content: string; task: Task }): string {
  let lineStart = task.startOffset;
  while (lineStart > 0 && content[lineStart - 1] !== "\n") {
    lineStart -= 1;
  }

  const taskLine = content.slice(lineStart, task.startOffset);
  const taskIndent = taskLine.length;

  let lineEnd = task.startOffset;
  while (lineEnd < content.length && content[lineEnd] !== "\n") {
    lineEnd += 1;
  }
  if (lineEnd < content.length) {
    lineEnd += 1;
  }

  while (lineEnd < content.length) {
    let nextLineEnd = lineEnd;
    while (nextLineEnd < content.length && content[nextLineEnd] !== "\n") {
      nextLineEnd += 1;
    }
    const nextLine = content.slice(lineEnd, nextLineEnd);
    if (nextLine.trim() === "") {
      lineEnd = nextLineEnd;
      if (lineEnd < content.length) lineEnd += 1;
      continue;
    }
    const nextLineIndent = nextLine.length - nextLine.trimStart().length;
    if (nextLineIndent > taskIndent) {
      lineEnd = nextLineEnd;
      if (lineEnd < content.length) lineEnd += 1;
    } else {
      break;
    }
  }

  return content.slice(0, lineStart) + content.slice(lineEnd);
}

export function formatTaskLine({
  text,
  completed = false,
  priority = null,
  date = null,
  tags = [],
}: {
  text: string;
  completed?: boolean;
  priority?: TaskPriority;
  date?: string | null;
  tags?: string[];
}): string {
  const parts: string[] = [];
  const checkbox = completed ? "- [x]" : "- [ ]";
  parts.push(checkbox);
  if (priority) {
    parts.push(`!!${priority}`);
  }
  parts.push(text.trim());
  for (const tag of tags) {
    const normalized = tag.replace(/^#/, "").trim();
    if (normalized && !text.includes(`#${normalized}`)) {
      parts.push(`#${normalized}`);
    }
  }
  if (date && !text.includes(`[[${date}]]`)) {
    parts.push(`[[${date}]]`);
  }
  return parts.join(" ");
}

export function appendTaskToContent({
  content,
  taskLine,
  section,
}: {
  content: string;
  taskLine: string;
  section?: string;
}): string {
  const normalized = content.replace(/\r\n/g, "\n");
  if (!section) {
    const separator = normalized.length === 0 ? "" : normalized.endsWith("\n") ? "" : "\n";
    return `${normalized}${separator}${taskLine}\n`;
  }

  const targetHeading = section.replace(/^#+\s*/, "").trim().toLowerCase();
  const lines = normalized.split("\n");
  let sectionIndex = -1;
  let sectionLevel = 0;

  for (let i = 0; i < lines.length; i += 1) {
    const match = lines[i].match(/^(#+)\s+(.+)$/);
    if (!match) continue;
    if (match[2].trim().toLowerCase() === targetHeading) {
      sectionIndex = i;
      sectionLevel = match[1].length;
      break;
    }
  }

  if (sectionIndex === -1) {
    const sep = normalized.length === 0 ? "" : normalized.endsWith("\n\n") ? "" : normalized.endsWith("\n") ? "\n" : "\n\n";
    return `${normalized}${sep}## ${section.replace(/^#+\s*/, "").trim()}\n\n${taskLine}\n`;
  }

  // Insert at the end of that section (before the next heading of equal or higher level)
  let insertIndex = lines.length;
  for (let i = sectionIndex + 1; i < lines.length; i += 1) {
    const match = lines[i].match(/^(#+)\s+/);
    if (match && match[1].length <= sectionLevel) {
      insertIndex = i;
      break;
    }
  }

  // Trim trailing blank lines right before insertion point so task stays grouped in the section
  while (insertIndex > sectionIndex + 1 && lines[insertIndex - 1].trim() === "") {
    insertIndex -= 1;
  }

  lines.splice(insertIndex, 0, taskLine);
  return `${lines.join("\n")}\n`;
}
