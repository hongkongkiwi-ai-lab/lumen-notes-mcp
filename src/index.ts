import { WebStandardStreamableHTTPServerTransport } from "@modelcontextprotocol/sdk/server/webStandardStreamableHttp.js";
import {
  constantTimeEqual,
  type Env,
  extractBearerToken,
  normalizeLumenUrl,
  resolveVaultConfig,
} from "./config";
import { createLumenMcpServer } from "./mcp/server";
import { createGitHubVaultClient } from "./storage/github";

const CORS_HEADERS: Record<string, string> = {
  "Access-Control-Allow-Origin": "*",
  "Access-Control-Allow-Methods": "GET, POST, DELETE, OPTIONS",
  "Access-Control-Allow-Headers":
    "Content-Type, Authorization, Mcp-Session-Id, MCP-Protocol-Version, x-github-token, x-github-repo, x-github-branch, x-github-path-prefix",
  "Access-Control-Expose-Headers": "Mcp-Session-Id, MCP-Protocol-Version",
};

function withCors(response: Response): Response {
  const headers = new Headers(response.headers);
  for (const [key, value] of Object.entries(CORS_HEADERS)) {
    headers.set(key, value);
  }
  return new Response(response.body, {
    status: response.status,
    statusText: response.statusText,
    headers,
  });
}

function isAuthorized(request: Request, env: Env): boolean {
  const requiredKey = env.MCP_API_KEY?.trim();
  if (!requiredKey) return true;
  const presented = extractBearerToken(request.headers.get("authorization"));
  if (!presented) return false;
  return constantTimeEqual(presented, requiredKey);
}

export default {
  async fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    const url = new URL(request.url);

    if (url.pathname === "/health" || url.pathname === "/") {
      return withCors(
        Response.json({
          name: "lumen-notes-mcp",
          status: "ok",
          endpoint: "/mcp",
          lumenUrl: normalizeLumenUrl(env.LUMEN_URL ?? null),
          repoConfigured: Boolean(env.GITHUB_REPO?.trim()),
          authRequired: Boolean(env.MCP_API_KEY?.trim()),
        }),
      );
    }

    if (url.pathname !== "/mcp") {
      return withCors(
        Response.json({ error: "Not found. Use /mcp for MCP requests." }, { status: 404 }),
      );
    }

    if (request.method === "OPTIONS") {
      return new Response(null, { status: 204, headers: CORS_HEADERS });
    }

    if (!isAuthorized(request, env)) {
      return withCors(Response.json({ error: "Unauthorized" }, { status: 401 }));
    }

    let config;
    try {
      config = resolveVaultConfig(request, env);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      return withCors(Response.json({ error: message }, { status: 400 }));
    }

    const vault = createGitHubVaultClient(config);
    const server = createLumenMcpServer(vault);
    const transport = new WebStandardStreamableHTTPServerTransport({
      sessionIdGenerator: undefined,
      enableJsonResponse: true,
    });

    await server.connect(transport);
    try {
      const response = await transport.handleRequest(request);
      return withCors(response);
    } finally {
      if (request.method !== "GET") {
        ctx.waitUntil(
          Promise.allSettled([transport.close(), server.close()]).then(() => undefined),
        );
      }
    }
  },
};
