import {
  getRateLimitExpiredWindowGraceMs,
  getRateLimitFallbackWindow,
  isRateLimitMissingMetadataError,
  isRateLimitProvider,
} from "../providerMetadata.js";
import { formatResetsIn, formatRetryIn } from "../utils/format.js";
import type {
  ProviderRateLimits,
  RateLimitWindow,
  UsageLimitReset,
  UsageLimitResets,
} from "../types/index.js";
import type { Messages } from "../i18n/messages.js";
import { en } from "../i18n/en.js";

export type ProviderRateLimitViewState = "ready" | "error" | "empty" | "idle";

function resetAtMs(resetsAt: string | null): number | null {
  if (!resetsAt) return null;
  const ms = new Date(resetsAt).getTime();
  return Number.isFinite(ms) ? ms : null;
}

function isExpiredProviderWindow(
  rateLimits: ProviderRateLimits | null | undefined,
  resetsAt: string | null,
  now: number,
): boolean {
  if (!rateLimits || !isRateLimitProvider(rateLimits.provider)) return false;
  if (providerHasActiveCooldown(rateLimits, now)) return false;

  const resetMs = resetAtMs(resetsAt);
  if (resetMs === null) return false;

  const graceMs = getRateLimitExpiredWindowGraceMs(rateLimits.provider);
  return graceMs > 0 && resetMs + graceMs <= now;
}

export interface ResetTimelineMarker {
  /** True position along the strip, inside its end margins. */
  leftPct: number;
  /** Where the dot is drawn: nudged right of `leftPct` when a neighbour is too close. */
  dotPct: number;
  /** "Oct 5". */
  dateLabel: string;
  /** Compact countdown: "11d", "18h", "40m". */
  leftLabel: string;
  /** Expires within three days. */
  urgent: boolean;
  /** Native tooltip text. */
  title: string;
}

export interface ResetTimelineLayout {
  available: number;
  /** Countdown to the soonest expiry, for the row header; null with no live resets. */
  nextLeftLabel: string | null;
  horizonDays: number;
  /** Week boundaries along the strip, 0..100, excluding the ends. */
  weekTickPcts: number[];
  /** One per live reset, soonest first; the chips below the strip follow the same order. */
  markers: ResetTimelineMarker[];
}

const DAY_MS = 86_400_000;
const HOUR_MS = 3_600_000;
const MINUTE_MS = 60_000;
const MIN_HORIZON_DAYS = 28;
const URGENT_DAYS = 3;
/** Dots closer than this (percent of the strip) would touch, so the later one is nudged right. */
const MIN_DOT_GAP_PCT = 4;
/** Margin kept free at both ends of the strip so a dot never sits on the rounded corner of a
 * chip clamped at the edge, and its leader can stay vertical. */
const STRIP_PAD_PCT = 4;

/** One coarse unit, rounded up so a reset never reads as already gone: "11d", "18h", "40m". */
export function formatCompactTimeLeft(ms: number, t: Messages = en): string {
  const u = t.time.units;
  if (ms >= DAY_MS) return `${Math.ceil(ms / DAY_MS)}${u.d}`;
  if (ms >= HOUR_MS) return `${Math.ceil(ms / HOUR_MS)}${u.h}`;
  return `${Math.max(1, Math.ceil(ms / MINUTE_MS))}${u.m}`;
}

function dateFormats(t: Messages) {
  return {
    shortDate: new Intl.DateTimeFormat(t.time.intlLocale, { month: "short", day: "numeric" }),
    fullDateTime: new Intl.DateTimeFormat(t.time.intlLocale, {
      month: "short",
      day: "numeric",
      hour: "numeric",
      minute: "2-digit",
    }),
  };
}

/**
 * Lay the still-valid usage-limit resets on a strip from today to the last
 * expiry rounded up to whole weeks, never under four. Every reset keeps its
 * own dot (nudged apart when two would touch) and its own chip with date
 * and countdown, in the same order. Null when the provider reports no
 * resets at all.
 */
export function resetTimelineLayout(
  resets: UsageLimitResets | null | undefined,
  now = Date.now(),
  t: Messages = en,
): ResetTimelineLayout | null {
  if (!resets) return null;
  const { shortDate, fullDateTime } = dateFormats(t);
  const live = resets.resets
    .map((reset) => ({ reset, expiresMs: resetAtMs(reset.expiresAt) }))
    .filter(
      (entry): entry is { reset: UsageLimitReset; expiresMs: number } =>
        entry.expiresMs !== null && entry.expiresMs > now,
    )
    .sort((a, b) => a.expiresMs - b.expiresMs);

  const lastDays = live.length > 0 ? (live[live.length - 1].expiresMs - now) / DAY_MS : 0;
  const horizonDays = Math.max(MIN_HORIZON_DAYS, Math.ceil(lastDays / 7) * 7);
  const pctOf = (days: number) =>
    STRIP_PAD_PCT + (Math.min(days, horizonDays) / horizonDays) * (100 - 2 * STRIP_PAD_PCT);
  const weekTickPcts: number[] = [];
  for (let day = 7; day < horizonDays; day += 7) weekTickPcts.push(pctOf(day));

  let previousDotPct = -Infinity;
  const markers = live.map(({ reset, expiresMs }) => {
    const daysLeft = (expiresMs - now) / DAY_MS;
    const leftPct = pctOf(daysLeft);
    const dotPct = Math.min(100 - STRIP_PAD_PCT, Math.max(leftPct, previousDotPct + MIN_DOT_GAP_PCT));
    previousDotPct = dotPct;
    const grantedMs = resetAtMs(reset.grantedAt);
    const title = [
      reset.title ?? t.rateLimits.resetChipTitle,
      t.rateLimits.expires(fullDateTime.format(expiresMs)),
      grantedMs !== null ? t.rateLimits.granted(shortDate.format(grantedMs)) : null,
    ]
      .filter(Boolean)
      .join(" · ");
    return {
      leftPct,
      dotPct,
      dateLabel: shortDate.format(expiresMs),
      leftLabel: formatCompactTimeLeft(expiresMs - now, t),
      urgent: daysLeft <= URGENT_DAYS,
      title,
    };
  });

  // The count is the provider's as of the last probe; a reset it listed that
  // has since expired is no longer available, even if no probe has run since.
  const expired = resets.resets.filter((reset) => {
    const expiresMs = resetAtMs(reset.expiresAt);
    return expiresMs !== null && expiresMs <= now;
  }).length;
  return {
    available: Math.max(0, resets.available - expired),
    nextLeftLabel: markers.length > 0 ? markers[0].leftLabel : null,
    horizonDays,
    weekTickPcts,
    markers,
  };
}

export type ChipSide = "above" | "below";

/**
 * Which side of the bar each chip goes on. Below by default; a chip that
 * would overlap its predecessor below goes above instead, so a close pair
 * splits across the bar with both chips still centred on their dots. Only
 * when both sides are taken does a chip join the less crowded side and get
 * pushed sideways by `placeChips`.
 */
export function assignChipSides(anchorsPx: number[], widthsPx: number[], gapPx = 4): ChipSide[] {
  const rightEdge: Record<ChipSide, number> = { below: -Infinity, above: -Infinity };
  return anchorsPx.map((anchor, i) => {
    const left = anchor - widthsPx[i] / 2;
    const fits = (side: ChipSide) => left >= rightEdge[side] + gapPx;
    const side: ChipSide = fits("below")
      ? "below"
      : fits("above")
        ? "above"
        : rightEdge.below <= rightEdge.above
          ? "below"
          : "above";
    rightEdge[side] = Math.max(left, rightEdge[side] + gapPx) + widthsPx[i];
    return side;
  });
}

export interface ChipPlacement {
  leftPx: number;
  /** 0, or 1 when the chips do not all fit on one row and this one drops to the second. */
  row: number;
}

/**
 * Place one chip under each anchor: centred on it when possible, pushed
 * sideways (order preserved, never overlapping, never outside the strip)
 * when neighbours are too close. When the chips cannot all fit in one row
 * they alternate between two rows.
 */
export function placeChips(
  anchorsPx: number[],
  widthsPx: number[],
  stripWidthPx: number,
  gapPx = 4,
): ChipPlacement[] {
  const n = anchorsPx.length;
  const total = widthsPx.reduce((sum, w) => sum + w, 0) + Math.max(0, n - 1) * gapPx;
  const rowOf = (i: number) => (total <= stripWidthPx ? 0 : i % 2);
  const left = new Array<number>(n).fill(0);
  for (const row of [0, 1]) {
    const members = anchorsPx.map((_, i) => i).filter((i) => rowOf(i) === row);
    // Forward from the left edge: centred when possible, else just past the neighbour.
    let cursor = 0;
    for (const i of members) {
      left[i] = Math.max(anchorsPx[i] - widthsPx[i] / 2, cursor);
      cursor = left[i] + widthsPx[i] + gapPx;
    }
    // Backward from the right edge: pull anything that overhangs back inside.
    let limit = stripWidthPx;
    for (const i of [...members].reverse()) {
      left[i] = Math.min(left[i], limit - widthsPx[i]);
      limit = left[i] - gapPx;
    }
    // A row wider than the strip cannot satisfy both; keep the order and let it overhang right.
    const overhang = members.length > 0 ? Math.max(0, -left[members[0]]) : 0;
    for (const i of members) left[i] += overhang;
  }
  return anchorsPx.map((_, i) => ({ leftPx: left[i], row: rowOf(i) }));
}

/**
 * Where a leader line meets its chip: straight below (or above) the dot
 * whenever the chip spans the dot's x, which includes a chip clamped at the
 * strip's edge; otherwise the nearest point on the chip, inset from its end.
 */
export function leaderTargetX(anchorPx: number, chipLeftPx: number, chipWidthPx: number, insetPx = 6): number {
  const inset = Math.min(insetPx, chipWidthPx / 2);
  return Math.min(Math.max(anchorPx, chipLeftPx + inset), chipLeftPx + chipWidthPx - inset);
}

function fallbackProviderWindow(
  rateLimits: ProviderRateLimits | null | undefined,
  now: number,
): RateLimitWindow | null {
  if (!rateLimits || !isRateLimitProvider(rateLimits.provider)) return null;
  const fallbackWindow = getRateLimitFallbackWindow(rateLimits.provider);
  if (!fallbackWindow) return null;
  if (providerHasActiveCooldown(rateLimits, now)) return null;
  if (!isRateLimitMissingMetadataError(rateLimits.provider, rateLimits.error)) return null;

  return fallbackWindow;
}

export function currentRateLimitWindows(
  rateLimits: ProviderRateLimits | null | undefined,
  now = Date.now(),
): RateLimitWindow[] {
  if (!rateLimits) return [];
  const windows = rateLimits.windows.filter(
    (window) => !isExpiredProviderWindow(rateLimits, window.resetsAt, now),
  );

  const fallbackWindow = fallbackProviderWindow(rateLimits, now);
  if (!fallbackWindow) return windows;

  // Ensure the primary fallback window is always present — even when other
  // windows (e.g. weekly) survive, the 5h window should show as 0% rather
  // than disappearing when its reset time has passed.
  if (!windows.some((w) => w.windowId === fallbackWindow.windowId)) {
    return [fallbackWindow, ...windows];
  }

  return windows;
}

export function hasRateLimitWindows(
  rateLimits: ProviderRateLimits | null | undefined,
  now = Date.now(),
): boolean {
  return currentRateLimitWindows(rateLimits, now).length > 0;
}

export function providerRateLimitViewState(
  rateLimits: ProviderRateLimits | null | undefined,
  now = Date.now(),
): ProviderRateLimitViewState {
  if (hasRateLimitWindows(rateLimits, now)) return "ready";
  if (rateLimits?.error) return "error";
  if (
    rateLimits
    && isRateLimitProvider(rateLimits.provider)
    && getRateLimitExpiredWindowGraceMs(rateLimits.provider) > 0
    && rateLimits.windows.length > 0
  ) {
    return "idle";
  }
  return "empty";
}

export function providerHasActiveCooldown(
  rateLimits: ProviderRateLimits | null | undefined,
  now = Date.now(),
): boolean {
  if (!rateLimits?.cooldownUntil) return false;
  return new Date(rateLimits.cooldownUntil).getTime() > now;
}

export function rateLimitWindowResetLabel(
  rateLimits: ProviderRateLimits | null | undefined,
  resetsAt: string | null,
  now = Date.now(),
  t: Messages = en,
): string {
  if (!resetsAt) return "";

  const resetMs = resetAtMs(resetsAt);
  if (resetMs === null) return "";

  const shouldAwaitRefresh = resetMs <= now
    && (rateLimits?.stale || isExpiredProviderWindow(rateLimits, resetsAt, now));

  if (shouldAwaitRefresh) {
    if (providerHasActiveCooldown(rateLimits, now)) {
      return formatRetryIn(rateLimits!.cooldownUntil, now, t);
    }
    return t.rateLimits.awaitingRefresh;
  }

  if (rateLimits?.stale && resetMs > now) {
    return t.rateLimits.stale(formatResetsIn(resetsAt, t));
  }

  return formatResetsIn(resetsAt, t);
}

/** The error a Claude payload carries when Claude Code itself is signed out
 * (`CLAUDE_SIGNED_OUT` in `src-tauri/src/rate_limits/mod.rs`). */
export const CLAUDE_SIGNED_OUT = "Claude Code is signed out";

export function isClaudeSignedOut(rateLimits: ProviderRateLimits | null | undefined): boolean {
  return rateLimits?.provider === "claude" && rateLimits.error === CLAUDE_SIGNED_OUT;
}

/** What a Claude payload with estimated bars says about where they come from. */
export function estimateNotice(
  rateLimits: ProviderRateLimits | null | undefined,
  t: Messages = en,
): string | null {
  if (!rateLimits?.windows.some((w) => w.estimated)) return null;
  return isClaudeSignedOut(rateLimits)
    ? t.rateLimits.estimateSignedOut
    : t.rateLimits.estimateNoReading;
}
