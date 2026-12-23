import { toDateString } from "./dates";
import { removeTemplateFrontmatter } from "./frontmatter";
import { type Note, type Template, templateSchema } from "./schema";

export function extractTemplate(note: Note): Template | null {
  const parsed = templateSchema.omit({ body: true }).safeParse(note.frontmatter.template);
  if (!parsed.success) return null;
  const body = removeTemplateFrontmatter(note.content);
  return {
    ...parsed.data,
    body,
  };
}

/**
 * Workers-native EJS-compatible template renderer without eval / new Function.
 * Supports:
 * - <%= expr %> and <%- expr %> output tags
 * - Variables, dotted paths (a.b), fallback (expr || 'default'), string literals
 * - Simple conditionals: <% if (expr) { %> ... <% } else { %> ... <% } %>
 * - Special variable `cursor` (stripped to empty string when rendering headless)
 */
function evalSimpleExpr(rawExpr: string, context: Record<string, unknown>): unknown {
  const expr = rawExpr.trim();
  if (!expr) return "";

  // Handle logical OR fallback: a || 'b'
  const orParts = expr.split("||").map((p) => p.trim());
  if (orParts.length > 1) {
    for (const part of orParts) {
      const value = evalSimpleExpr(part, context);
      if (value) return value;
    }
    return "";
  }

  // Handle negation: !var
  if (expr.startsWith("!")) {
    return !evalSimpleExpr(expr.slice(1), context);
  }

  // String literal
  if (
    (expr.startsWith('"') && expr.endsWith('"')) ||
    (expr.startsWith("'") && expr.endsWith("'"))
  ) {
    return expr.slice(1, -1);
  }

  // Boolean / null / number literals
  if (expr === "true") return true;
  if (expr === "false") return false;
  if (expr === "null" || expr === "undefined") return "";
  if (/^-?\d+(\.\d+)?$/.test(expr)) return Number(expr);

  // Dotted variable lookup
  const parts = expr.split(".");
  let current: unknown = context;
  for (const part of parts) {
    if (current && typeof current === "object" && part in current) {
      current = (current as Record<string, unknown>)[part];
    } else {
      return "";
    }
  }
  return current ?? "";
}

function escapeHtml(str: string): string {
  return str
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export function renderTemplateString(
  templateStr: string,
  context: Record<string, unknown>,
): string {
  // First process simple <% if (expr) { %>...<% } else { %>...<% } %> blocks
  let result = templateStr.replace(
    /<%\s*if\s*\(([^)]+)\)\s*\{\s*%>\n?([\s\S]*?)(?:<%\s*\}\s*else\s*\{\s*%>\n?([\s\S]*?))?<%\s*\}\s*%>\n?/g,
    (_match, cond: string, truthyBranch: string, falsyBranch = "") => {
      const isTrue = Boolean(evalSimpleExpr(cond, context));
      return isTrue ? truthyBranch : falsyBranch;
    },
  );

  // Replace <%= expr %> and <%- expr %>
  result = result.replace(/<%([=-])\s*([\s\S]*?)\s*%>/g, (_match, mode: string, expr: string) => {
    if (expr.trim() === "cursor") return "";
    const value = evalSimpleExpr(expr, context);
    const str = value === undefined || value === null ? "" : String(value);
    return mode === "=" && typeof value === "string" && /[<>]/.test(str) && !expr.includes("date")
      ? escapeHtml(str)
      : str;
  });

  // Strip any remaining standalone comment/whitespace control tags
  result = result.replace(/<%#[\s\S]*?%>/g, "");

  return result;
}

export function renderTemplate({
  template,
  inputs = {},
  now = new Date(),
}: {
  template: Template;
  inputs?: Record<string, string>;
  now?: Date;
}): { id: string; content: string } {
  const todayStr = toDateString(now);
  const context: Record<string, unknown> = {
    date: todayStr,
    date_saved: todayStr,
    cursor: "",
  };

  if (template.inputs) {
    for (const [key, spec] of Object.entries(template.inputs)) {
      const provided = inputs[key];
      if (provided !== undefined && provided !== "") {
        context[key] = provided;
      } else if (spec.default !== undefined) {
        context[key] = spec.default;
      } else if (spec.required) {
        throw new Error(`Missing required template input "${key}" for template "${template.name}".`);
      } else {
        context[key] = "";
      }
    }
  }

  // Also pass through any extra caller-provided inputs
  for (const [key, value] of Object.entries(inputs)) {
    if (!(key in context)) {
      context[key] = value;
    }
  }

  const rawId = template.id ? renderTemplateString(template.id, context).trim() : String(now.getTime());
  const content = renderTemplateString(template.body, context);
  return { id: rawId || String(now.getTime()), content };
}
