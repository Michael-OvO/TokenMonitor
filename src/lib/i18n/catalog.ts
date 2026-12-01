import { en } from "./en.js";
import type { Locale } from "./locale.js";
import type { Messages } from "./messages.js";
import { zhHans } from "./zh-Hans.js";

/**
 * One complete catalog per locale; adding a locale is one entry here plus its file.
 * Kept apart from the settings store so the float ball window can import it.
 */
export const CATALOG: Record<Locale, Messages> = {
  en,
  "zh-Hans": zhHans,
};

export function getMessages(loc: Locale): Messages {
  return CATALOG[loc];
}

/** Narrow a tag from Rust (`get_language`, `language-changed`) to a locale we ship. */
export function toLocale(tag: unknown): Locale {
  return tag === "zh-Hans" ? "zh-Hans" : "en";
}
