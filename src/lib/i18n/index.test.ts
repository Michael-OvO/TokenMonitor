import { afterEach, describe, expect, it, vi } from "vitest";
import { get } from "svelte/store";
import { settings, normalizeSettings } from "../stores/settings.js";
import { formatDuration, formatPeriodLabel, formatRelativeTimestamp, formatResetsIn, formatTimeAgo } from "../utils/format.js";
import {
  CATALOG,
  applyLanguage,
  detectSystemLocale,
  getMessages,
  locale,
  resolveLocale,
  tr,
} from "./index.js";

afterEach(() => {
  settings.set(normalizeSettings());
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("i18n locale resolution and reactive store", () => {
  it("maps every Chinese system locale, Traditional included, to zh-Hans", () => {
    for (const tag of ["zh", "zh-CN", "zh-SG", "zh-Hans-CN", "zh-TW", "zh-HK", "zh-MO", "zh-Hant-TW"]) {
      expect(detectSystemLocale(tag)).toBe("zh-Hans");
    }
    expect(detectSystemLocale("en-US")).toBe("en");
    expect(detectSystemLocale("ja-JP")).toBe("en");
    expect(detectSystemLocale(null)).toBe("en");
  });

  it("resolves explicit language overrides and auto fallback", () => {
    expect(resolveLocale("zh-Hans", "en-US")).toBe("zh-Hans");
    expect(resolveLocale("en", "zh-CN")).toBe("en");
    expect(resolveLocale("auto", "zh-CN")).toBe("zh-Hans");
    expect(resolveLocale("auto", "en-US")).toBe("en");
  });

  it("derives reactive locale and tr messages from the settings store", () => {
    settings.set(normalizeSettings({ language: "zh-Hans" }));
    expect(get(locale)).toBe("zh-Hans");
    expect(get(tr).settings.title).toBe("设置");
    expect(get(tr).settings.language).toBe("界面语言");

    settings.set(normalizeSettings({ language: "en" }));
    expect(get(locale)).toBe("en");
    expect(get(tr).settings.title).toBe("Settings");
    expect(get(tr).settings.language).toBe("Language");
  });

  it("updates document.documentElement.lang via applyLanguage", () => {
    const root = { lang: "" };
    vi.stubGlobal("document", { documentElement: root });

    expect(applyLanguage("zh-Hans", "en-US")).toBe("zh-Hans");
    expect(root.lang).toBe("zh-Hans");

    expect(applyLanguage("en", "zh-CN")).toBe("en");
    expect(root.lang).toBe("en");
  });
});

// ── Catalog integrity ───────────────────────────────────────────────

type Leaf = string | ((...args: never[]) => string);

/** Flatten a catalog into `path → leaf`. Throws on any value that is not a string, function or plain object. */
function leaves(node: unknown, prefix = ""): Map<string, Leaf> {
  const out = new Map<string, Leaf>();
  if (node === null || typeof node !== "object" || Array.isArray(node)) {
    throw new Error(`${prefix || "<root>"} is not a namespace object`);
  }
  for (const [key, value] of Object.entries(node)) {
    const path = prefix ? `${prefix}.${key}` : key;
    if (typeof value === "string" || typeof value === "function") {
      out.set(path, value as Leaf);
    } else if (value !== null && typeof value === "object" && !Array.isArray(value)) {
      for (const [p, v] of leaves(value, path)) out.set(p, v);
    } else {
      throw new Error(`${path} has unsupported type ${Array.isArray(value) ? "array" : typeof value}`);
    }
  }
  return out;
}

/** Full paths whose zh-Hans value may equal the English one (endonyms, brand names, codes). */
const SAME_AS_EN_ALLOWED = new Set<string>([
  "settings.langZhHans", // each language's own name: "中文"
  "settings.langEn", // "EN"
  "onboarding.cursor", // product name: "Cursor IDE"
]);

describe("i18n catalogs", () => {
  const en = leaves(CATALOG.en);
  const zh = leaves(CATALOG["zh-Hans"]);

  it("have the same leaf paths in every locale", () => {
    expect([...zh.keys()].filter((p) => !en.has(p))).toEqual([]);
    expect([...en.keys()].filter((p) => !zh.has(p))).toEqual([]);
    expect(en.size).toBeGreaterThan(0);
  });

  it("use the same leaf type and arity for each path", () => {
    const mismatched = [...en].filter(([path, value]) => {
      const other = zh.get(path);
      return typeof other !== typeof value ||
        (typeof value === "function" && typeof other === "function" && value.length !== other.length);
    }).map(([path]) => path);
    expect(mismatched).toEqual([]);
  });

  it("have no empty strings", () => {
    const empty = [...en, ...zh]
      .filter(([, value]) => typeof value === "string" && value.trim() === "")
      .map(([path]) => path);
    expect(empty).toEqual([]);
  });

  it("translate every zh-Hans string instead of copying the English", () => {
    const copied = [...zh]
      .filter(([path, value]) => typeof value === "string" && value === en.get(path) && !SAME_AS_EN_ALLOWED.has(path))
      .map(([path]) => path);
    expect(copied).toEqual([]);
  });

  it("keeps the allowlist pointing at real paths", () => {
    expect([...SAME_AS_EN_ALLOWED].filter((p) => !en.has(p))).toEqual([]);
  });
});

// ── Relative time ───────────────────────────────────────────────────

describe("relative time words come from the catalog", () => {
  const EN = getMessages("en");
  const ZH = getMessages("zh-Hans");
  const now = Date.parse("2026-11-30T12:00:00Z");

  it("formatRelativeTimestamp", () => {
    expect(formatRelativeTimestamp(null, EN, now)).toBe("never");
    expect(formatRelativeTimestamp(null, ZH, now)).toBe("从未");
    expect(formatRelativeTimestamp("2026-11-30T11:59:30Z", EN, now)).toBe("just now");
    expect(formatRelativeTimestamp("2026-11-30T11:59:30Z", ZH, now)).toBe("刚刚");
    expect(formatRelativeTimestamp("2026-11-30T11:55:00Z", EN, now)).toBe("5m ago");
    expect(formatRelativeTimestamp("2026-11-30T11:55:00Z", ZH, now)).toBe("5分钟前");
    expect(formatRelativeTimestamp("2026-11-30T09:00:00Z", EN, now)).toBe("3h ago");
    expect(formatRelativeTimestamp("2026-11-28T12:00:00Z", EN, now)).toBe("2d ago");
    expect(formatRelativeTimestamp("2026-11-28T12:00:00Z", ZH, now)).toBe("2天前");
  });

  it("formatTimeAgo keeps the exact pre-i18n English output", () => {
    vi.useFakeTimers();
    vi.setSystemTime(now);
    expect(formatTimeAgo("2026-11-30T11:59:58Z", EN)).toBe("just now");
    expect(formatTimeAgo("2026-11-30T11:59:30Z", EN)).toBe("30s ago");
    expect(formatTimeAgo("2026-11-30T11:55:00Z", EN)).toBe("5m ago");
    expect(formatTimeAgo("2026-11-30T10:00:00Z", EN)).toBe("2h ago");
    expect(formatTimeAgo("2026-11-30T11:59:58Z", ZH)).toBe("刚刚");
    expect(formatTimeAgo("2026-11-30T11:59:30Z", ZH)).toBe("30秒前");
    expect(formatTimeAgo("2026-11-30T11:55:00Z", ZH)).toBe("5分钟前");
  });
});

// ── Date bar ────────────────────────────────────────────────────────

describe("date bar text comes from period_range", () => {
  const EN = getMessages("en");
  const ZH = getMessages("zh-Hans");
  const label = (kind: "day" | "span" | "month" | "year" | "range", start: string, end: string, t = EN) =>
    formatPeriodLabel({ period_label: "(rust)", period_range: { kind, start, end } }, t);

  // Same inputs and outputs as the Rust tests in `commands/period.rs`.
  it("writes English exactly as Rust writes period_label", () => {
    expect(label("day", "2026-12-02", "2026-12-02")).toBe("December 2, 2026");
    expect(label("span", "2026-11-30", "2026-12-02")).toBe("Nov 30 – Dec 2, 2026");
    expect(label("span", "2026-12-01", "2026-12-02")).toBe("Dec 1 – 2, 2026");
    expect(label("span", "2026-01-01", "2026-12-02")).toBe("Jan 1 – Dec 2, 2026");
    expect(label("span", "2026-11-23", "2026-11-29")).toBe("Nov 23 – 29, 2026");
    expect(label("span", "2025-12-29", "2026-01-04")).toBe("Dec 29, 2025 – Jan 4, 2026");
    expect(label("month", "2026-11-01", "2026-11-30")).toBe("November 2026");
    expect(label("year", "2025-01-01", "2025-12-31")).toBe("2025");
    expect(label("range", "2024-05-25", "2025-05-25")).toBe("May 25, 2024 – May 25, 2025");
    expect(label("span", "2026-09-07", "2026-09-13")).toBe("Sep 7 – 13, 2026");
  });

  it("writes zh-Hans dates with the year kept on every span", () => {
    expect(label("day", "2026-12-02", "2026-12-02", ZH)).toBe("2026年12月2日");
    expect(label("span", "2026-11-24", "2026-11-30", ZH)).toBe("2026年11月24日 – 30日");
    expect(label("span", "2026-11-30", "2026-12-02", ZH)).toBe("2026年11月30日 – 12月2日");
    expect(label("span", "2025-12-29", "2026-01-04", ZH)).toBe("2025年12月29日 – 2026年1月4日");
    expect(label("month", "2026-11-01", "2026-11-30", ZH)).toBe("2026年11月");
    expect(label("year", "2025-01-01", "2025-12-31", ZH)).toBe("2025年");
    expect(label("range", "2024-05-25", "2025-05-25", ZH)).toBe("2024年5月25日 – 2025年5月25日");
  });

  it("falls back to period_label without a usable range", () => {
    expect(formatPeriodLabel({ period_label: "December 2026", period_range: null }, ZH)).toBe("December 2026");
    expect(formatPeriodLabel({ period_label: "December 2026" }, ZH)).toBe("December 2026");
    expect(formatPeriodLabel({ period_label: "x", period_range: { kind: "day", start: "bad", end: "bad" } }, ZH)).toBe("x");
    // Well-formed but impossible dates fall back too, instead of throwing.
    for (const bad of ["2026-13-01", "2026-00-10", "2026-02-30", "2026-11-00"]) {
      expect(formatPeriodLabel({ period_label: "x", period_range: { kind: "span", start: bad, end: bad } }, EN)).toBe("x");
      expect(formatPeriodLabel({ period_label: "x", period_range: { kind: "day", start: bad, end: bad } }, ZH)).toBe("x");
    }
  });
});

describe("rate-limit words", () => {
  const EN = getMessages("en");
  const ZH = getMessages("zh-Hans");

  it("words durations per locale", () => {
    const ms = (3 * 24 * 60 + 4 * 60) * 60_000;
    expect(formatDuration(ms, EN)).toBe("3d 4h");
    expect(formatDuration(ms, ZH)).toBe("3天4小时");
    expect(formatDuration(ms)).toBe("3d 4h");
    const soon = new Date(Date.now() + 90 * 60_000 - 1000).toISOString();
    expect(formatResetsIn(soon, ZH)).toBe("1小时30分钟后重置");
  });

  it("keeps English window names and words them in Chinese", () => {
    const zh = ZH.rateLimits.windowLabel;
    expect(EN.rateLimits.windowLabel("Session (5hr)")).toBe("Session (5hr)");
    expect(zh("Session (5hr)")).toBe("5小时会话");
    expect(zh("Weekly (7 day)")).toBe("总额度");
    expect(zh("Weekly Fable")).toBe("Fable 额度");
    expect(zh("Weekly · Opus")).toBe("Opus 额度");
    expect(zh("Weekly limit")).toBe("总额度");
    expect(zh("Bonus Pool (1d)")).toBe("奖励额度（1天）");
    expect(zh("Secondary (1d 10h)")).toBe("次额度（1天10小时）");
    expect(zh("Claude & GPT (Weekly)")).toBe("Claude & GPT（总额度）");
    expect(zh("Gemini (5h)")).toBe("Gemini（5小时）");
    expect(zh("Gemini 4 Hydrogen (High)")).toBe("Gemini 4 Hydrogen（High）");
    expect(ZH.rateLimits.budgetUnit("wk")).toBe("周");
    expect(ZH.rateLimits.budgetUnit("5h")).toBe("5小时");
    expect(ZH.rateLimits.budgetUnit("hr")).toBe("小时");
  });

  it("words the remaining window names", () => {
    const zh = ZH.rateLimits.windowLabel;
    expect(zh("API")).toBe("API");
    expect(zh("API ($20 included)")).toBe("API（含 $20）");
    expect(zh("API (€64.40 included)")).toBe("API（含 €64.40）");
    expect(zh("Usage")).toBe("用量");
    expect(zh("Weekly OAuth Apps")).toBe("OAuth 应用额度");
    expect(zh("Seven Day Sonnet 4 5")).toBe("Sonnet 4 5 额度");
    expect(zh("Seven Day Overage Included")).toBe("Seven Day Overage Included");
    expect(zh("Gemini (Daily)")).toBe("Gemini（每日）");
  });

  it("words the forecast confidence and keeps unknown values", () => {
    const at = "Dec 26";
    expect(EN.rateLimits.resetForecast(10, 20)).toEqual(["Reset odds", "24h 10%", "48h 20%"]);
    expect(ZH.rateLimits.resetForecast(10, 20)).toEqual(["重置概率", "24小时 10%", "48小时 20%"]);
    expect(EN.rateLimits.resetForecastTitle(10, 20, at, "low")).toContain("Confidence: low");
    expect(ZH.rateLimits.resetForecastTitle(10, 20, at, "low")).toContain("可信度：低");
    expect(ZH.rateLimits.resetForecastTitle(10, 20, at, "High")).toContain("可信度：高");
    expect(ZH.rateLimits.resetForecastTitle(10, 20, at, "0.4")).toContain("可信度：0.4");
  });
});

describe("chart bucket labels", () => {
  const EN = getMessages("en").chart.bucketLabel;
  const ZH = getMessages("zh-Hans").chart.bucketLabel;

  it("keeps the English label from Rust", () => {
    expect(EN("3PM", "15")).toBe("3PM");
    expect(EN("Dec 1", "2026-12-01")).toBe("Dec 1");
  });

  it("words every sort_key format in Chinese", () => {
    expect(ZH("12AM", "00")).toBe("0时");
    expect(ZH("9AM", "09")).toBe("9时");
    // The hour as written, not converted to this machine's time zone.
    expect(ZH("3PM", "2026-12-04T15:00:00+0800")).toBe("15时");
    expect(ZH("3pm", "2026-12-04T15:07:21.123-05:00")).toBe("15时");
    expect(ZH("Dec 1", "2026-12-01")).toBe("12月1日");
    expect(ZH("Dec", "2026-12")).toBe("12月");
  });

  it("leaves device names and unknown keys alone", () => {
    expect(ZH("01", "01")).toBe("01");
    expect(ZH("2026-12", "2026-12")).toBe("2026-12");
    expect(ZH("my-mac", "my-mac")).toBe("my-mac");
    expect(ZH("Dec 1", undefined)).toBe("Dec 1");
    expect(ZH("Dec 1", "other")).toBe("Dec 1");
  });
});

describe("chart shareAria", () => {
  it("words pie chart shareAria for both cost and token modes", () => {
    const en = getMessages("en").chart;
    const zh = getMessages("zh-Hans").chart;
    expect(en.shareAria(false, en.nounModel)).toBe("Cost share by model");
    expect(en.shareAria(true, en.nounProject)).toBe("Token share by project");
    expect(zh.shareAria(false, zh.nounModel)).toBe("按模型的费用占比");
    expect(zh.shareAria(true, zh.nounDevice)).toBe("按设备的 Token 占比");
  });
});
