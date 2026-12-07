/**
 * Display formatting for amounts, tokens and times.
 *
 * Money and token counts use a fixed en-US style in every UI language on
 * purpose: the tray title is formatted in Rust (`usage/money.rs`) the same way,
 * so the popover and the menu bar never disagree. Words (relative times, and
 * later duration units) come from the `Messages` catalog the caller passes in.
 */
import type { DateParts, Messages } from "../i18n/messages.js";
import type { UsagePayload } from "../types/index.js";
import { en } from "../i18n/en.js";

const CURRENCY_SYMBOLS: Record<string, string> = {
  USD: "$",
  EUR: "€",
  GBP: "£",
  JPY: "¥",
  CNY: "¥",
};

const DEFAULT_RATES: Record<string, number> = {
  EUR: 0.92,
  GBP: 0.79,
  JPY: 149.5,
  CNY: 7.24,
};

let exchangeRates: Record<string, number> = { ...DEFAULT_RATES };
let activeCurrency = "USD";

export function setCurrency(currency: string) {
  activeCurrency = currency;
}

export function setRates(rates: Record<string, number>) {
  exchangeRates = { ...DEFAULT_RATES, ...rates };
}

export function currencySymbol(): string {
  return CURRENCY_SYMBOLS[activeCurrency] ?? "$";
}

function rateFor(currency: string): number {
  if (currency === "USD") return 1;
  return exchangeRates[currency] ?? 1;
}

export function convertCost(value: number): number {
  return value * rateFor(activeCurrency);
}

export function formatCost(value: number): string {
  const symbol = CURRENCY_SYMBOLS[activeCurrency] ?? "$";
  const converted = value * rateFor(activeCurrency);
  if (activeCurrency === "JPY") {
    return `${symbol}${Math.round(converted)}`;
  }
  return `${symbol}${converted.toFixed(2)}`;
}

/**
 * Credit / spend-limit amounts: thousands separators, and no cents when the
 * converted amount lands on a whole unit. The whole-or-not decision has to
 * happen after conversion — $70 is round, €64.40 is not.
 *
 * Mirrors `format_auto` in `src-tauri/src/usage/money.rs`, which does the same
 * job for the labels Rust builds.
 */
export function formatCreditAmount(value: number): string {
  const symbol = CURRENCY_SYMBOLS[activeCurrency] ?? "$";
  const converted = value * rateFor(activeCurrency);
  const isWhole = Math.abs(converted - Math.round(converted)) < 0.005;
  const digits = isWhole || activeCurrency === "JPY" ? 0 : 2;
  return `${symbol}${converted.toLocaleString("en-US", {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  })}`;
}

/** "$1,500–2,200": both ends in the display currency, 2 significant figures. */
export function formatCostRange(lowUsd: number, highUsd: number): string {
  const symbol = CURRENCY_SYMBOLS[activeCurrency] ?? "$";
  const rate = rateFor(activeCurrency);
  const [lo, hi] = [lowUsd, highUsd].map((v) =>
    Number((v * rate).toPrecision(2)).toLocaleString("en-US"),
  );
  return lo === hi ? `${symbol}${lo}` : `${symbol}${lo}–${hi}`;
}

export function formatModelCost(
  value: number,
  pricingAvailable: boolean | undefined,
  modelKey?: string,
  t: Messages = en,
): string {
  // The generic Cursor label reports only its known amount.
  if (modelKey === "default" && value > 0) return formatCost(value);
  // A merged model can have both priced usage and an unpriced speed variant.
  if (pricingAvailable === false) return value > 0 ? `${formatCost(value)} + N/A` : "N/A";
  if (value === 0) return t.common.free;
  return formatCost(value);
}

export function formatTokens(count: number): string {
  if (count >= 1_000_000_000) return `${(count / 1_000_000_000).toFixed(1)}B`;
  if (count >= 1_000_000) return `${(count / 1_000_000).toFixed(1)}M`;
  if (count >= 1_000) return `${Math.round(count / 1_000)}K`;
  return count.toString();
}

/**
 * Token counts on a chart axis. Ticks are round (1/2/5 × 10^k) or half of one,
 * so a trailing ".0" is noise and a half step has to keep its decimal (2.5K,
 * where formatTokens would round to 3K). Short enough for the y-axis column.
 */
export function formatAxisTokens(count: number): string {
  const units: Array<[number, string]> = [[1e9, "B"], [1e6, "M"], [1e3, "K"]];
  for (const [size, suffix] of units) {
    if (count >= size) return `${Number((count / size).toFixed(1))}${suffix}`;
  }
  return `${Number(count.toFixed(1))}`;
}

/** Short past offset from now, e.g. "5m ago" (footer, synced devices). */
export function formatTimeAgo(isoString: string, t: Messages, now = Date.now()): string {
  const seconds = Math.floor((now - new Date(isoString).getTime()) / 1000);
  if (seconds < 5) return t.time.justNow;
  if (seconds < 60) return t.time.secondsAgo(seconds);
  if (seconds < 3600) return t.time.minutesAgo(Math.floor(seconds / 60));
  return t.time.hoursAgo(Math.floor(seconds / 3600));
}

/** Keep the footer's ten-second cadence only while it shows seconds. Once it
 * shows minutes or hours, sleep until the displayed number actually changes. */
export function nextTimeAgoUpdate(ageMs: number): number | null {
  if (!Number.isFinite(ageMs)) return null;
  if (ageMs < 0) return 10_000;
  const unit = ageMs < 60_000 ? 10_000 : ageMs < 3_600_000 ? 60_000 : 3_600_000;
  return unit - ageMs % unit;
}

/** `YYYY-MM-DD` as parts, or null unless it names a real calendar date. */
function dateParts(iso: string): DateParts | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(iso);
  if (!m) return null;
  const [year, month, day] = [Number(m[1]), Number(m[2]), Number(m[3])];
  // Round-trip through UTC so month 13 or Feb 30 is rejected, not rolled over.
  const check = new Date(Date.UTC(year, month - 1, day));
  if (check.getUTCMonth() !== month - 1 || check.getUTCDate() !== day) return null;
  return { year, month, day };
}

/**
 * Date bar text for a payload, worded from `period_range`. Falls back to the
 * English `period_label` when the range is missing (a payload cached by an
 * older build); the next refresh brings the range.
 */
export function formatPeriodLabel(
  payload: Pick<UsagePayload, "period_label" | "period_range">,
  t: Messages,
): string {
  const range = payload.period_range;
  const start = range ? dateParts(range.start) : null;
  const end = range ? dateParts(range.end) : null;
  if (!range || !start || !end) return payload.period_label;
  switch (range.kind) {
    case "day":
      return t.time.dayLabel(start);
    case "span":
      return t.time.spanLabel(start, end);
    case "month":
      return t.time.monthLabel(start);
    case "year":
      return t.time.yearLabel(start.year);
    case "range":
      return t.time.rangeLabel(start, end);
    default:
      return payload.period_label;
  }
}

/** Nullable timestamp relative to `now`, e.g. "Last Checked" in Settings. */
export function formatRelativeTimestamp(
  iso: string | null,
  t: Messages,
  now: number = Date.now(),
): string {
  if (!iso) return t.time.never;
  const diff = Math.max(0, now - new Date(iso).getTime());
  if (diff < 60_000) return t.time.justNow;
  if (diff < 3_600_000) return t.time.minutesAgo(Math.floor(diff / 60_000));
  if (diff < 86_400_000) return t.time.hoursAgo(Math.floor(diff / 3_600_000));
  return t.time.daysAgo(Math.floor(diff / 86_400_000));
}

export function formatResetsIn(isoString: string | null, t: Messages = en): string {
  if (!isoString) return "";
  const ms = new Date(isoString).getTime() - Date.now();
  if (ms <= 0) return t.time.resetting;
  return t.time.resetsIn(formatDuration(ms, t));
}

export function formatDuration(ms: number, t: Messages = en): string {
  if (ms <= 0) return "";
  const u = t.time.units;
  const totalMinutes = Math.ceil(ms / 60_000);
  const units = [
    [u.w, Math.floor(totalMinutes / 10_080)],
    [u.d, Math.floor((totalMinutes % 10_080) / 1_440)],
    [u.h, Math.floor((totalMinutes % 1_440) / 60)],
    [u.m, totalMinutes % 60],
  ] as const;
  const parts = units
    .filter(([, value]) => value > 0)
    .slice(0, 3)
    .map(([unit, value]) => `${value}${unit}`);
  return t.time.joinUnits(parts);
}

export function formatRetryIn(isoString: string | null, now = Date.now(), t: Messages = en): string {
  if (!isoString) return "";
  const ms = new Date(isoString).getTime() - now;
  if (ms <= 0) return t.time.retrying;
  return t.time.retryIn(formatDuration(ms, t));
}

function hashString(value: string): number {
  let hash = 0;
  for (let i = 0; i < value.length; i += 1) {
    hash = (hash * 31 + value.charCodeAt(i)) >>> 0;
  }
  return hash;
}

// ── Device colors ──
// Palette chosen to be visually distinct from model colors and from each other.
// Deterministic: same alias always maps to the same color.
const DEVICE_COLOR_PALETTE = [
  "#6366f1", // indigo
  "#f59e0b", // amber
  "#10b981", // emerald
  "#ef4444", // red
  "#8b5cf6", // violet
  "#06b6d4", // cyan
  "#f97316", // orange
  "#ec4899", // pink
  "#14b8a6", // teal
  "#a855f7", // purple
];

export function deviceColor(alias: string): string {
  const idx = hashString(alias) % DEVICE_COLOR_PALETTE.length;
  return DEVICE_COLOR_PALETTE[idx];
}

// ── Device display names ──
// A device's raw name (`DeviceSummary.device` / a chart segment's device key)
// doubles as its identity — used for color, selection, sync, and IPC — so it is
// never mutated. These helpers derive a friendlier *display* string only:
//   • drop a trailing OS-style parenthetical, e.g. "My Mac (macOS)" → "My Mac"
//   • turn "-" into spaces, e.g. "AWS-RustDesk" → "AWS RustDesk"
// When two distinct devices would collapse to the same display string, the
// parenthetical is kept on both so they stay distinguishable.

const DEVICE_TRAILING_PARENS = /\s*\(([^()]*)\)\s*$/;
const DEVICE_HASH_SUFFIX = /(?:[-\s]+)[0-9a-fA-F]{8}$/;
const DEVICE_OS_SUFFIX = /(?:[-\s]+)(macOS|Windows|Linux)$/i;

type DeviceNameInfo = {
  base: string;
  paren: string | null;
  slugLike: boolean;
};

function normalizeDeviceIdentity(value: string): string {
  return value.replace(/\s+/g, " ").trim().toLocaleLowerCase();
}

function capitalizeFirstWord(value: string): string {
  return value.replace(/[A-Za-z]/, (letter) => letter.toLocaleUpperCase());
}

function deviceNameInfo(raw: string): DeviceNameInfo {
  const trimmed = raw.trim();
  const paren = deviceNameParen(trimmed);
  let stem = trimmed.replace(DEVICE_TRAILING_PARENS, "");
  const hadHash = DEVICE_HASH_SUFFIX.test(stem);
  stem = stem.replace(DEVICE_HASH_SUFFIX, "");
  const hadOsSuffix = !paren && DEVICE_OS_SUFFIX.test(stem);
  stem = stem.replace(DEVICE_OS_SUFFIX, "");

  const spaced = stem.replace(/-/g, " ").replace(/\s+/g, " ").trim();
  const slugLike = hadHash || hadOsSuffix;
  const base = spaced || trimmed;
  return {
    base: slugLike ? capitalizeFirstWord(base) : base,
    paren,
    slugLike,
  };
}

function deviceNameBase(raw: string): string {
  return deviceNameInfo(raw).base;
}

function deviceNameParen(raw: string): string | null {
  const inner = raw.match(DEVICE_TRAILING_PARENS)?.[1]?.trim();
  return inner ? inner : null;
}

/** Friendly display form of a single device name (no collision awareness). */
export function formatDeviceName(raw: string): string {
  return deviceNameBase(raw);
}

/** Stable key for deciding whether two raw device aliases represent one device. */
export function deviceIdentityKey(raw: string): string {
  const info = deviceNameInfo(raw);
  if (info.paren) return normalizeDeviceIdentity(raw.replace(/-/g, " "));
  return normalizeDeviceIdentity(info.base);
}

/**
 * Map each raw device name to its display name. When several distinct raw names
 * share the same base form, the parenthetical (e.g. the OS) is kept so the
 * collided devices stay distinguishable; a collided name with no parenthetical
 * falls back to its raw form.
 */
export function deviceDisplayNames(rawNames: Iterable<string>): Map<string, string> {
  const names = Array.from(new Set(rawNames));
  const baseCounts = new Map<string, number>();
  for (const raw of names) {
    const base = deviceNameBase(raw);
    baseCounts.set(base, (baseCounts.get(base) ?? 0) + 1);
  }
  const out = new Map<string, string>();
  for (const raw of names) {
    const info = deviceNameInfo(raw);
    const base = info.base;
    if ((baseCounts.get(base) ?? 0) > 1) {
      if (info.slugLike) {
        out.set(raw, base);
      } else {
        out.set(raw, info.paren ? `${base} (${info.paren})` : raw);
      }
    } else {
      out.set(raw, base);
    }
  }
  return out;
}

// ── Model colors ──
// One hue per vendor family (mirrors `detect_model_family` in
// src-tauri/src/models.rs); every model of that vendor lands somewhere inside
// that hue band. The exact spot is a deterministic hash of the key spread over
// 30 slots (5 hue nudges × 6 lightness steps), so new models never leave their
// family's colour range and need no table entry.
// ponytail: hash → slot can collide for two same-vendor models; assign slots
// in first-seen order if that ever shows up in a real chart.
const MODEL_SLOTS_PER_FAMILY = 30;
const FAMILY_HUES: readonly { readonly test: RegExp; readonly hue: number }[] = [
  { test: /claude|fable|mythos|opus|sonnet|haiku/, hue: 22 }, // warm orange
  { test: /^gpt|^o\d|codex/, hue: 207 }, // blue
  { test: /^gemini/, hue: 262 }, // indigo
  // Bare K-series ("k3", "k3-instruct") is how the Kimi Code CLI logs Moonshot
  // models (mirrors `looks_like_moonshot_k_series` in src-tauri/src/models.rs).
  { test: /^kimi|moonshot|^k\d+([. ]|$)/, hue: 318 }, // magenta
  { test: /^qwen/, hue: 345 }, // rose
  { test: /^glm/, hue: 145 }, // green
  { test: /^deepseek/, hue: 235 }, // cobalt
  { test: /^composer/, hue: 290 }, // violet
  { test: /^grok|xai/, hue: 100 }, // lime
];
// Hues ≥20° away from every family band, so an unknown vendor never reads as a
// known one. Picked per key by hash, then nudged/lightened like family models.
const UNCLAIMED_HUES = [50, 72, 122, 170, 185];

export function modelColor(key: string): string {
  // Cursor slugs look like "cursor-claude-4.5-sonnet": drop the "cursor"
  // prefix and dashes so the vendor name leads and the ^ anchors match.
  const normalized = key
    .trim()
    .toLowerCase()
    .replace(/-/g, " ")
    .replace(/^cursor\s+/, "")
    .replace(/\s+/g, " ");
  const family = FAMILY_HUES.find((f) => f.test.test(normalized));
  const hash = hashString(normalized);
  const slot = hash % MODEL_SLOTS_PER_FAMILY;
  const base = family?.hue ?? UNCLAIMED_HUES[Math.floor(hash / MODEL_SLOTS_PER_FAMILY) % UNCLAIMED_HUES.length];
  const hue = base + ((slot % 5) - 2) * 5; // −10…+10°
  const light = 42 + Math.floor(slot / 5) * 5; // 42…67 %
  return `hsl(${hue} 58% ${light}%)`;
}
