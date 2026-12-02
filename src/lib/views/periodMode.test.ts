import { describe, expect, it } from "vitest";
import { getMessages } from "../i18n/index.js";
import { periodTabs } from "./periodMode.js";

const EN = getMessages("en");
const ZH = getMessages("zh-Hans");

describe("period mode labels", () => {
  it("uses calendar-to-date labels including Today", () => {
    expect(periodTabs(false, EN).map(t => t.label)).toEqual(["Usage", "Today", "WTD", "MTD", "YTD"]);
  });
  it("uses trailing labels without changing period identities", () => {
    expect(periodTabs(true, EN).map(t => t.label)).toEqual(["Usage", "Last 24h", "Last 7d", "Last month", "Last year"]);
    expect(periodTabs(true, EN).map(t => t.value)).toEqual(periodTabs(false, EN).map(t => t.value));
  });
  it("words the tabs from the catalog", () => {
    expect(periodTabs(false, ZH).map(t => t.label)).toEqual(["限额", "今日", "本周至今", "本月至今", "今年至今"]);
    expect(periodTabs(true, ZH).map(t => t.label)).toEqual(["限额", "近24小时", "近7天", "近1个月", "近1年"]);
  });
});
