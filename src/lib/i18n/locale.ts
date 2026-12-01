/**
 * Persisted language setting. Values are BCP 47 tags so a future Traditional
 * Chinese catalog (`zh-Hant`) can be added without reinterpreting saved files.
 */
export type LanguageSetting = "auto" | "zh-Hans" | "en";
/** A language with a complete catalog. */
export type Locale = "zh-Hans" | "en";

export const SUPPORTED_LANGUAGES: readonly LanguageSetting[] = ["auto", "zh-Hans", "en"] as const;
export const DEFAULT_LANGUAGE: LanguageSetting = "auto";

/**
 * Map a system language tag to a locale we ship. Every Chinese tag, Traditional
 * ones included (zh-TW, zh-HK, zh-MO, zh-Hant-*), resolves to Simplified Chinese:
 * there is no Traditional catalog yet, and Simplified reads better for those
 * users than English. Revisit when a `zh-Hant` catalog lands.
 */
export function detectSystemLocale(navLanguage?: string | null): Locale {
  const raw =
    navLanguage !== undefined
      ? navLanguage
      : typeof navigator !== "undefined"
        ? navigator.language
        : "en";
  return typeof raw === "string" && /^zh\b/i.test(raw.trim()) ? "zh-Hans" : "en";
}

export function resolveLocale(setting: LanguageSetting, navLanguage?: string | null): Locale {
  if (setting === "zh-Hans" || setting === "en") return setting;
  return detectSystemLocale(navLanguage);
}

/** Set `<html lang>` to the resolved locale and return it. */
export function applyLanguage(setting: LanguageSetting, navLanguage?: string | null): Locale {
  const resolved = resolveLocale(setting, navLanguage);
  try {
    if (typeof document !== "undefined" && document.documentElement) {
      document.documentElement.lang = resolved;
    }
  } catch {
    // Ignore in non-DOM test environments.
  }
  return resolved;
}
