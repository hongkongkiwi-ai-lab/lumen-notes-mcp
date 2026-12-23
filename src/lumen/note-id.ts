import type { NoteId } from "./schema";

export const NOTE_ID_REGEX = /^[0-9A-Za-z\-_'!$&()*+,;=:@ ./~]+$/;

export function generateNoteId(now = Date.now()): NoteId {
  return String(now);
}

export function isValidNoteId(id: string): boolean {
  if (!id) return false;
  if (id.startsWith("/") || id.endsWith("/")) return false;
  if (id.includes("..") || id.includes("\\") || id.includes("//")) return false;
  if (id.split("/").some((segment) => segment === "" || segment === "." || segment === "..")) {
    return false;
  }
  return NOTE_ID_REGEX.test(id);
}

export function getInvalidNoteIdCharacters(id: string): string[] {
  if (!id) return [];
  const invalid = new Set<string>();
  for (const char of id) {
    if (!NOTE_ID_REGEX.test(char)) {
      invalid.add(char);
    }
  }
  return Array.from(invalid);
}

export function normalizeNoteId(id: string): NoteId {
  return id.trim().replace(/\.md$/i, "");
}

export function noteIdToFilePath(id: NoteId, pathPrefix = ""): string {
  const normalized = normalizeNoteId(id);
  if (!isValidNoteId(normalized)) {
    const invalidChars = getInvalidNoteIdCharacters(normalized);
    throw new Error(
      `Invalid note ID "${id}".` +
        (invalidChars.length > 0
          ? ` Disallowed characters: ${invalidChars.join(" ")}.`
          : " IDs cannot be empty, start/end with '/', or contain '..' or '//'."),
    );
  }
  const cleanPrefix = pathPrefix.trim().replace(/^\/+|\/+$/g, "");
  return cleanPrefix ? `${cleanPrefix}/${normalized}.md` : `${normalized}.md`;
}

export function filePathToNoteId(filePath: string, pathPrefix = ""): NoteId | null {
  const cleanPrefix = pathPrefix.trim().replace(/^\/+|\/+$/g, "");
  let relative = filePath;
  if (cleanPrefix) {
    const prefixWithSlash = `${cleanPrefix}/`;
    if (!filePath.startsWith(prefixWithSlash)) return null;
    relative = filePath.slice(prefixWithSlash.length);
  }
  if (!relative.endsWith(".md")) return null;
  return relative.slice(0, -3);
}

export function validateAttachmentPath(path: string, pathPrefix = ""): string {
  const trimmed = path.trim().replace(/^\/+/, "");
  if (!trimmed || trimmed.includes("\\") || trimmed.includes("..") || trimmed.includes("//")) {
    throw new Error(`Invalid attachment path "${path}".`);
  }
  const segments = trimmed.split("/");
  if (segments.some((s) => s === "" || s === "." || s === "..")) {
    throw new Error(`Invalid attachment path "${path}".`);
  }
  const cleanPrefix = pathPrefix.trim().replace(/^\/+|\/+$/g, "");
  return cleanPrefix ? `${cleanPrefix}/${trimmed}` : trimmed;
}
