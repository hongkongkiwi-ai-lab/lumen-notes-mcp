import { parse as parseYaml } from "yaml";
import type { Frontmatter } from "./schema";

export const RESERVED_FRONTMATTER_KEYS = ["pinned", "gist_id", "font", "width", "updated_at"] as const;

export const FRONTMATTER_REGEX = /^---\n([\s\S]*?)\n---(?:\n|$)/;

export function isVisibleFrontmatterEntry([key, value]: [string, unknown]): boolean {
  if ((RESERVED_FRONTMATTER_KEYS as readonly string[]).includes(key)) {
    return false;
  }
  if (Array.isArray(value) && value.length === 0) {
    return false;
  }
  if (value === undefined || value === null) {
    return false;
  }
  return true;
}

export function getVisibleFrontmatter(frontmatter: Frontmatter): Frontmatter {
  return Object.fromEntries(Object.entries(frontmatter).filter(isVisibleFrontmatterEntry));
}

export function hasVisibleFrontmatter(frontmatter: Frontmatter): boolean {
  return Object.entries(frontmatter).some(isVisibleFrontmatterEntry);
}

export function parseFrontmatter(markdown: string): {
  frontmatter: Frontmatter;
  content: string;
} {
  // Normalize CRLF for consistent frontmatter matching
  const normalized = markdown.replace(/\r\n/g, "\n");
  const match = normalized.match(FRONTMATTER_REGEX);
  if (!match) {
    return { frontmatter: {}, content: normalized };
  }

  const frontmatterYaml = match[1];
  const content = normalized.slice(match[0].length);

  try {
    const parsed = parseYaml(frontmatterYaml);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return { frontmatter: {}, content };
    }
    return { frontmatter: parsed as Frontmatter, content };
  } catch {
    return { frontmatter: {}, content };
  }
}

export function serializeYamlKey(key: string): string {
  const isSafe = /^[A-Za-z_][A-Za-z0-9_-]*$/.test(key);
  return isSafe ? key : JSON.stringify(key);
}

export function needsYamlQuoting(str: string): boolean {
  if (str === "") return true;
  if (str !== str.trim()) return true;
  if (/^[\[\]{}>|*&!%@`#?\-:,]/.test(str)) return true;
  if (/:\s/.test(str) || str.endsWith(":")) return true;
  if (/#/.test(str)) return true;
  if (/\n/.test(str)) return true;

  const lower = str.toLowerCase();
  if (["true", "false", "null", "~", "yes", "no", "on", "off"].includes(lower)) return true;
  if (/^[-+]?(\d+\.?\d*|\.\d+)([eE][-+]?\d+)?$/.test(str)) return true;
  if (/^[-+]?(\.inf|\.nan)$/i.test(str)) return true;
  if (/^\d{4}-\d{2}-\d{2}/.test(str)) return true;

  return false;
}

export function formatYamlValue(value: unknown): string {
  if (value === null || value === undefined) return "null";
  if (Array.isArray(value)) {
    return `[${value.map((v) => formatYamlValue(v)).join(", ")}]`;
  }
  if (typeof value === "object" && !(value instanceof Date)) {
    return JSON.stringify(value);
  }
  if (value instanceof Date) {
    return value.toISOString();
  }
  if (typeof value === "string") {
    return needsYamlQuoting(value) ? JSON.stringify(value) : value;
  }
  return String(value);
}

function splitYamlKeyValue(line: string): { key: string; afterColon: string } | null {
  const match = line.match(/^([^\s:][^:]*?)\s*:(.*)$/);
  if (!match) return null;
  const rawKey = match[1].trim();
  const key =
    (rawKey.startsWith('"') && rawKey.endsWith('"')) ||
    (rawKey.startsWith("'") && rawKey.endsWith("'"))
      ? rawKey.slice(1, -1)
      : rawKey;
  return { key, afterColon: match[2] };
}

function findKeyLineIndex(lines: string[], targetKey: string): number {
  return lines.findIndex((line) => splitYamlKeyValue(line)?.key === targetKey);
}

export function updateFrontmatterValue({
  content,
  properties,
}: {
  content: string;
  properties: Record<string, unknown>;
}): string {
  const normalized = content.replace(/\r\n/g, "\n");
  const match = normalized.match(FRONTMATTER_REGEX);

  if (match) {
    const frontmatterLines = match[1].split("\n");
    for (const [key, value] of Object.entries(properties)) {
      const idx = findKeyLineIndex(frontmatterLines, key);
      if (value === null || value === undefined) {
        if (idx !== -1) {
          frontmatterLines.splice(idx, 1);
          // Also remove indented continuation lines belonging to a block list/map
          while (idx < frontmatterLines.length && /^\s+/.test(frontmatterLines[idx])) {
            frontmatterLines.splice(idx, 1);
          }
        }
      } else {
        const formattedValue = formatYamlValue(value);
        if (idx !== -1) {
          const parsed = splitYamlKeyValue(frontmatterLines[idx]);
          const spacing = parsed && /^\s+/.test(parsed.afterColon) ? parsed.afterColon.match(/^\s+/)![0] : " ";
          frontmatterLines[idx] = `${serializeYamlKey(key)}:${spacing}${formattedValue}`;
          // Remove any old indented continuation lines when replacing with inline value
          while (idx + 1 < frontmatterLines.length && /^\s+/.test(frontmatterLines[idx + 1])) {
            frontmatterLines.splice(idx + 1, 1);
          }
        } else {
          frontmatterLines.push(`${serializeYamlKey(key)}: ${formattedValue}`);
        }
      }
    }

    const remainingBody = normalized.slice(match[0].length);
    const nonEmptyLines = frontmatterLines.filter((l) => l.trim() !== "");
    if (nonEmptyLines.length === 0) {
      return remainingBody.replace(/^\n+/, "");
    }
    return `---\n${frontmatterLines.join("\n")}\n---\n${remainingBody}`;
  }

  const entries = Object.entries(properties).filter(([, v]) => v !== null && v !== undefined);
  if (entries.length === 0) {
    return normalized;
  }
  const block = entries.map(([k, v]) => `${serializeYamlKey(k)}: ${formatYamlValue(v)}`).join("\n");
  const separator = normalized.length > 0 ? "\n" : "";
  return `---\n${block}\n---\n${separator}${normalized}`;
}

export function updateFrontmatterKey({
  content,
  oldKey,
  newKey,
}: {
  content: string;
  oldKey: string;
  newKey: string;
}): string {
  const trimmedNewKey = newKey.trim();
  if (!trimmedNewKey || trimmedNewKey === oldKey) return content;

  const normalized = content.replace(/\r\n/g, "\n");
  const match = normalized.match(FRONTMATTER_REGEX);
  if (!match) return normalized;

  const lines = match[1].split("\n");
  const oldIndex = findKeyLineIndex(lines, oldKey);
  if (oldIndex === -1) return normalized;

  const parsed = splitYamlKeyValue(lines[oldIndex]);
  if (!parsed) return normalized;

  const existingKeys = new Set(
    lines
      .map((line) => splitYamlKeyValue(line)?.key)
      .filter((k): k is string => Boolean(k)),
  );

  let finalNewKey = trimmedNewKey;
  let suffix = 1;
  while (existingKeys.has(finalNewKey) && finalNewKey !== oldKey) {
    finalNewKey = `${trimmedNewKey}${suffix}`;
    suffix += 1;
  }

  lines[oldIndex] = `${serializeYamlKey(finalNewKey)}:${parsed.afterColon}`;
  const remainingBody = normalized.slice(match[0].length);
  return `---\n${lines.join("\n")}\n---\n${remainingBody}`;
}

export function removeTemplateFrontmatter(content: string): string {
  const normalized = content.replace(/\r\n/g, "\n");
  const match = normalized.match(FRONTMATTER_REGEX);
  if (!match) return normalized;

  const lines = match[1].split("\n");
  const templateStart = lines.findIndex((line) => line.startsWith("template:"));
  if (templateStart === -1) return normalized;

  let templateEnd = templateStart + 1;
  while (templateEnd < lines.length && (lines[templateEnd].startsWith(" ") || lines[templateEnd].startsWith("\t"))) {
    templateEnd += 1;
  }

  const remaining = [...lines.slice(0, templateStart), ...lines.slice(templateEnd)];
  const body = normalized.slice(match[0].length);
  if (remaining.every((l) => l.trim() === "")) {
    return body.replace(/^\n+/, "");
  }
  return `---\n${remaining.join("\n")}\n---\n${body}`;
}
