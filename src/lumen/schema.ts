import { z } from "zod";

export type NoteId = string;

export type NoteType = "note" | "daily" | "weekly" | "template";

export type Frontmatter = Record<string, unknown>;

export type TaskPriority = 1 | 2 | 3 | null;

export interface Task {
  completed: boolean;
  text: string;
  links: NoteId[];
  tags: string[];
  date: string | null;
  priority: TaskPriority;
  startOffset: number;
}

export interface TaskWithNote extends Task {
  note: Note;
  taskIndex: number;
}

export interface Note {
  id: NoteId;
  content: string;
  frontmatter: Frontmatter;
  title: string;
  url: string | null;
  type: NoteType;
  displayName: string;
  alias: string | null;
  pinned: boolean;
  updatedAt: number | null;
  dates: string[];
  tags: string[];
  links: NoteId[];
  tasks: Task[];
  backlinks: NoteId[];
}

export const templateInputSchema = z.object({
  name: z.string(),
  type: z.literal("string"),
  required: z.boolean().optional(),
  default: z.string().optional(),
  description: z.string().optional(),
});

export type TemplateInput = z.infer<typeof templateInputSchema>;

export const templateSchema = z.object({
  name: z.string(),
  id: z.string().optional(),
  inputs: z.record(z.string(), templateInputSchema).optional(),
  body: z.string(),
});

export type Template = z.infer<typeof templateSchema>;

export const widthSchema = z.enum(["fixed", "full"]);
export type Width = z.infer<typeof widthSchema>;

export interface Sort {
  key: string;
  direction: "asc" | "desc";
}

export interface Filter {
  key: string;
  values: string[];
  exclude: boolean;
}

export interface Query {
  fuzzy: string;
  filters: Filter[];
  sorts: Sort[];
}

export interface NoteSummary {
  id: NoteId;
  displayName: string;
  title: string;
  type: NoteType;
  alias: string | null;
  pinned: boolean;
  updatedAt: number | null;
  tags: string[];
  dates: string[];
  linksCount: number;
  backlinksCount: number;
  tasksCount: number;
  openTasksCount: number;
  frontmatter: Frontmatter;
}

export interface FootnoteEntry {
  id: string;
  content: string;
}

export interface VaultFileEntry {
  path: string;
  sha: string;
  size: number;
}

export interface VaultStats {
  totalNotes: number;
  notesByType: Record<NoteType, number>;
  pinnedNotes: number;
  totalTasks: number;
  openTasks: number;
  completedTasks: number;
  totalTags: number;
  totalLinks: number;
  brokenLinks: number;
  orphanNotes: number;
  attachmentCount: number;
}
