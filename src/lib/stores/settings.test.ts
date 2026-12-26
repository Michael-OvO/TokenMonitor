import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { get } from "svelte/store";
import type { Settings } from "./settings.js";

const mockLoad = vi.fn();
const mockSetCurrency = vi.fn();
const mockInvoke = vi.fn();
vi.mock("@tauri-apps/plugin-store", () => ({
  load: (...args: unknown[]) => mockLoad(...args),
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => mockInvoke(...args),
}));

vi.mock("../utils/format.js", () => ({
  setCurrency: (...args: unknown[]) => mockSetCurrency(...args),
}));

vi.mock("../utils/logger.js", () => ({
  logger: { info: vi.fn(), debug: vi.fn(), warn: vi.fn(), error: vi.fn() },
}));

const DEFAULT_HEADER_TABS = {
  all: { label: "All", enabled: true },
  claude: { label: "Claude", enabled: true },
  codex: { label: "Codex", enabled: true },
  cursor: { label: "Cursor", enabled: true },
  kimi: { label: "Kimi", enabled: true },
  gemini: { label: "Gemini", enabled: true },
} as const;

function makePersistedStore(saved: Partial<Settings> | null = {}) {
  return {
    get: vi.fn().mockResolvedValue(saved),
    set: vi.fn().mockResolvedValue(undefined),
    save: vi.fn().mockResolvedValue(undefined),
  };
}

async function loadSettingsModule() {
  return import("./settings.js");
}

beforeEach(() => {
  vi.resetModules();
  mockLoad.mockReset();
  mockSetCurrency.mockReset();
  mockInvoke.mockReset();
  mockInvoke.mockResolvedValue({});
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("loadSettings", () => {
  it("merges persisted settings with defaults and updates the active currency", async () => {
    const store = makePersistedStore({
      theme: "light",
      defaultProvider: "codex",
      currency: "EUR",
      hiddenModels: ["haiku"],
      refreshInterval: 300,
      trayConfig: {
        barDisplay: 'both',
        barProvider: 'claude',
        barProviders: ["claude", "codex"],
        // Deliberately different from the tray bars to prove the two are
        // independent fields after the split.
        floatBallBarProviders: ["cursor"],
        showPercentages: false,
        percentageFormat: 'compact',
        showCost: false,
        costPrecision: 'full',
        showIcon: true,
      },
    });
    mockLoad.mockResolvedValueOnce(store);

    const { loadSettings, settings } = await loadSettingsModule();
    const loaded = await loadSettings();

    expect(mockLoad).toHaveBeenCalledWith("settings.json", {
      defaults: {},
      autoSave: true,
    });
    expect(store.get).toHaveBeenCalledWith("settings");
    expect(loaded).toEqual({
      theme: "light",
      language: "auto",
      defaultProvider: "codex",
      defaultPeriod: "day",
      refreshInterval: 300,
      costAlertThreshold: 0,
      launchAtLogin: false,
      showDockIcon: false,
      currency: "EUR",
      hiddenModels: ["haiku"],
      headerTabs: DEFAULT_HEADER_TABS,
      brandTheming: true,
      trayConfig: {
        barDisplay: 'custom',
        barProvider: 'claude',
        barProviders: ["claude", "codex"],
        floatBallBarProviders: ["cursor"],
        showPercentages: false,
        percentageFormat: 'compact',
        showCost: false,
        costPrecision: 'full',
        showIcon: true,
      },
      glassEffect: false,
      showCardDetails: true,
      shrinkImmediately: false,
      displayScale: "auto",
      floatBall: false,
      sshHosts: [],
      claudeExtraDirs: [],
      remoteDeviceIncludes: [],
      debugLogging: false,
      cursorApiKey: "",
      // Existing installs (non-empty saved settings) migrate to rate-limits
      // on, welcome-seen, AND keychain-prompt-already-shown so we don't pop
      // a tutorial on someone who's been using the app for months.
      rateLimitsEnabled: true,
      hasSeenWelcome: false,
      keychainAccessRequested: false,
      lastOnboardedVersion: null,
      statuslineInstalled: false,
      claudeOtelEnabled: false,
      claudePlanTier: "Pro",
      claudePlanCustomFiveHourTokens: null,
      claudePlanCustomWeeklyTokens: null,
      usageAccessEnabled: true,
      autoExportEnabled: false,
      autoExportFolder: null,
      weekStart: "mon",
      rollingPeriods: false,
      codexResetWatch: false,
      codexResetDot: false,
      dailyQuotaCapPercent: 25,
      announcedResets: false,
      celebratedResets: {},
      showProjects: true,
      showDailyPlan: true,
    });
    expect(get(settings)).toEqual(loaded);
    expect(mockSetCurrency).toHaveBeenCalledWith("EUR");
  });

  it("falls back to defaults and resets the store state when loading fails", async () => {
    const store = makePersistedStore({
      theme: "light",
      currency: "EUR",
      defaultProvider: "codex",
    });
    mockLoad.mockResolvedValueOnce(store).mockRejectedValueOnce(new Error("disk read failed"));

    const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});
    const { loadSettings, settings } = await loadSettingsModule();

    await loadSettings();
    mockSetCurrency.mockClear();

    const fallback = await loadSettings();

    expect(fallback).toEqual({
      theme: "system",
      language: "auto",
      defaultProvider: "claude",
      defaultPeriod: "day",
      refreshInterval: 30,
      costAlertThreshold: 0,
      launchAtLogin: false,
      showDockIcon: false,
      currency: "USD",
      hiddenModels: [],
      headerTabs: DEFAULT_HEADER_TABS,
      brandTheming: true,
      trayConfig: {
        barDisplay: 'custom',
        barProvider: 'claude',
        barProviders: ["claude", "codex", "cursor", "kimi", "gemini"],
        floatBallBarProviders: ["claude", "codex", "cursor", "kimi", "gemini"],
        showPercentages: false,
        percentageFormat: 'compact',
        showCost: true,
        costPrecision: 'full',
        showIcon: true,
      },
      glassEffect: false,
      showCardDetails: true,
      shrinkImmediately: false,
      displayScale: "auto",
      floatBall: false,
      sshHosts: [],
      claudeExtraDirs: [],
      remoteDeviceIncludes: [],
      debugLogging: false,
      cursorApiKey: "",
      // Failure path goes through pure defaults (no migration), so the
      // opt-in flags stay off.
      rateLimitsEnabled: false,
      hasSeenWelcome: false,
      keychainAccessRequested: false,
      lastOnboardedVersion: null,
      statuslineInstalled: false,
      claudeOtelEnabled: false,
      claudePlanTier: "Pro",
      claudePlanCustomFiveHourTokens: null,
      claudePlanCustomWeeklyTokens: null,
      usageAccessEnabled: true,
      autoExportEnabled: false,
      autoExportFolder: null,
      weekStart: "mon",
      rollingPeriods: false,
      codexResetWatch: false,
      codexResetDot: false,
      dailyQuotaCapPercent: 25,
      announcedResets: false,
      celebratedResets: {},
      showProjects: true,
      showDailyPlan: true,
    });
    expect(get(settings)).toEqual(fallback);
    expect(mockSetCurrency).toHaveBeenCalledWith("USD");
    expect(warnSpy).toHaveBeenCalled();
  });

  it("defaults showDockIcon to false", async () => {
    mockLoad.mockResolvedValueOnce(makePersistedStore({}));
    const { loadSettings, settings } = await loadSettingsModule();
    await loadSettings();
    expect(get(settings).showDockIcon).toBe(false);
  });

  it("defaults displayScale to auto when nothing is saved", async () => {
    mockLoad.mockResolvedValueOnce(makePersistedStore({}));
    const { loadSettings } = await loadSettingsModule();
    const loaded = await loadSettings();
    expect(loaded.displayScale).toBe("auto");
  });

  it("keeps a saved displayScale override", async () => {
    mockLoad.mockResolvedValueOnce(makePersistedStore({ displayScale: "1.3" }));
    const { loadSettings } = await loadSettingsModule();
    const loaded = await loadSettings();
    expect(loaded.displayScale).toBe("1.3");
  });

  it("falls back to auto for an invalid saved displayScale", async () => {
    mockLoad.mockResolvedValueOnce(
      makePersistedStore({ displayScale: 2 as unknown as Settings["displayScale"] }),
    );
    const { loadSettings } = await loadSettingsModule();
    const loaded = await loadSettings();
    expect(loaded.displayScale).toBe("auto");
  });

  it("defaults language to auto, preserves valid overrides, and rejects invalid values", async () => {
    mockLoad.mockResolvedValueOnce(makePersistedStore({}));
    const { loadSettings } = await loadSettingsModule();
    expect((await loadSettings()).language).toBe("auto");

    mockLoad.mockResolvedValueOnce(makePersistedStore({ language: "zh-Hans" }));
    expect((await loadSettings()).language).toBe("zh-Hans");

    // Builds of the first i18n PR stored "zh"; it migrates to the BCP 47 tag.
    mockLoad.mockResolvedValueOnce(
      makePersistedStore({ language: "zh" as unknown as Settings["language"] }),
    );
    expect((await loadSettings()).language).toBe("zh-Hans");

    mockLoad.mockResolvedValueOnce(
      makePersistedStore({ language: "fr" as unknown as Settings["language"] }),
    );
    expect((await loadSettings()).language).toBe("auto");
  });

  it("normalizes ssh host include_in_stats flags", async () => {
    const store = makePersistedStore({
      sshHosts: [
        { alias: "devbox", enabled: true, include_in_stats: true },
        { alias: "lab", enabled: false },
      ],
    });
    mockLoad.mockResolvedValueOnce(store);

    const { loadSettings } = await loadSettingsModule();
    const loaded = await loadSettings();

    expect(loaded.sshHosts).toEqual([
      { alias: "devbox", enabled: true, include_in_stats: true },
      { alias: "lab", enabled: false, include_in_stats: true },
    ]);
  });

  it("normalizes remote device include flags", async () => {
    const store = makePersistedStore({
      remoteDeviceIncludes: [
        { alias: "peer-a", include_in_stats: false },
        { alias: "peer-b" },
        { alias: "peer-a", include_in_stats: true },
        { alias: "  " },
      ] as unknown as Settings["remoteDeviceIncludes"],
    });
    mockLoad.mockResolvedValueOnce(store);

    const { loadSettings } = await loadSettingsModule();
    const loaded = await loadSettings();

    expect(loaded.remoteDeviceIncludes).toEqual([
      { alias: "peer-a", include_in_stats: false },
      { alias: "peer-b", include_in_stats: true },
    ]);
  });
});

describe("loadSettings migration", () => {
  it("migrates showTrayAmount: true to trayConfig.showCost === true and barDisplay === 'off'", async () => {
    const legacy = { showTrayAmount: true } as unknown as Record<string, unknown>;
    const store = makePersistedStore(legacy as Partial<Settings>);
    mockLoad.mockResolvedValueOnce(store);

    const { loadSettings } = await loadSettingsModule();
    const loaded = await loadSettings();

    expect(loaded.trayConfig.showCost).toBe(true);
    expect(loaded.trayConfig.barDisplay).toBe('off');
  });

  it("migrates showTrayAmount: false to trayConfig.showCost === false and barDisplay === 'off'", async () => {
    const legacy = { showTrayAmount: false } as unknown as Record<string, unknown>;
    const store = makePersistedStore(legacy as Partial<Settings>);
    mockLoad.mockResolvedValueOnce(store);

    const { loadSettings } = await loadSettingsModule();
    const loaded = await loadSettings();

    expect(loaded.trayConfig.showCost).toBe(false);
    expect(loaded.trayConfig.barDisplay).toBe('off');
  });

  it("falls back to the first visible header tab when the saved default provider is hidden", async () => {
    const store = makePersistedStore({
      defaultProvider: "codex",
      headerTabs: {
        all: { label: "Overview", enabled: false },
        claude: { label: "Claude Code", enabled: true },
        codex: { label: "Codex", enabled: false },
        cursor: { label: "Cursor", enabled: true },
      },
    });
    mockLoad.mockResolvedValueOnce(store);

    const { loadSettings } = await loadSettingsModule();
    const loaded = await loadSettings();

    expect(loaded.defaultProvider).toBe("claude");
    expect(loaded.headerTabs).toEqual({
      all: { label: "Overview", enabled: false },
      claude: { label: "Claude Code", enabled: true },
      codex: { label: "Codex", enabled: false },
      cursor: { label: "Cursor", enabled: true },
      // Provider added after these settings were persisted → filled as a
      // visible tab by the migration in normalizeHeaderTabs.
      kimi: { label: "Kimi", enabled: true },
      gemini: { label: "Gemini", enabled: true },
    });
  });

  it("normalizes invalid persisted values back into a coherent settings graph", async () => {
    const store = makePersistedStore({
      theme: "midnight" as Settings["theme"],
      defaultProvider: "mystery" as Settings["defaultProvider"],
      defaultPeriod: "year" as Settings["defaultPeriod"],
      refreshInterval: "15" as unknown as Settings["refreshInterval"],
      costAlertThreshold: "-42.345" as unknown as Settings["costAlertThreshold"],
      launchAtLogin: "yes" as unknown as Settings["launchAtLogin"],
      currency: "cad",
      hiddenModels: ["", " Haiku ", "haiku", " GPT-5 ", 7 as unknown as string],
      headerTabs: {
        all: { label: "   ", enabled: false },
        claude: { label: "Claude Claude Claude", enabled: false },
        codex: { label: "Codex", enabled: false },
        cursor: { label: "Cursor", enabled: false },
        kimi: { label: "Kimi", enabled: false },
        gemini: { label: "Gemini", enabled: false },
      },
      brandTheming: "yes" as unknown as Settings["brandTheming"],
      trayConfig: {
        barDisplay: "triple" as Settings["trayConfig"]["barDisplay"],
        barProvider: "all" as Settings["trayConfig"]["barProvider"],
        barProviders: ["claude", "codex"],
        floatBallBarProviders: ["claude", "codex"],
        showPercentages: "yes" as unknown as Settings["trayConfig"]["showPercentages"],
        percentageFormat: "long" as Settings["trayConfig"]["percentageFormat"],
        showCost: "no" as unknown as Settings["trayConfig"]["showCost"],
        costPrecision: "many" as Settings["trayConfig"]["costPrecision"],
        showIcon: true,
      },
      glassEffect: "no" as unknown as Settings["glassEffect"],
    });
    mockLoad.mockResolvedValueOnce(store);

    const { MAX_HEADER_TAB_LABEL_LENGTH, loadSettings } = await loadSettingsModule();
    const loaded = await loadSettings();

    expect(loaded).toMatchObject({
      theme: "system",
      defaultProvider: "all",
      defaultPeriod: "day",
      refreshInterval: 30,
      costAlertThreshold: 0,
      launchAtLogin: false,
      currency: "USD",
      hiddenModels: ["haiku", "gpt-5"],
      brandTheming: true,
      trayConfig: {
        barDisplay: "custom",
        barProvider: "claude",
        barProviders: ["claude", "codex"],
        showPercentages: false,
        percentageFormat: "compact",
        showCost: true,
        costPrecision: "full",
        showIcon: true,
      },
      glassEffect: false,
    });
    expect(loaded.headerTabs).toEqual({
      // Every tab was disabled, so normalization forces the first (all) visible.
      all: { label: "All", enabled: true },
      claude: {
        label: "Claude Claude Clau".slice(0, MAX_HEADER_TAB_LABEL_LENGTH),
        enabled: false,
      },
      codex: { label: "Codex", enabled: false },
      cursor: { label: "Cursor", enabled: false },
      kimi: { label: "Kimi", enabled: false },
      gemini: { label: "Gemini", enabled: false },
    });
    expect(loaded.headerTabs.claude.label).toHaveLength(MAX_HEADER_TAB_LABEL_LENGTH);
  });

  it("migrates a plaintext cursorApiKey into the keyring and strips it from the store", async () => {
    const store = makePersistedStore({
      cursorApiKey: "key_legacy_plaintext",
    });
    mockLoad.mockResolvedValueOnce(store);

    const { loadSettings, settings, updateSetting } = await loadSettingsModule();
    const loaded = await loadSettings();

    expect(mockInvoke).toHaveBeenCalledWith("set_cursor_auth_config", {
      apiKey: "key_legacy_plaintext",
    });
    expect(loaded.cursorApiKey).toBe("");
    expect(get(settings).cursorApiKey).toBe("");
    const afterMigrate = store.set.mock.calls.find((call) => call[0] === "settings")?.[1] as
      | Record<string, unknown>
      | undefined;
    expect(afterMigrate).toBeDefined();
    expect(afterMigrate).not.toHaveProperty("cursorApiKey");

    store.set.mockClear();
    await updateSetting("cursorApiKey", "key_new_secret");
    expect(store.set).not.toHaveBeenCalled();

    await updateSetting("theme", "dark");
    const afterTheme = store.set.mock.calls.find((call) => call[0] === "settings")?.[1] as
      | Record<string, unknown>
      | undefined;
    expect(afterTheme?.theme).toBe("dark");
    expect(afterTheme).not.toHaveProperty("cursorApiKey");
  });
});

describe("header tab helpers", () => {
  it("treats copied header tab objects with the same values as equal", async () => {
    const { areHeaderTabsEqual } = await loadSettingsModule();

    expect(
      areHeaderTabsEqual(DEFAULT_HEADER_TABS, {
        all: { label: "All", enabled: true },
        claude: { label: "Claude", enabled: true },
        codex: { label: "Codex", enabled: true },
        cursor: { label: "Cursor", enabled: true },
        kimi: { label: "Kimi", enabled: true },
        gemini: { label: "Gemini", enabled: true },
      }),
    ).toBe(true);
  });

  it("detects label and enabled changes in header tabs", async () => {
    const { areHeaderTabsEqual } = await loadSettingsModule();

    expect(
      areHeaderTabsEqual(DEFAULT_HEADER_TABS, {
        all: { label: "Overview", enabled: true },
        claude: { label: "Claude", enabled: true },
        codex: { label: "Codex", enabled: true },
        cursor: { label: "Cursor", enabled: true },
        kimi: { label: "Kimi", enabled: true },
        gemini: { label: "Gemini", enabled: true },
      }),
    ).toBe(false);

    expect(
      areHeaderTabsEqual(DEFAULT_HEADER_TABS, {
        all: { label: "All", enabled: true },
        claude: { label: "Claude", enabled: false },
        codex: { label: "Codex", enabled: true },
        cursor: { label: "Cursor", enabled: true },
        kimi: { label: "Kimi", enabled: true },
        gemini: { label: "Gemini", enabled: true },
      }),
    ).toBe(false);
  });

  it("forces at least one visible header tab when all are disabled", async () => {
    const { normalizeHeaderTabs, resolveVisibleProvider } = await loadSettingsModule();

    const normalized = normalizeHeaderTabs({
      all: { label: "Overview", enabled: false },
      claude: { label: "Claude Code", enabled: false },
      codex: { label: "Codex", enabled: false },
      cursor: { label: "Cursor", enabled: false },
      kimi: { label: "Kimi", enabled: false },
      gemini: { label: "Gemini", enabled: false },
    });

    expect(normalized).toEqual({
      all: { label: "Overview", enabled: true },
      claude: { label: "Claude Code", enabled: false },
      codex: { label: "Codex", enabled: false },
      cursor: { label: "Cursor", enabled: false },
      kimi: { label: "Kimi", enabled: false },
      gemini: { label: "Gemini", enabled: false },
    });
    expect(resolveVisibleProvider("codex", normalized)).toBe("all");
  });
});

describe("updateSetting", () => {
  it("cleans the Claude directories and hands the list to Rust", async () => {
    const store = makePersistedStore({
      claudeExtraDirs: [
        { path: " D:/Accounts/B ", alias: "  Work " },
        { path: "D:/Accounts/B", alias: "duplicate" },
        { path: "D:/Accounts/B/projects", alias: "the same directory" },
        { path: "", alias: "empty" },
        { path: "D:/Accounts/C", alias: "   " },
        "not a directory",
      ] as unknown as Settings["claudeExtraDirs"],
    });
    mockLoad.mockResolvedValueOnce(store);

    const { loadSettings, settings, updateSetting } = await loadSettingsModule();
    await loadSettings();
    expect(get(settings).claudeExtraDirs).toEqual([
      { path: "D:/Accounts/B", alias: "Work" },
      { path: "D:/Accounts/C" },
    ]);

    mockInvoke.mockClear();
    await updateSetting("claudeExtraDirs", [{ path: "D:/Accounts/C", alias: "Home" }]);

    expect(mockInvoke).toHaveBeenCalledWith("set_claude_extra_dirs", {
      dirs: [{ path: "D:/Accounts/C", alias: "Home" }],
    });
    expect(store.set).toHaveBeenCalledWith(
      "settings",
      expect.objectContaining({ claudeExtraDirs: [{ path: "D:/Accounts/C", alias: "Home" }] }),
    );
  });

  it("keys Claude directories the way Rust compares them", async () => {
    const { claudeDirKey } = await loadSettingsModule();
    const win = (path: string) => claudeDirKey(path, true);
    for (const same of ["D:\\AccB\\projects", "D:\\AccB\\Projects", "D:/AccB/", " d:\\accb\\projects\\ "]) {
      expect(win(same)).toBe(win("D:\\AccB"));
    }
    expect(win("D:\\my_projects")).toBe("d:\\my_projects");
    expect(win("D:\\")).toBe("d:");
    const posix = (path: string) => claudeDirKey(path, false);
    expect(posix("/home/u/.claude/projects/")).toBe("/home/u/.claude");
    expect(posix("/home/U/.claude")).not.toBe(posix("/home/u/.claude"));
  });

  it("sends the Claude directories in order, past a failed send", async () => {
    mockLoad.mockResolvedValueOnce(makePersistedStore({}));
    const { loadSettings, updateSetting } = await loadSettingsModule();
    await loadSettings();
    const sent: unknown[] = [];
    let release!: () => void;
    mockInvoke.mockImplementation((command: string, args: { dirs: unknown }) => {
      if (command !== "set_claude_extra_dirs") return Promise.resolve({});
      sent.push(args.dirs);
      // The first send is slow and then fails.
      return sent.length === 1
        ? new Promise((_, reject) => {
            release = () => reject(new Error("busy"));
          })
        : Promise.resolve();
    });

    const first = updateSetting("claudeExtraDirs", [{ path: "/a" }]);
    const second = updateSetting("claudeExtraDirs", [{ path: "/b" }]);
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    release();
    await Promise.all([first, second]);
    expect(sent).toEqual([[{ path: "/a" }], [{ path: "/b" }]]);
  });

  it("sends the tray dot as on only while the reset watch is on too", async () => {
    mockInvoke.mockResolvedValue(undefined);
    const { settings, updateSetting } = await loadSettingsModule();
    mockInvoke.mockClear();
    await updateSetting("codexResetDot", true);
    await updateSetting("codexResetWatch", true);
    await updateSetting("codexResetWatch", false);
    const sent = mockInvoke.mock.calls.filter((call) => call[0] === "set_codex_reset_dot");
    expect(sent.map((call) => call[1])).toEqual([{ enabled: false }, { enabled: true }, { enabled: false }]);
    expect(get(settings).codexResetDot).toBe(true);
  });

  it("updates the store, persists the merged payload, and applies currency changes immediately", async () => {
    const store = makePersistedStore({
      theme: "system",
      currency: "USD",
      hiddenModels: ["haiku"],
    });
    mockLoad.mockResolvedValueOnce(store);

    const { loadSettings, settings, updateSetting } = await loadSettingsModule();
    await loadSettings();
    mockSetCurrency.mockClear();

    await updateSetting("currency", "GBP");

    expect(get(settings).currency).toBe("GBP");
    expect(store.set).toHaveBeenCalledWith(
      "settings",
      expect.objectContaining({
        currency: "GBP",
        hiddenModels: ["haiku"],
      }),
    );
    expect(store.set.mock.calls[0]?.[1]).not.toHaveProperty("cursorApiKey");
    await vi.waitFor(() => {
      expect(store.save).toHaveBeenCalledTimes(1);
    });
    expect(mockSetCurrency).toHaveBeenCalledWith("GBP");
  });

  it("logs and persists the normalized value when an update input is invalid", async () => {
    const store = makePersistedStore({
      currency: "USD",
    });
    mockLoad.mockResolvedValueOnce(store);

    const { loadSettings, settings, updateSetting } = await loadSettingsModule();
    await loadSettings();
    mockSetCurrency.mockClear();

    await updateSetting("currency", "cad" as unknown as Settings["currency"]);

    expect(get(settings).currency).toBe("USD");
    expect(store.set).toHaveBeenCalledWith(
      "settings",
      expect.objectContaining({
        currency: "USD",
      }),
    );
    expect(mockSetCurrency).toHaveBeenCalledWith("USD");
  });

  it("persists language changes to settings.json without touching document lang", async () => {
    // <html lang> is applied by bootstrap and the language control, like theme.
    const root = { lang: "en" };
    vi.stubGlobal("document", { documentElement: root });
    const store = makePersistedStore({ language: "auto" });
    mockLoad.mockResolvedValueOnce(store);

    const { loadSettings, settings, updateSetting } = await loadSettingsModule();
    await loadSettings();

    await updateSetting("language", "zh-Hans");

    expect(get(settings).language).toBe("zh-Hans");
    expect(root.lang).toBe("en");
    expect(store.set).toHaveBeenCalledWith(
      "settings",
      expect.objectContaining({ language: "zh-Hans" }),
    );
  });

  it("keeps the in-memory update and warns when persistence fails", async () => {
    const store = makePersistedStore({
      theme: "system",
      currency: "USD",
      brandTheming: true,
    });
    store.set.mockRejectedValueOnce(new Error("disk full"));
    mockLoad.mockResolvedValueOnce(store);

    const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});
    const { loadSettings, settings, updateSetting } = await loadSettingsModule();
    await loadSettings();

    await updateSetting("brandTheming", false);

    expect(get(settings).brandTheming).toBe(false);
    expect(store.save).not.toHaveBeenCalled();
    expect(warnSpy).toHaveBeenCalledWith(
      "Failed to persist settings:",
      expect.any(Error),
    );
  });

  it("normalizes header tab changes so the default provider stays visible", async () => {
    const store = makePersistedStore({
      defaultProvider: "codex",
      headerTabs: DEFAULT_HEADER_TABS,
    });
    mockLoad.mockResolvedValueOnce(store);

    const { loadSettings, settings, updateSetting } = await loadSettingsModule();
    await loadSettings();

    await updateSetting("headerTabs", {
      all: { label: "Overview", enabled: true },
      claude: { label: "Claude Code", enabled: false },
      codex: { label: "Codex", enabled: false },
      cursor: { label: "Cursor", enabled: true },
    });

    expect(get(settings).defaultProvider).toBe("all");
    expect(store.set).toHaveBeenCalledWith(
      "settings",
      expect.objectContaining({
        defaultProvider: "all",
        headerTabs: {
          all: { label: "Overview", enabled: true },
          claude: { label: "Claude Code", enabled: false },
          codex: { label: "Codex", enabled: false },
          cursor: { label: "Cursor", enabled: true },
          kimi: { label: "Kimi", enabled: true },
          gemini: { label: "Gemini", enabled: true },
        },
      }),
    );
  });
});

describe("theme and provider application", () => {
  it("writes the expected data attributes onto the document root", async () => {
    const root = {
      setAttribute: vi.fn(),
      removeAttribute: vi.fn(),
    };
    vi.stubGlobal("document", {
      documentElement: root,
    });

    const { applyTheme, applyProvider } = await loadSettingsModule();

    applyTheme("light");
    expect(root.setAttribute).toHaveBeenCalledWith("data-theme", "light");

    applyTheme("system");
    expect(root.removeAttribute).toHaveBeenCalledWith("data-theme");

    applyProvider("codex", true);
    expect(root.setAttribute).toHaveBeenCalledWith("data-provider", "codex");

    applyProvider("all", true);
    applyProvider("claude", false);
    expect(root.removeAttribute).toHaveBeenCalledWith("data-provider");
  });
});


describe("period mode compatibility", () => {
  it("fixes legacy week starts to Monday while preserving the rolling choice", async () => {
    mockLoad.mockResolvedValue(makePersistedStore({ weekStart: "sun", rollingPeriods: true }));
    const { loadSettings } = await loadSettingsModule();
    const saved = await loadSettings();
    expect(saved.weekStart).toBe("mon");
    expect(saved.rollingPeriods).toBe(true);
  });

  it("waits for the backend mode before the caller refreshes usage", async () => {
    mockLoad.mockResolvedValue(makePersistedStore());
    const { updateSetting } = await loadSettingsModule();
    let resolveConfig!: () => void;
    mockInvoke.mockImplementation((command: string) => command === "set_period_config"
      ? new Promise<void>(resolve => { resolveConfig = resolve; })
      : Promise.resolve());
    let finished = false;
    const update = updateSetting("rollingPeriods", true).then(() => { finished = true; });
    await Promise.resolve();
    expect(mockInvoke).toHaveBeenCalledWith("set_period_config", { weekStart: "mon", rolling: true });
    expect(finished).toBe(false);
    resolveConfig();
    await update;
    expect(finished).toBe(true);
  });
});

describe("hideUndetectedTabs", () => {
  it("hides sources the backend never saw, without touching the saved tabs", async () => {
    const { hideUndetectedTabs, DEFAULT_HEADER_TABS, getVisibleHeaderProviders } = await import("./settings.js");
    expect(hideUndetectedTabs(DEFAULT_HEADER_TABS, null)).toBe(DEFAULT_HEADER_TABS);
    const visible = getVisibleHeaderProviders(hideUndetectedTabs(DEFAULT_HEADER_TABS, ["claude", "gemini"]));
    expect(visible).toEqual(["all", "claude", "gemini"]);
    expect(DEFAULT_HEADER_TABS.kimi.enabled).toBe(true);
    expect(hideUndetectedTabs(DEFAULT_HEADER_TABS, [])).toBe(DEFAULT_HEADER_TABS);
  });
});
