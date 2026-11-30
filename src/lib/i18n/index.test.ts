import { afterEach, describe, expect, it, vi } from "vitest";
import { get } from "svelte/store";
import { settings, normalizeSettings } from "../stores/settings.js";
import { formatTimeAgo } from "../utils/format.js";
import {
  applyLanguage,
  detectSystemLocale,
  formatRelativeTimestamp,
  formatRelativeUnit,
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
  it("detects zh for Chinese system locales and en otherwise", () => {
    expect(detectSystemLocale("zh-CN")).toBe("zh");
    expect(detectSystemLocale("zh-TW")).toBe("zh");
    expect(detectSystemLocale("zh")).toBe("zh");
    expect(detectSystemLocale("en-US")).toBe("en");
    expect(detectSystemLocale("ja-JP")).toBe("en");
    expect(detectSystemLocale(null)).toBe("en");
  });

  it("resolves explicit language overrides and auto fallback", () => {
    expect(resolveLocale("zh", "en-US")).toBe("zh");
    expect(resolveLocale("en", "zh-CN")).toBe("en");
    expect(resolveLocale("auto", "zh-CN")).toBe("zh");
    expect(resolveLocale("auto", "en-US")).toBe("en");
  });

  it("derives reactive locale and tr messages from the settings store", () => {
    settings.set(normalizeSettings({ language: "zh" }));
    expect(get(locale)).toBe("zh");
    expect(get(tr).settings).toBe("设置");
    expect(get(tr).appearance).toBe("外观");
    expect(get(tr).language).toBe("界面语言");

    settings.set(normalizeSettings({ language: "en" }));
    expect(get(locale)).toBe("en");
    expect(get(tr).settings).toBe("Settings");
    expect(get(tr).appearance).toBe("Appearance");
    expect(get(tr).language).toBe("Language");
  });

  it("updates document.documentElement.lang via applyLanguage", () => {
    const root = { lang: "" };
    vi.stubGlobal("document", { documentElement: root });

    expect(applyLanguage("zh", "en-US")).toBe("zh");
    expect(root.lang).toBe("zh-CN");

    expect(applyLanguage("en", "zh-CN")).toBe("en");
    expect(root.lang).toBe("en");
  });

  it("keeps EN and ZH dictionaries structurally complete", () => {
    const enKeys = Object.keys(getMessages("en")).sort();
    const zhKeys = Object.keys(getMessages("zh")).sort();
    expect(zhKeys).toEqual(enKeys);
  });

  it("formats relative times at the source in both en and zh", () => {
    expect(formatRelativeUnit(5, "minute", "en")).toBe("5m ago");
    expect(formatRelativeUnit(5, "minute", "zh")).toBe("5分钟前");
    expect(formatRelativeUnit(2, "hour", "zh")).toBe("2小时前");

    const now = Date.parse("2026-11-30T12:00:00Z");
    expect(formatRelativeTimestamp(null, "en", now)).toBe("never");
    expect(formatRelativeTimestamp(null, "zh", now)).toBe("从未");
    expect(formatRelativeTimestamp("2026-11-30T11:59:30Z", "zh", now)).toBe("刚刚");
    expect(formatRelativeTimestamp("2026-11-30T11:55:00Z", "zh", now)).toBe("5分钟前");

    vi.useFakeTimers();
    vi.setSystemTime(now);
    expect(formatTimeAgo("2026-11-30T11:59:58Z", "zh")).toBe("刚刚");
    expect(formatTimeAgo("2026-11-30T11:55:00Z", "zh")).toBe("5分钟前");
    expect(formatTimeAgo("2026-11-30T11:55:00Z", "en")).toBe("5m ago");
  });
});
