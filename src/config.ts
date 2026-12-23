export interface Env {
  /** Optional API key required as Authorization: Bearer <MCP_API_KEY> */
  MCP_API_KEY?: string;
  /** Default GitHub PAT / installation token with repo contents read/write */
  GITHUB_TOKEN?: string;
  /** Default GitHub repo in "owner/repo" format */
  GITHUB_REPO?: string;
  /** Default branch (defaults to "main") */
  GITHUB_BRANCH?: string;
  /** Optional subdirectory inside the repo where notes live */
  GITHUB_PATH_PREFIX?: string;
  /** Hardcoded URL to the Lumen Notes server / web app (configured in wrangler.jsonc) */
  LUMEN_URL?: string;
  /** Optional cache TTL in seconds for isolate-level vault reads (default 30) */
  CACHE_TTL_SECONDS?: string;
}

export interface VaultConfig {
  githubToken: string;
  owner: string;
  repo: string;
  branch: string;
  pathPrefix: string;
  lumenUrl: string | null;
  cacheTtlMs: number;
}

export function parseRepoSlug(slug: string): { owner: string; repo: string } {
  const cleaned = slug
    .trim()
    .replace(/^https?:\/\/github\.com\//i, "")
    .replace(/\.git$/i, "")
    .replace(/^\/+|\/+$/g, "");
  const parts = cleaned.split("/");
  if (parts.length !== 2 || !parts[0] || !parts[1]) {
    throw new Error(`Invalid GitHub repo format "${slug}". Expected "owner/repo".`);
  }
  return { owner: parts[0], repo: parts[1] };
}

export function normalizeLumenUrl(url?: string | null): string | null {
  if (!url) return null;
  const trimmed = url.trim().replace(/\/+$/, "");
  if (!trimmed) return null;
  return trimmed;
}

export function buildNoteUrl(lumenUrl: string | null, noteId: string): string | null {
  if (!lumenUrl) return null;
  const encoded = noteId
    .split("/")
    .map((segment) => encodeURIComponent(segment))
    .join("/");
  return `${lumenUrl}/notes/${encoded}`;
}

export function constantTimeEqual(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i += 1) {
    diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  }
  return diff === 0;
}

export function extractBearerToken(authHeader: string | null): string | null {
  if (!authHeader) return null;
  const match = authHeader.match(/^Bearer\s+(.+)$/i);
  return match ? match[1].trim() : null;
}

export function resolveVaultConfig(request: Request, env: Env): VaultConfig {
  const bearer = extractBearerToken(request.headers.get("authorization"));
  const headerGithubToken = request.headers.get("x-github-token")?.trim();
  const headerGithubRepo = request.headers.get("x-github-repo")?.trim();
  const headerGithubBranch = request.headers.get("x-github-branch")?.trim();
  const headerPathPrefix = request.headers.get("x-github-path-prefix")?.trim();

  const githubToken = headerGithubToken || (!env.MCP_API_KEY ? bearer : null) || env.GITHUB_TOKEN?.trim();
  if (!githubToken) {
    throw new Error(
      "Missing GitHub token. Configure GITHUB_TOKEN secret on the Worker or pass x-github-token header.",
    );
  }

  const repoSlug = headerGithubRepo || env.GITHUB_REPO?.trim();
  if (!repoSlug) {
    throw new Error(
      'Missing GitHub repo. Configure GITHUB_REPO ("owner/repo") on the Worker or pass x-github-repo header.',
    );
  }

  const { owner, repo } = parseRepoSlug(repoSlug);
  const branch = headerGithubBranch || env.GITHUB_BRANCH?.trim() || "main";
  const pathPrefix = (headerPathPrefix ?? env.GITHUB_PATH_PREFIX ?? "").trim().replace(/^\/+|\/+$/g, "");
  const lumenUrl = normalizeLumenUrl(env.LUMEN_URL ?? null);
  const ttlSec = Number(env.CACHE_TTL_SECONDS ?? "30");
  const cacheTtlMs = Number.isFinite(ttlSec) && ttlSec > 0 ? ttlSec * 1000 : 0;

  return {
    githubToken,
    owner,
    repo,
    branch,
    pathPrefix,
    lumenUrl,
    cacheTtlMs,
  };
}
