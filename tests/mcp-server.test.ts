import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { InMemoryTransport } from "@modelcontextprotocol/sdk/inMemory.js";
import { describe, expect, it } from "vitest";
import { createLumenMcpServer } from "../src/mcp/server";
import { createGitHubVaultClient } from "../src/storage/github";

function createMockGitHubFetch(initialFiles: Record<string, string>) {
  const files = new Map<string, { content: string; sha: string }>();
  let shaCounter = 1;
  const nextSha = () => `sha${shaCounter++}`;
  for (const [path, content] of Object.entries(initialFiles)) {
    files.set(path, { content, sha: nextSha() });
  }
  let headCommitSha = "commit-1";
  const blobs = new Map<string, string>();
  const trees = new Map<string, Array<{ path: string; mode: string; type: string; sha: string }>>();

  const mockFetch: typeof fetch = async (input, init) => {
    const url = new URL(typeof input === "string" ? input : input.toString());
    const method = (init?.method ?? "GET").toUpperCase();
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;

    // Ref endpoint
    if (url.pathname.includes("/git/ref/heads/")) {
      return Response.json({ object: { sha: headCommitSha } });
    }
    if (url.pathname.includes("/git/refs/heads/") && method === "PATCH") {
      headCommitSha = body.sha;
      return Response.json({ object: { sha: headCommitSha } });
    }
    // Commit endpoint
    if (url.pathname.includes("/git/commits/") && method === "GET") {
      return Response.json({ sha: headCommitSha, tree: { sha: "tree-head" } });
    }
    if (url.pathname.endsWith("/git/commits") && method === "POST") {
      headCommitSha = `commit-${shaCounter++}`;
      return Response.json({ sha: headCommitSha });
    }
    // Tree endpoint
    if (url.pathname.includes("/git/trees/") && method === "GET") {
      return Response.json({
        sha: "tree-head",
        truncated: false,
        tree: Array.from(files.entries()).map(([path, entry]) => ({
          path,
          mode: "100644",
          type: "blob",
          sha: entry.sha,
        })),
      });
    }
    if (url.pathname.endsWith("/git/trees") && method === "POST") {
      const next = new Map(files);
      for (const item of body.tree as Array<{ path: string; sha: string | null }>) {
        if (item.sha === null) {
          next.delete(item.path);
        } else {
          const content = blobs.get(item.sha) ?? "";
          next.set(item.path, { content, sha: item.sha });
        }
      }
      files.clear();
      for (const [k, v] of next.entries()) files.set(k, v);
      const treeSha = `tree-${shaCounter++}`;
      trees.set(treeSha, body.tree);
      return Response.json({ sha: treeSha });
    }
    // Blobs
    if (url.pathname.includes("/git/blobs/") && method === "GET") {
      const sha = url.pathname.split("/").pop()!;
      for (const entry of files.values()) {
        if (entry.sha === sha) {
          return Response.json({
            content: Buffer.from(entry.content, "utf8").toString("base64"),
            encoding: "base64",
          });
        }
      }
      return new Response("Not found", { status: 404 });
    }
    if (url.pathname.endsWith("/git/blobs") && method === "POST") {
      const sha = nextSha();
      const decoded =
        body.encoding === "base64"
          ? Buffer.from(body.content, "base64").toString("utf8")
          : String(body.content);
      blobs.set(sha, decoded);
      return Response.json({ sha });
    }
    // Contents endpoint
    if (url.pathname.includes("/contents/")) {
      const path = decodeURIComponent(url.pathname.split("/contents/")[1]);
      if (method === "GET") {
        const entry = files.get(path);
        if (!entry) return new Response("Not found", { status: 404 });
        return Response.json({
          sha: entry.sha,
          encoding: "base64",
          content: Buffer.from(entry.content, "utf8").toString("base64"),
        });
      }
      if (method === "PUT") {
        const content = Buffer.from(body.content, "base64").toString("utf8");
        const sha = nextSha();
        files.set(path, { content, sha });
        headCommitSha = `commit-${shaCounter++}`;
        return Response.json({ content: { sha }, commit: { sha: headCommitSha } });
      }
      if (method === "DELETE") {
        if (!files.has(path)) return new Response("Not found", { status: 404 });
        files.delete(path);
        headCommitSha = `commit-${shaCounter++}`;
        return Response.json({ commit: { sha: headCommitSha } });
      }
    }

    return new Response(`Unhandled mock URL: ${method} ${url.pathname}`, { status: 500 });
  };

  return { mockFetch, files };
}

function parseToolJson(result: Awaited<ReturnType<Client["callTool"]>>) {
  const first = (result.content as Array<{ type: string; text: string }>)[0];
  return JSON.parse(first.text);
}

describe("MCP server end-to-end tool calls", () => {
  it("exposes resources and manages notes, links, tags, tasks, templates, and hardcoded URLs", async () => {
    const { mockFetch, files } = createMockGitHubFetch({
      "alpha.md": "---\ntags: [work/mcp]\n---\n# Alpha\nLinks to [[beta]] #work/mcp\n- [ ] Build server",
      "beta.md": "# Beta\nReferenced by [[alpha]].",
      "tpl-note.md":
        "---\ntemplate:\n  name: Meeting\n  id: \"meeting-<%= date %>\"\n  inputs:\n    topic:\n      name: Topic\n      type: string\n      required: true\n---\n# Meeting: <%= topic %>\n",
    });

    const vault = createGitHubVaultClient(
      {
        githubToken: "ghp_mock",
        owner: "hongkongkiwi-ai-lab",
        repo: "lumen-vault",
        branch: "main",
        pathPrefix: "",
        lumenUrl: "https://notes.example.com",
        cacheTtlMs: 0,
      },
      mockFetch,
    );

    const server = createLumenMcpServer(vault);
    const client = new Client({ name: "test-client", version: "1.0.0" });
    const [clientTransport, serverTransport] = InMemoryTransport.createLinkedPair();
    await Promise.all([server.connect(serverTransport), client.connect(clientTransport)]);

    // Stats include hardcoded lumenUrl
    const stats = parseToolJson(await client.callTool({ name: "vault_stats", arguments: {} }));
    expect(stats.lumenUrl).toBe("https://notes.example.com");
    expect(stats.totalNotes).toBe(3);

    // Get note returns /notes/<id> URL
    const alpha = parseToolJson(await client.callTool({ name: "get_note", arguments: { id: "alpha" } }));
    expect(alpha.url).toBe("https://notes.example.com/notes/alpha");
    expect(alpha.links).toEqual(["beta"]);

    // Rename note atomically rewrites backlinks
    const rename = parseToolJson(
      await client.callTool({ name: "rename_note", arguments: { oldId: "beta", newId: "gamma" } }),
    );
    expect(rename.updatedReferences).toEqual(["alpha"]);
    expect(rename.newUrl).toBe("https://notes.example.com/notes/gamma");
    expect(files.get("alpha.md")?.content).toContain("[[gamma]]");
    expect(files.has("beta.md")).toBe(false);
    expect(files.has("gamma.md")).toBe(true);

    // Rename tag across frontmatter + inline
    const retag = parseToolJson(
      await client.callTool({
        name: "rename_or_delete_tag",
        arguments: { oldTag: "work/mcp", newTag: "eng/mcp" },
      }),
    );
    expect(retag.updatedCount).toBe(1);
    expect(files.get("alpha.md")?.content).toContain("eng/mcp");

    // Manage task completion
    await client.callTool({
      name: "manage_task",
      arguments: { noteId: "alpha", action: "complete", taskIndex: 0 },
    });
    expect(files.get("alpha.md")?.content).toContain("- [x] Build server");

    // Create note from template
    const created = parseToolJson(
      await client.callTool({
        name: "create_note_from_template",
        arguments: { template: "Meeting", inputs: { topic: "Architecture" } },
      }),
    );
    expect(created.url).toContain("https://notes.example.com/notes/meeting-");
    expect(created.content).toContain("# Meeting: Architecture");

    // Syntax guide resource works
    const guide = await client.readResource({ uri: "lumen://syntax-guide" });
    expect((guide.contents[0] as { text: string }).text).toContain("Wikilinks");

    await client.close();
  });
});
