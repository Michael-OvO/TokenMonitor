import type { Messages } from "../i18n/messages.js";
import type { AnnouncedReset, ResetStatus } from "../types/index.js";

/** The third-party site each provider's announced resets come from. */
export const RESET_TRACKERS = {
  claude: { name: "Claude Reset", url: "https://claude-reset.com/?ref=gh-tokenmonitor" },
  codex: { name: "codex-reset.com", url: "https://codex-reset.com/" },
  gemini: { name: "Gemini Resets", url: "https://gemini-resets.com/?ref=gh-tokenmonitor" },
} as const;

export type ResetProvider = keyof typeof RESET_TRACKERS;

/** The row above the limits: the reset, then the odds of another. A reset still
 * to be claimed stands alone, so its deadline is the one thing to read. */
export function resetStatusBadges({ reset, odds }: ResetStatus, tr: Messages): string[] {
  const at = (iso: string, time?: Intl.DateTimeFormatOptions) =>
    new Date(iso).toLocaleString(tr.time.intlLocale, { month: "short", day: "numeric", ...time });
  if (reset?.claimBy) {
    return tr.rateLimits.resetToClaim(at(reset.claimBy, { hour: "numeric", minute: "2-digit" }));
  }
  if (reset) {
    const again = odds ? [tr.rateLimits.resetAgain(odds.days, odds.percent)] : [];
    return [...tr.rateLimits.resetAnnounced(at(reset.announcedAt)), ...again];
  }
  return odds ? tr.rateLimits.resetOdds(odds.days, odds.percent) : [];
}

export function resetStatusTitle({ reset, odds }: ResetStatus, tracker: string, tr: Messages): string {
  return [
    reset && tr.rateLimits.announcedResetTitle(tracker),
    odds && !reset?.claimBy && tr.rateLimits.resetOddsTitle(tracker, odds.days, odds.percent),
  ].filter(Boolean).join("\n");
}

/** An older reset is not news any more; its badge still explains the meter. */
const NEWS_MS = 48 * 3600_000;
/** A tracker may correct a reset's time a little: that is not another reset. */
const SAME_RESET_MS = 3600_000;

export interface NewReset extends AnnouncedReset {
  provider: ResetProvider;
}

/** The newest reset to celebrate: recent (or still to be claimed) and later
 * than the one last celebrated for its provider. */
export function resetToCelebrate(
  resets: NewReset[],
  celebrated: Record<string, string>,
  now: number,
): NewReset | null {
  const at = (reset: NewReset) => Date.parse(reset.announcedAt);
  return resets
    .filter((reset) => {
      const until = reset.claimBy ? Date.parse(reset.claimBy) : at(reset) + NEWS_MS;
      const last = Date.parse(celebrated[reset.provider] ?? "");
      return now < until && !(at(reset) <= last + SAME_RESET_MS);
    })
    .sort((a, b) => at(b) - at(a))[0] ?? null;
}
