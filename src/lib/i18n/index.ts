import { derived } from "svelte/store";
import { settings } from "../stores/settings.js";
import { en } from "./en.js";
import { resolveLocale, type Locale } from "./locale.js";
import type { Messages } from "./messages.js";
import { zhHans } from "./zh-Hans.js";

export {
  DEFAULT_LANGUAGE,
  SUPPORTED_LANGUAGES,
  applyLanguage,
  detectSystemLocale,
  resolveLocale,
  type LanguageSetting,
  type Locale,
} from "./locale.js";
export type { Messages } from "./messages.js";

/** One complete catalog per locale; adding a locale is one entry here plus its file. */
export const CATALOG: Record<Locale, Messages> = {
  en,
  "zh-Hans": zhHans,
};

export const locale = derived<typeof settings, Locale>(settings, ($s) =>
  resolveLocale($s.language),
);

export const tr = derived<typeof locale, Messages>(locale, ($loc) => CATALOG[$loc]);

export function getMessages(loc: Locale): Messages {
  return CATALOG[loc];
}
