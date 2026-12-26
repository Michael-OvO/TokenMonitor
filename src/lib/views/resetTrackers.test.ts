import { describe, expect, it } from "vitest";
import { en } from "../i18n/en.js";
import { zhHans } from "../i18n/zh-Hans.js";
import { resetStatusBadges, resetStatusTitle, resetToCelebrate, type NewReset } from "./resetTrackers.js";

const NOW = Date.parse("2026-12-26T06:00:00Z");
const reset = (provider: NewReset["provider"], announcedAt: string, claimBy: string | null = null): NewReset =>
  ({ provider, announcedAt, claimBy });

describe("resetToCelebrate", () => {
  const codex = reset("codex", "2026-12-25T22:49:12Z");
  const gemini = reset("gemini", "2026-12-24T22:51:24Z");

  it("celebrates the newest, each provider's once", () => {
    expect(resetToCelebrate([gemini, codex], {}, NOW)).toBe(codex);
    expect(resetToCelebrate([gemini, codex], { codex: codex.announcedAt }, NOW)).toBe(gemini);
    const both = { codex: codex.announcedAt, gemini: gemini.announcedAt };
    expect(resetToCelebrate([gemini, codex], both, NOW)).toBeNull();
  });

  it("celebrates the next reset but not a corrected time of the last one", () => {
    const seen = { codex: codex.announcedAt };
    expect(resetToCelebrate([reset("codex", "2026-12-25T23:10:00Z")], seen, NOW)).toBeNull();
    const next = reset("codex", "2026-12-26T05:00:00Z");
    expect(resetToCelebrate([next], seen, NOW)).toBe(next);
  });

  it("leaves out old news, except a reset still to be claimed", () => {
    expect(resetToCelebrate([reset("claude", "2026-12-23T05:00:00Z")], {}, NOW)).toBeNull();
    const banked = reset("claude", "2026-12-21T19:00:00Z", "2026-12-27T00:00:00Z");
    expect(resetToCelebrate([banked], {}, NOW)).toBe(banked);
    expect(resetToCelebrate([{ ...banked, claimBy: "2026-12-26T05:59:00Z" }], {}, NOW)).toBeNull();
  });

  it("celebrates again when the saved time cannot be read", () => {
    expect(resetToCelebrate([codex], { codex: "?" }, NOW)).toBe(codex);
  });
});

describe("resetStatusBadges", () => {
  const odds = { percent: 49, days: 7 };
  const announced = { announcedAt: "2026-12-24T12:00:00Z", claimBy: null };
  const banked = { announcedAt: "2026-12-21T19:00:00Z", claimBy: "2026-12-27T12:00:00Z" };

  it("puts the reset and the odds of another in one row", () => {
    expect(resetStatusBadges({ reset: announced, odds }, en)).toEqual(["Reset", "Dec 24", "49% again in 7d"]);
    expect(resetStatusBadges({ reset: announced, odds }, zhHans)).toEqual(["已重置", "12月24日", "7天内再重置 49%"]);
  });

  it("shows whichever of the two there is", () => {
    expect(resetStatusBadges({ reset: null, odds }, en)).toEqual(["Reset odds", "7d 49%"]);
    expect(resetStatusBadges({ reset: announced, odds: null }, en)).toEqual(["Reset", "Dec 24"]);
    expect(resetStatusBadges({ reset: null, odds: null }, en)).toEqual([]);
  });

  it("leaves the odds out beside a reset still to be claimed", () => {
    const status = { reset: banked, odds };
    expect(resetStatusBadges(status, en)[0]).toBe("Claim reset");
    expect(resetStatusBadges(status, en)).toHaveLength(2);
    expect(resetStatusTitle(status, "Claude Reset", en)).not.toContain("49%");
    expect(resetStatusTitle({ reset: null, odds }, "Claude Reset", en)).toContain("49%");
  });
});
