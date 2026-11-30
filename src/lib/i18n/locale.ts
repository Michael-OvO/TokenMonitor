export type LanguageSetting = "auto" | "zh" | "en";
export type Locale = "zh" | "en";

export const SUPPORTED_LANGUAGES: readonly LanguageSetting[] = ["auto", "zh", "en"] as const;
export const DEFAULT_LANGUAGE: LanguageSetting = "auto";

export function detectSystemLocale(navLanguage?: string | null): Locale {
  const raw =
    navLanguage !== undefined
      ? navLanguage
      : typeof navigator !== "undefined"
        ? navigator.language
        : "en";
  return typeof raw === "string" && /^zh\b/i.test(raw.trim()) ? "zh" : "en";
}

export function resolveLocale(setting: LanguageSetting, navLanguage?: string | null): Locale {
  if (setting === "zh" || setting === "en") return setting;
  return detectSystemLocale(navLanguage);
}

export function toBcp47Locale(loc: Locale): string {
  return loc === "zh" ? "zh-CN" : "en";
}

export function applyLanguage(setting: LanguageSetting, navLanguage?: string | null): Locale {
  const resolved = resolveLocale(setting, navLanguage);
  try {
    if (typeof document !== "undefined" && document.documentElement) {
      document.documentElement.lang = toBcp47Locale(resolved);
    }
  } catch {
    // Ignore in non-DOM test environments.
  }
  return resolved;
}

const relativeFormatters: Partial<Record<Locale, Intl.RelativeTimeFormat>> = {};

function getRelativeFormatter(loc: Locale): Intl.RelativeTimeFormat {
  let fmt = relativeFormatters[loc];
  if (!fmt) {
    fmt = new Intl.RelativeTimeFormat(toBcp47Locale(loc), {
      numeric: "always",
      style: "narrow",
    });
    relativeFormatters[loc] = fmt;
  }
  return fmt;
}

/**
 * Format a past offset in narrow locale-native units (e.g. "5m ago" / "5分钟前").
 */
export function formatRelativeUnit(
  amount: number,
  unit: "second" | "minute" | "hour" | "day",
  loc: Locale,
): string {
  return getRelativeFormatter(loc).format(-Math.abs(amount), unit);
}

/**
 * Format a nullable ISO timestamp relative to `now` (e.g. "Last Checked" in Settings).
 */
export function formatRelativeTimestamp(
  iso: string | null,
  loc: Locale,
  now: number = Date.now(),
): string {
  if (!iso) return loc === "zh" ? "从未" : "never";
  const diff = Math.max(0, now - new Date(iso).getTime());
  if (diff < 60_000) return loc === "zh" ? "刚刚" : "just now";
  if (diff < 3_600_000) return formatRelativeUnit(Math.floor(diff / 60_000), "minute", loc);
  if (diff < 86_400_000) return formatRelativeUnit(Math.floor(diff / 3_600_000), "hour", loc);
  return formatRelativeUnit(Math.floor(diff / 86_400_000), "day", loc);
}
