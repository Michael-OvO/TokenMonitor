import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const repoRoot = process.cwd();

/** Every component under `src/`, so a new one is checked without being listed here. */
const SVELTE_FILES = readdirSync(join(repoRoot, "src"), { recursive: true })
  .map((file) => `src/${String(file).replaceAll("\\", "/")}`)
  .filter((file) => file.endsWith(".svelte"))
  .sort();

/**
 * Brand names and non-translatable literal tokens allowed in template text.
 * Add a token here when it reads the same in every language ("SSH", "JSON").
 */
const ALLOWED_LITERALS = new Set([
  "Cursor",
  "Claude",
  "Codex",
  "Kimi",
  "Gemini",
  "TokenMonitor",
]);

/** Remove balanced `{ ... }` Svelte template expressions so only raw markup text remains. */
function stripBracedExpressions(input) {
  let out = "";
  let depth = 0;
  let quote = null;
  for (let i = 0; i < input.length; i++) {
    const ch = input[i];
    if (quote) {
      if (ch === "\\" && i + 1 < input.length) {
        i++;
      } else if (ch === quote) {
        quote = null;
      }
      continue;
    }
    if (depth > 0 && (ch === "\"" || ch === "'" || ch === "`")) {
      quote = ch;
      continue;
    }
    if (ch === "{") {
      depth++;
      continue;
    }
    if (ch === "}" && depth > 0) {
      depth--;
      continue;
    }
    if (depth === 0) out += ch;
  }
  return out;
}

function extractMarkup(source) {
  return source
    .replace(/<script\b[^>]*>[\s\S]*?<\/script>/gi, "")
    .replace(/<style\b[^>]*>[\s\S]*?<\/style>/gi, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/<svg\b[^>]*>[\s\S]*?<\/svg>/gi, "")
    .replace(/<code\b[^>]*>[\s\S]*?<\/code>/gi, "")
    .replace(/<pre\b[^>]*>[\s\S]*?<\/pre>/gi, "");
}

function findHardcodedEnglishInMarkup(source) {
  const markup = extractMarkup(source);
  const issues = [];

  // 1. Static title="..." / aria-label="..." attributes containing English words.
  const staticAttrRe = /\b(title|aria-label)\s*=\s*"([^"]*)"/g;
  for (const match of markup.matchAll(staticAttrRe)) {
    const [, attr, value] = match;
    const trimmed = value.trim();
    if (/[A-Za-z]{2,}/.test(trimmed) && !ALLOWED_LITERALS.has(trimmed)) {
      issues.push(`${attr}="${trimmed}"`);
    }
  }

  // 2. Visible text nodes between tags after stripping `{...}` Svelte expressions.
  const withoutExpr = stripBracedExpressions(markup);
  const withoutTags = withoutExpr.replace(/<[^>]+>/g, "\n");
  for (const line of withoutTags.split(/\r?\n/)) {
    const text = line.replace(/&[a-z]+;/gi, " ").trim();
    if (!text) continue;
    if (/[A-Za-z]{2,}/.test(text) && !ALLOWED_LITERALS.has(text)) {
      issues.push(`text "${text}"`);
    }
  }

  return issues;
}

describe("i18n hard-coded English text guard", () => {
  it("finds the components", () => {
    expect(SVELTE_FILES).toContain("src/App.svelte");
    expect(SVELTE_FILES).toContain("src/lib/components/settings/Settings.svelte");
  });

  for (const relPath of SVELTE_FILES) {
    it(`${relPath} has no untracked hard-coded English template copy`, () => {
      const source = readFileSync(join(repoRoot, relPath), "utf8");
      expect(findHardcodedEnglishInMarkup(source)).toEqual([]);
    });
  }
});
