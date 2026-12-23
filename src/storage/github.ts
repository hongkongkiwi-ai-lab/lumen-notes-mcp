import type { VaultConfig } from "../config";
import { attachBacklinks, parseNote } from "../lumen/markdown";
import { filePathToNoteId, noteIdToFilePath, validateAttachmentPath } from "../lumen/note-id";
import type { Note, NoteId, VaultFileEntry } from "../lumen/schema";

interface GitTreeItem {
  path: string;
  mode: string;
  type: "blob" | "tree" | "commit";
  sha: string;
  size?: number;
}

interface GitTreeResponse {
  sha: string;
  tree: GitTreeItem[];
  truncated?: boolean;
}

interface CachedVault {
  expiresAt: number;
  commitSha: string;
  notes: Note[];
  notesById: Map<NoteId, Note>;
  fileShasByPath: Map<string, string>;
  attachments: VaultFileEntry[];
}

export interface FileChange {
  path: string;
  /** UTF-8 text content for text notes; null to delete the file */
  content: string | null;
}

const vaultCache = new Map<string, CachedVault>();

function cacheKey(config: VaultConfig): string {
  return `${config.owner}/${config.repo}@${config.branch}:${config.pathPrefix}`;
}

export function invalidateVaultCache(config: VaultConfig): void {
  vaultCache.delete(cacheKey(config));
}

function encodeGitHubPath(path: string): string {
  return path
    .split("/")
    .map((segment) => encodeURIComponent(segment))
    .join("/");
}

function utf8ToBase64(text: string): string {
  const bytes = new TextEncoder().encode(text);
  let binary = "";
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunkSize));
  }
  return btoa(binary);
}

function base64ToUtf8(base64: string): string {
  const clean = base64.replace(/\s+/g, "");
  const binary = atob(clean);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return new TextDecoder().decode(bytes);
}

async function mapWithConcurrency<T, R>(
  items: T[],
  limit: number,
  worker: (item: T) => Promise<R>,
): Promise<R[]> {
  const results = new Array<R>(items.length);
  let nextIndex = 0;

  async function runWorker() {
    while (nextIndex < items.length) {
      const idx = nextIndex;
      nextIndex += 1;
      results[idx] = await worker(items[idx]);
    }
  }

  const count = Math.min(limit, items.length);
  await Promise.all(Array.from({ length: count }, () => runWorker()));
  return results;
}

export interface GitHubVaultClient {
  config: VaultConfig;
  loadVault(options?: { forceRefresh?: boolean }): Promise<{
    commitSha: string;
    notes: Note[];
    notesById: Map<NoteId, Note>;
    fileShasByPath: Map<string, string>;
    attachments: VaultFileEntry[];
  }>;
  getNoteFile(id: NoteId): Promise<{ id: NoteId; path: string; sha: string; content: string } | null>;
  writeNoteFile(options: {
    id: NoteId;
    content: string;
    message: string;
    expectedSha?: string;
    createOnly?: boolean;
  }): Promise<{ path: string; sha: string; commitSha?: string }>;
  deleteNoteFile(options: {
    id: NoteId;
    message: string;
    expectedSha?: string;
  }): Promise<{ path: string; commitSha?: string }>;
  commitChanges(options: {
    changes: FileChange[];
    message: string;
  }): Promise<{ commitSha: string; changedPaths: string[] }>;
  uploadAttachment(options: {
    path: string;
    contentBase64: string;
    message: string;
    overwrite?: boolean;
  }): Promise<{ path: string; sha: string; commitSha?: string }>;
}

export function createGitHubVaultClient(
  config: VaultConfig,
  fetchImpl: typeof fetch = fetch,
): GitHubVaultClient {
  const apiBase = `https://api.github.com/repos/${encodeURIComponent(config.owner)}/${encodeURIComponent(config.repo)}`;

  async function ghRequest<T>(path: string, init: RequestInit = {}): Promise<T> {
    const response = await fetchImpl(`${apiBase}${path}`, {
      ...init,
      headers: {
        Authorization: `Bearer ${config.githubToken}`,
        Accept: "application/vnd.github+json",
        "X-GitHub-Api-Version": "2022-11-28",
        "User-Agent": "lumen-notes-mcp/0.1.0",
        ...(init.body ? { "Content-Type": "application/json" } : {}),
        ...(init.headers ?? {}),
      },
    });

    if (!response.ok) {
      let detail = response.statusText;
      try {
        const errBody = (await response.json()) as { message?: string };
        if (errBody?.message) detail = errBody.message;
      } catch {
        // Ignore JSON parse failure
      }
      const error = new Error(`GitHub API ${response.status} on ${path}: ${detail}`) as Error & {
        status?: number;
      };
      error.status = response.status;
      throw error;
    }

    if (response.status === 204) {
      return undefined as T;
    }
    return (await response.json()) as T;
  }

  async function getBranchRef(): Promise<{ commitSha: string; treeSha: string }> {
    const ref = await ghRequest<{ object: { sha: string } }>(
      `/git/ref/heads/${encodeGitHubPath(config.branch)}`,
    );
    const commitSha = ref.object.sha;
    const commit = await ghRequest<{ tree: { sha: string } }>(`/git/commits/${commitSha}`);
    return { commitSha, treeSha: commit.tree.sha };
  }

  async function fetchBlobText(sha: string): Promise<string> {
    const blob = await ghRequest<{ content: string; encoding: string }>(`/git/blobs/${sha}`);
    if (blob.encoding === "base64") {
      return base64ToUtf8(blob.content);
    }
    return blob.content;
  }

  async function loadVault({ forceRefresh = false } = {}) {
    const key = cacheKey(config);
    const cached = vaultCache.get(key);
    if (!forceRefresh && cached && cached.expiresAt > Date.now()) {
      return cached;
    }

    const { commitSha, treeSha } = await getBranchRef();
    if (!forceRefresh && cached && cached.commitSha === commitSha) {
      cached.expiresAt = Date.now() + config.cacheTtlMs;
      return cached;
    }

    const treeResp = await ghRequest<GitTreeResponse>(`/git/trees/${treeSha}?recursive=1`);
    const prefixWithSlash = config.pathPrefix ? `${config.pathPrefix}/` : "";
    const previousByPathSha = new Map<string, string>();
    if (cached) {
      for (const note of cached.notes) {
        const filePath = noteIdToFilePath(note.id, config.pathPrefix);
        const oldSha = cached.fileShasByPath.get(filePath);
        if (oldSha) {
          previousByPathSha.set(`${filePath}:${oldSha}`, note.content);
        }
      }
    }

    const markdownItems: GitTreeItem[] = [];
    const attachments: VaultFileEntry[] = [];
    const fileShasByPath = new Map<string, string>();

    for (const item of treeResp.tree) {
      if (item.type !== "blob") continue;
      if (prefixWithSlash && !item.path.startsWith(prefixWithSlash)) continue;

      fileShasByPath.set(item.path, item.sha);
      const noteId = filePathToNoteId(item.path, config.pathPrefix);
      if (noteId !== null) {
        markdownItems.push(item);
      } else {
        attachments.push({
          path: item.path,
          sha: item.sha,
          size: item.size ?? 0,
        });
      }
    }

    const rawNotes = await mapWithConcurrency(markdownItems, 12, async (item) => {
      const noteId = filePathToNoteId(item.path, config.pathPrefix)!;
      const reused = previousByPathSha.get(`${item.path}:${item.sha}`);
      const content = reused !== undefined ? reused : await fetchBlobText(item.sha);
      return parseNote(noteId, content);
    });

    const notes = attachBacklinks(rawNotes);
    const notesById = new Map<NoteId, Note>();
    for (const note of notes) {
      notesById.set(note.id, note);
    }

    const entry: CachedVault = {
      expiresAt: Date.now() + config.cacheTtlMs,
      commitSha,
      notes,
      notesById,
      fileShasByPath,
      attachments: attachments.sort((a, b) => a.path.localeCompare(b.path)),
    };

    if (config.cacheTtlMs > 0) {
      vaultCache.set(key, entry);
    }

    return entry;
  }

  async function getNoteFile(id: NoteId) {
    const filePath = noteIdToFilePath(id, config.pathPrefix);
    try {
      const file = await ghRequest<{ sha: string; content: string; encoding: string }>(
        `/contents/${encodeGitHubPath(filePath)}?ref=${encodeURIComponent(config.branch)}`,
      );
      const content =
        file.encoding === "base64" ? base64ToUtf8(file.content) : file.content;
      return { id, path: filePath, sha: file.sha, content };
    } catch (error) {
      if ((error as { status?: number }).status === 404) {
        return null;
      }
      throw error;
    }
  }

  async function writeNoteFile({
    id,
    content,
    message,
    expectedSha,
    createOnly = false,
  }: {
    id: NoteId;
    content: string;
    message: string;
    expectedSha?: string;
    createOnly?: boolean;
  }) {
    const filePath = noteIdToFilePath(id, config.pathPrefix);
    let sha = expectedSha;

    if (!sha && !createOnly) {
      const existing = await getNoteFile(id);
      if (existing) {
        sha = existing.sha;
      }
    } else if (createOnly) {
      const existing = await getNoteFile(id);
      if (existing) {
        throw new Error(`Note "${id}" already exists. Use update_note or pass overwrite=true.`);
      }
    }

    const body: Record<string, unknown> = {
      message,
      content: utf8ToBase64(content),
      branch: config.branch,
    };
    if (sha) {
      body.sha = sha;
    }

    const result = await ghRequest<{
      content: { path: string; sha: string };
      commit?: { sha: string };
    }>(`/contents/${encodeGitHubPath(filePath)}`, {
      method: "PUT",
      body: JSON.stringify(body),
    });

    invalidateVaultCache(config);
    return {
      path: result.content.path,
      sha: result.content.sha,
      commitSha: result.commit?.sha,
    };
  }

  async function deleteNoteFile({
    id,
    message,
    expectedSha,
  }: {
    id: NoteId;
    message: string;
    expectedSha?: string;
  }) {
    const filePath = noteIdToFilePath(id, config.pathPrefix);
    let sha = expectedSha;
    if (!sha) {
      const existing = await getNoteFile(id);
      if (!existing) {
        throw new Error(`Note "${id}" not found.`);
      }
      sha = existing.sha;
    }

    const result = await ghRequest<{ commit?: { sha: string } }>(
      `/contents/${encodeGitHubPath(filePath)}`,
      {
        method: "DELETE",
        body: JSON.stringify({
          message,
          sha,
          branch: config.branch,
        }),
      },
    );

    invalidateVaultCache(config);
    return {
      path: filePath,
      commitSha: result.commit?.sha,
    };
  }

  async function commitChanges({
    changes,
    message,
  }: {
    changes: FileChange[];
    message: string;
  }) {
    if (changes.length === 0) {
      throw new Error("No changes to commit.");
    }

    const { commitSha: parentCommitSha, treeSha: baseTreeSha } = await getBranchRef();

    const treeEntries = await mapWithConcurrency(changes, 8, async (change) => {
      if (change.content === null) {
        return {
          path: change.path,
          mode: "100644" as const,
          type: "blob" as const,
          sha: null,
        };
      }
      const blob = await ghRequest<{ sha: string }>("/git/blobs", {
        method: "POST",
        body: JSON.stringify({
          content: utf8ToBase64(change.content),
          encoding: "base64",
        }),
      });
      return {
        path: change.path,
        mode: "100644" as const,
        type: "blob" as const,
        sha: blob.sha,
      };
    });

    const newTree = await ghRequest<{ sha: string }>("/git/trees", {
      method: "POST",
      body: JSON.stringify({
        base_tree: baseTreeSha,
        tree: treeEntries,
      }),
    });

    const newCommit = await ghRequest<{ sha: string }>("/git/commits", {
      method: "POST",
      body: JSON.stringify({
        message,
        tree: newTree.sha,
        parents: [parentCommitSha],
      }),
    });

    await ghRequest(`/git/refs/heads/${encodeGitHubPath(config.branch)}`, {
      method: "PATCH",
      body: JSON.stringify({
        sha: newCommit.sha,
        force: false,
      }),
    });

    invalidateVaultCache(config);
    return {
      commitSha: newCommit.sha,
      changedPaths: changes.map((c) => c.path),
    };
  }

  async function uploadAttachment({
    path,
    contentBase64,
    message,
    overwrite = false,
  }: {
    path: string;
    contentBase64: string;
    message: string;
    overwrite?: boolean;
  }) {
    const safePath = validateAttachmentPath(path, config.pathPrefix);
    let existingSha: string | undefined;

    try {
      const existing = await ghRequest<{ sha: string }>(
        `/contents/${encodeGitHubPath(safePath)}?ref=${encodeURIComponent(config.branch)}`,
      );
      if (!overwrite) {
        throw new Error(`Attachment "${safePath}" already exists. Pass overwrite=true to replace.`);
      }
      existingSha = existing.sha;
    } catch (error) {
      if ((error as { status?: number }).status !== 404) {
        throw error;
      }
    }

    const body: Record<string, unknown> = {
      message,
      content: contentBase64.replace(/^data:[^;]+;base64,/, "").replace(/\s+/g, ""),
      branch: config.branch,
    };
    if (existingSha) {
      body.sha = existingSha;
    }

    const result = await ghRequest<{
      content: { path: string; sha: string };
      commit?: { sha: string };
    }>(`/contents/${encodeGitHubPath(safePath)}`, {
      method: "PUT",
      body: JSON.stringify(body),
    });

    invalidateVaultCache(config);
    return {
      path: result.content.path,
      sha: result.content.sha,
      commitSha: result.commit?.sha,
    };
  }

  return {
    config,
    loadVault,
    getNoteFile,
    writeNoteFile,
    deleteNoteFile,
    commitChanges,
    uploadAttachment,
  };
}
