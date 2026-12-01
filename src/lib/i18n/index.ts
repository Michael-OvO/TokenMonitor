import { derived } from "svelte/store";
import { settings } from "../stores/settings.js";
import { CATALOG } from "./catalog.js";
import { resolveLocale, type Locale } from "./locale.js";
import type { Messages } from "./messages.js";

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
export { CATALOG, getMessages, toLocale } from "./catalog.js";

export const locale = derived<typeof settings, Locale>(settings, ($s) =>
  resolveLocale($s.language),
);

export const tr = derived<typeof locale, Messages>(locale, ($loc) => CATALOG[$loc]);
