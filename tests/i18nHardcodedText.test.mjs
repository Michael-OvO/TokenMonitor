import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const repoRoot = process.cwd();

/**
 * Svelte components that have been migrated to `src/lib/i18n`.
 * Add each newly localized component here as follow-up i18n PRs land so
 * accidental hard-coded English UI copy is caught automatically by Vitest.
 */
const LOCALIZED_SVELTE_FILES = [
  "src/lib/components/settings/AppearanceSettings.svelte",
  "src/lib/components/settings/CacheWarmupSettings.svelte",
  "src/lib/components/settings/HeaderTabsSettings.svelte",
  "src/lib/components/settings/HiddenModelsSettings.svelte",
  "src/lib/components/settings/Settings.svelte",
  "src/lib/components/settings/SshHostsSettings.svelte",
  "src/lib/components/settings/TrayConfigSettings.svelte",
  "src/lib/components/PermissionDisclosure.svelte",
  "src/lib/components/DateNav.svelte",
  "src/lib/components/Footer.svelte",
  "src/lib/components/TimeTabs.svelte",
  "src/lib/components/Toggle.svelte",
  "src/App.svelte",
  "src/lib/components/Breakdown.svelte",
  "src/lib/components/Calendar.svelte",
  "src/lib/components/Chart.svelte",
  "src/lib/components/DevicesView.svelte",
  "src/lib/components/MetricsRow.svelte",
  "src/lib/components/PermissionsOnboarding.svelte",
  "src/lib/components/SetupScreen.svelte",
  "src/lib/components/SingleDeviceView.svelte",
  "src/lib/components/UpdateBanner.svelte",
  "src/lib/components/UsageBars.svelte",
];

/** Brand names and non-translatable literal tokens allowed in template text. */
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
  for (const relPath of LOCALIZED_SVELTE_FILES) {
    it(`${relPath} has no untracked hard-coded English template copy`, () => {
      const source = readFileSync(join(repoRoot, relPath), "utf8");
      expect(findHardcodedEnglishInMarkup(source)).toEqual([]);
    });
  }
});
