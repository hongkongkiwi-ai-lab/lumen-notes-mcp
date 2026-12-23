import { Searcher } from "fast-fuzzy";
import { resolveRelativeDate } from "./dates";
import type { Filter, Note, Query, Sort, TaskWithNote } from "./schema";

const QUALIFIER_REGEX = /(?<exclude>-)?(?<key>[\w-]+):(?<value>"[^"]+"|[^\s]+)/g;

export function getSortDirection(key: string, direction?: string): "asc" | "desc" {
  if (direction === "asc") return "asc";
  if (direction === "desc") return "desc";
  if (["tags", "links", "backlinks", "updated_at"].includes(key)) return "desc";
  return "asc";
}

export function parseQuery(query: string): Query {
  const sorts: Sort[] = [];
  const filters: Filter[] = [];

  for (const match of query.matchAll(QUALIFIER_REGEX)) {
    if (!match.groups) continue;
    const key = match.groups.key;
    const rawValue = match.groups.value;
    const exclude = Boolean(match.groups.exclude);

    if (key === "sort") {
      const sortValues = rawValue.split(",");
      for (const sortValue of sortValues) {
        const [sortKey, sortDirection] = sortValue.split(":");
        if (sortKey) {
          sorts.push({ key: sortKey, direction: getSortDirection(sortKey, sortDirection) });
        }
      }
      continue;
    }

    let values = [rawValue];
    if (rawValue.startsWith('"') && rawValue.endsWith('"')) {
      values = [rawValue.slice(1, -1)];
    } else if (rawValue.includes(",")) {
      values = rawValue.split(",");
    }
    values = values.map((v) => v.trim()).filter(Boolean);
    if (values.length > 0) {
      filters.push({ key, values, exclude });
    }
  }

  const fuzzy = query.replace(QUALIFIER_REGEX, "").trim();
  return { fuzzy, filters, sorts };
}

export function isInRange(value: string | number, range: string): boolean {
  if (typeof value === "number") {
    if (range.startsWith(">=")) return value >= Number(range.slice(2));
    if (range.startsWith("<=")) return value <= Number(range.slice(2));
    if (range.startsWith(">")) return value > Number(range.slice(1));
    if (range.startsWith("<")) return value < Number(range.slice(1));
    return value === Number(range);
  }

  const normalized = value.toString();
  if (range.startsWith(">=")) return normalized >= resolveRelativeDate(range.slice(2));
  if (range.startsWith("<=")) return normalized <= resolveRelativeDate(range.slice(2));
  if (range.startsWith(">")) return normalized > resolveRelativeDate(range.slice(1));
  if (range.startsWith("<")) return normalized < resolveRelativeDate(range.slice(1));
  return normalized === resolveRelativeDate(range);
}

function testNoteFilter(filter: Filter, note: Note): boolean {
  const { frontmatter } = note;
  let value = false;

  switch (filter.key) {
    case "id":
      value = filter.values.includes(note.id);
      break;
    case "title":
      value = filter.values.some((v) => note.title.toLowerCase().includes(v.toLowerCase()));
      break;
    case "tag":
    case "tags":
      value = filter.values.some((v) => note.tags.includes(v));
      break;
    case "date":
      value = filter.values.some((v) =>
        note.dates.some((date) => isInRange(date, v)),
      );
      break;
    case "dates":
      value = filter.values.some((v) => isInRange(note.dates.length, v));
      break;
    case "link":
      value = filter.values.some((v) => note.links.includes(v));
      break;
    case "links":
      value = filter.values.some((v) => isInRange(note.links.length, v));
      break;
    case "backlink":
      value = filter.values.some((v) => note.backlinks.includes(v));
      break;
    case "backlinks":
      value = filter.values.some((v) => isInRange(note.backlinks.length, v));
      break;
    case "task":
      value = filter.values.some((v) =>
        note.tasks.some((t) =>
          v === "open" ? !t.completed : v === "completed" ? t.completed : t.text.toLowerCase().includes(v.toLowerCase()),
        ),
      );
      break;
    case "tasks":
      value = filter.values.some((v) =>
        isInRange(note.tasks.filter((t) => !t.completed).length, v),
      );
      break;
    case "type":
      value = filter.values.includes(note.type);
      break;
    case "pinned":
      value = filter.values.some((v) => String(note.pinned) === v.toLowerCase());
      break;
    case "has":
      value = filter.values.some((v) => {
        switch (v) {
          case "title":
            return Boolean(note.title);
          case "tag":
          case "tags":
            return note.tags.length > 0;
          case "date":
          case "dates":
            return note.dates.length > 0;
          case "link":
          case "links":
            return note.links.length > 0;
          case "backlink":
          case "backlinks":
            return note.backlinks.length > 0;
          case "task":
          case "tasks":
            return note.tasks.some((t) => !t.completed);
          default:
            return v in frontmatter && frontmatter[v] !== null && frontmatter[v] !== undefined;
        }
      });
      break;
    case "no":
      value = filter.values.some((v) => {
        switch (v) {
          case "title":
            return !note.title;
          case "tag":
          case "tags":
            return note.tags.length === 0;
          case "date":
          case "dates":
            return note.dates.length === 0;
          case "link":
          case "links":
            return note.links.length === 0;
          case "backlink":
          case "backlinks":
            return note.backlinks.length === 0;
          case "task":
          case "tasks":
            return note.tasks.filter((t) => !t.completed).length === 0;
          default:
            return !(v in frontmatter) || frontmatter[v] === null || frontmatter[v] === undefined;
        }
      });
      break;
    default:
      value = filter.values.some((v) => {
        if (!(filter.key in frontmatter)) return false;
        const prop = frontmatter[filter.key];
        if (typeof prop === "number") {
          return isInRange(prop, v);
        }
        return String(prop).toLowerCase().includes(v.toLowerCase());
      });
      break;
  }

  return filter.exclude ? !value : value;
}

export function filterNotes(notes: Note[], filters: Filter[]): Note[] {
  if (filters.length === 0) return notes;
  return notes.filter((note) => filters.every((filter) => testNoteFilter(filter, note)));
}

const collator = new Intl.Collator(undefined, {
  sensitivity: "base",
  numeric: true,
  ignorePunctuation: true,
});

export function sortNotes(notes: Note[], sorts: Sort[]): Note[] {
  if (sorts.length === 0) return notes;
  return [...notes].sort((a, b) => {
    for (const sort of sorts) {
      let compareResult = 0;

      switch (sort.key) {
        case "id":
          compareResult = collator.compare(a.id, b.id);
          break;
        case "title":
          compareResult = collator.compare(a.displayName, b.displayName);
          break;
        case "tags":
          compareResult = a.tags.length - b.tags.length;
          break;
        case "links":
          compareResult = a.links.length - b.links.length;
          break;
        case "backlinks":
          compareResult = a.backlinks.length - b.backlinks.length;
          break;
        case "tasks":
          compareResult =
            a.tasks.filter((t) => !t.completed).length -
            b.tasks.filter((t) => !t.completed).length;
          break;
        case "updated_at": {
          const aTime = a.updatedAt ?? 0;
          const bTime = b.updatedAt ?? 0;
          compareResult = aTime - bTime;
          break;
        }
        default: {
          const aVal = a.frontmatter[sort.key];
          const bVal = b.frontmatter[sort.key];
          const aHas = aVal !== undefined && aVal !== null;
          const bHas = bVal !== undefined && bVal !== null;
          if (!aHas && !bHas) continue;
          if (!aHas) return 1;
          if (!bHas) return -1;
          if (typeof aVal === "number" && typeof bVal === "number") {
            compareResult = aVal - bVal;
          } else {
            compareResult = collator.compare(String(aVal), String(bVal));
          }
          break;
        }
      }

      if (compareResult !== 0) {
        return sort.direction === "desc" ? -compareResult : compareResult;
      }
    }
    return 0;
  });
}

export function searchNotes(notes: Note[], queryString: string): Note[] {
  const query = parseQuery(queryString);
  let results = filterNotes(notes, query.filters);

  if (query.fuzzy) {
    const searcher = new Searcher(results, {
      keySelector: (note) => [
        note.id,
        note.displayName,
        note.title,
        note.alias ?? "",
        note.tags.join(" "),
        note.content,
      ],
      threshold: 0.4,
    });
    results = searcher.search(query.fuzzy);
  }

  if (query.sorts.length > 0) {
    results = sortNotes(results, query.sorts);
  }

  return results;
}

function testTaskFilter(filter: Filter, task: TaskWithNote): boolean {
  let value = false;

  switch (filter.key) {
    case "completed":
      value = filter.values.includes(String(task.completed));
      break;
    case "priority":
      value = filter.values.some((v) =>
        task.priority !== null && isInRange(task.priority, v),
      );
      break;
    case "date":
      value = filter.values.some((v) => (task.date ? isInRange(task.date, v) : false));
      break;
    case "tag":
    case "tags":
      value = filter.values.some((v) => task.tags.includes(v));
      break;
    case "link":
      value = filter.values.some((v) => task.links.includes(v));
      break;
    case "links":
      value = filter.values.some((v) => isInRange(task.links.length, v));
      break;
    case "note":
      value = filter.values.includes(task.note.id);
      break;
    case "type":
      value = filter.values.includes(task.note.type);
      break;
    case "has":
      value = filter.values.some((v) => {
        switch (v) {
          case "date":
            return Boolean(task.date);
          case "priority":
            return task.priority !== null;
          case "tag":
          case "tags":
            return task.tags.length > 0;
          case "link":
          case "links":
            return task.links.length > 0;
          default:
            return false;
        }
      });
      break;
    case "no":
      value = filter.values.some((v) => {
        switch (v) {
          case "date":
            return !task.date;
          case "priority":
            return task.priority === null;
          case "tag":
          case "tags":
            return task.tags.length === 0;
          case "link":
          case "links":
            return task.links.length === 0;
          default:
            return false;
        }
      });
      break;
    default:
      value = false;
      break;
  }

  return filter.exclude ? !value : value;
}

export function filterTasks(tasks: TaskWithNote[], filters: Filter[]): TaskWithNote[] {
  if (filters.length === 0) return tasks;
  return tasks.filter((task) => filters.every((filter) => testTaskFilter(filter, task)));
}

export function sortTasks(tasks: TaskWithNote[], sorts: Sort[]): TaskWithNote[] {
  if (sorts.length === 0) return tasks;
  return [...tasks].sort((a, b) => {
    for (const sort of sorts) {
      let compareResult = 0;

      switch (sort.key) {
        case "completed":
          compareResult = Number(a.completed) - Number(b.completed);
          break;
        case "date":
          if (a.date === null && b.date === null) compareResult = 0;
          else if (a.date === null) return 1;
          else if (b.date === null) return -1;
          else compareResult = a.date.localeCompare(b.date);
          break;
        case "priority":
          if (a.priority === null && b.priority === null) compareResult = 0;
          else if (a.priority === null) return 1;
          else if (b.priority === null) return -1;
          else compareResult = a.priority - b.priority;
          break;
        case "note":
          compareResult = collator.compare(a.note.displayName, b.note.displayName);
          break;
        case "text":
          compareResult = collator.compare(a.text, b.text);
          break;
        default:
          break;
      }

      if (compareResult !== 0) {
        return sort.direction === "desc" ? -compareResult : compareResult;
      }
    }
    return 0;
  });
}

export function searchTasks(tasks: TaskWithNote[], queryString: string): TaskWithNote[] {
  const query = parseQuery(queryString);
  let results = filterTasks(tasks, query.filters);
  if (query.fuzzy) {
    const searcher = new Searcher(results, {
      keySelector: (t) => [t.text, t.note.displayName, t.tags.join(" ")],
      threshold: 0.4,
    });
    results = searcher.search(query.fuzzy);
  }
  if (query.sorts.length > 0) {
    results = sortTasks(results, query.sorts);
  }
  return results;
}
