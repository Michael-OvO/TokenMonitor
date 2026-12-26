import { createDefaultHeaderTabs, effectiveIntegrationIds } from "./providerMetadata.js";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { get } from "svelte/store";
import { initializeRuntimeFromSettings } from "./bootstrap.js";
import { activePeriod, activeProvider } from "./stores/usage.js";
import type { Settings } from "./stores/settings.js";

let mockIsMacOS = true;
let mockUsesFloatingStatusWidget = false;
let mockIsWindows = false;

// Mock platform helpers so tests exercise all IPC paths deterministically.
vi.mock("./utils/platform.js", () => ({
  isMacOS: () => mockIsMacOS,
  isWindows: () => mockIsWindows,
  usesFloatingStatusWidget: () => mockUsesFloatingStatusWidget,
}));

// Mock updater store so bootstrap tests don't depend on Tauri event listeners.
vi.mock("./stores/updater.js", () => ({
  installUpdaterListeners: vi.fn().mockResolvedValue(undefined),
  hydrateUpdater: vi.fn().mockResolvedValue(undefined),
}));

function makeSettings(overrides: Partial<Settings> = {}): Settings {
  return {
    theme: "dark",
    language: "auto",
    defaultProvider: "claude",
    defaultPeriod: "day",
    refreshInterval: 30,
    costAlertThreshold: 0,
    launchAtLogin: false,
    showDockIcon: false,
    currency: "USD",
    hiddenModels: [],
    headerTabs: {
      all: { label: "All", enabled: true },
      claude: { label: "Claude", enabled: true },
      codex: { label: "Codex", enabled: true },
      cursor: { label: "Cursor", enabled: true },
    },
    brandTheming: true,
    trayConfig: {
      barDisplay: 'both',
      barProvider: 'claude',
      barProviders: ["claude", "codex"],
      floatBallBarProviders: ["claude", "codex"],
      showPercentages: false,
      percentageFormat: 'compact',
      showCost: true,
      costPrecision: 'full',
      showIcon: true,
    },
    glassEffect: true,
    showCardDetails: true,
    shrinkImmediately: false,
    displayScale: "auto",
    floatBall: false,
    sshHosts: [],
    claudeExtraDirs: [],
    remoteDeviceIncludes: [],
    debugLogging: false,
    cursorApiKey: "",
    keychainAccessRequested: false,
    rateLimitsEnabled: false,
    hasSeenWelcome: true,
    lastOnboardedVersion: "0.12.0",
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
    showProjects: true,
    showDailyPlan: true,
    celebratedResets: {},
    ...overrides,
  };
}

beforeEach(() => {
  activeProvider.set("claude");
  activePeriod.set("day");
  mockIsMacOS = true;
  mockIsWindows = false;
  mockUsesFloatingStatusWidget = false;
});

describe("initializeRuntimeFromSettings", () => {
  it("tells the backend which integrations the header tabs enable", async () => {
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    const headerTabs = createDefaultHeaderTabs();
    headerTabs.codex = { ...headerTabs.codex, enabled: false };
    const saved = makeSettings({ headerTabs });

    await initializeRuntimeFromSettings(saved, {
      invokeFn,
      applyThemeFn: vi.fn(),
      applyGlassFn: vi.fn(),
      syncNativeWindowThemeFn: vi.fn().mockResolvedValue(undefined),
      syncNativeWindowSurfaceFn: vi.fn().mockResolvedValue(undefined),
    });

    expect(invokeFn).toHaveBeenCalledWith("set_enabled_integrations", {
      ids: ["claude", "cursor", "kimi", "gemini"],
    });
  });

  it("pushes every integration when no integration tab is enabled", async () => {
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    const headerTabs = createDefaultHeaderTabs();
    for (const id of ["claude", "codex", "cursor", "kimi", "gemini"]) {
      headerTabs[id] = { ...headerTabs[id], enabled: false };
    }
    const saved = makeSettings({ headerTabs });

    await initializeRuntimeFromSettings(saved, {
      invokeFn,
      applyThemeFn: vi.fn(),
      applyGlassFn: vi.fn(),
      syncNativeWindowThemeFn: vi.fn().mockResolvedValue(undefined),
      syncNativeWindowSurfaceFn: vi.fn().mockResolvedValue(undefined),
    });

    expect(invokeFn).toHaveBeenCalledWith("set_enabled_integrations", {
      ids: ["claude", "codex", "cursor", "kimi", "gemini"],
    });
  });

  it("applies provider/period stores and forwards refresh interval to the backend", async () => {
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    const applyThemeFn = vi.fn();
    const applyGlassFn = vi.fn();
    const applyLanguageFn = vi.fn().mockReturnValue("zh-Hans");
    const syncNativeWindowThemeFn = vi.fn().mockResolvedValue(undefined);
    const syncNativeWindowSurfaceFn = vi.fn().mockResolvedValue(undefined);
    const saved = makeSettings({
      theme: "system",
      language: "zh-Hans",
      defaultProvider: "codex",
      defaultPeriod: "month",
      refreshInterval: 300,
    });

    const runtime = await initializeRuntimeFromSettings(saved, {
      invokeFn,
      applyThemeFn,
      applyGlassFn,
      applyLanguageFn,
      syncNativeWindowThemeFn,
      syncNativeWindowSurfaceFn,
    });

    expect(applyThemeFn).toHaveBeenCalledWith("system");
    expect(applyGlassFn).toHaveBeenCalledWith(true);
    expect(applyLanguageFn).toHaveBeenCalledWith("zh-Hans");
    expect(invokeFn).toHaveBeenCalledWith("set_language", { locale: "zh-Hans" });
    expect(syncNativeWindowThemeFn).toHaveBeenCalledWith("system");
    // Native glass effect is applied via Tauri Window API (setEffects), not invokeFn.
    expect(invokeFn).toHaveBeenCalledWith("set_dock_icon_visible", { visible: false });
    expect(syncNativeWindowSurfaceFn).toHaveBeenCalledWith();
    expect(invokeFn).toHaveBeenCalledWith("set_refresh_interval", { interval: 300 });
    expect(invokeFn).toHaveBeenCalledWith("set_enabled_integrations", {
      ids: effectiveIntegrationIds(saved.headerTabs),
    });
    expect(invokeFn).toHaveBeenCalledWith("set_period_config", { weekStart: "mon", rolling: false });
    expect(invokeFn).toHaveBeenCalledWith("set_usage_access_enabled", { enabled: true });
    expect(invokeFn).toHaveBeenCalledWith("set_cursor_auth_config", {
      apiKey: "",
    });
    expect(invokeFn).toHaveBeenCalledWith("set_tray_config", {
      config: expect.objectContaining({ showCost: true }),
      claudeUtil: null,
      codexUtil: null,
      cursorUtil: null,
    });
    // The tray, the Cursor meter label and the float ball are formatted in
    // Rust, which cannot read the settings store — so the currency has to be
    // pushed across, or those surfaces silently stay in dollars.
    expect(invokeFn).toHaveBeenCalledWith("set_currency", { code: saved.currency });
    expect(get(activeProvider)).toBe("codex");
    expect(get(activePeriod)).toBe("month");
    expect(runtime).toEqual({ provider: "codex", period: "month" });
  });

  it("keeps local startup state even when refresh interval IPC fails", async () => {
    const invokeFn = vi.fn().mockRejectedValue(new Error("ipc not ready"));
    const applyThemeFn = vi.fn();
    const applyGlassFn = vi.fn();
    const syncNativeWindowThemeFn = vi.fn().mockResolvedValue(undefined);
    const syncNativeWindowSurfaceFn = vi.fn().mockResolvedValue(undefined);
    const saved = makeSettings({
      defaultProvider: "codex",
      defaultPeriod: "5h",
      refreshInterval: 0,
    });

    await expect(
      initializeRuntimeFromSettings(saved, {
        invokeFn,
        applyThemeFn,
        applyGlassFn,
        syncNativeWindowThemeFn,
        syncNativeWindowSurfaceFn,
      }),
    ).resolves.toEqual({
      provider: "codex",
      period: "5h",
    });

    expect(applyThemeFn).toHaveBeenCalledWith("dark");
    expect(applyGlassFn).toHaveBeenCalledWith(true);
    expect(syncNativeWindowThemeFn).toHaveBeenCalledWith("dark");
    expect(invokeFn).toHaveBeenCalledWith("set_dock_icon_visible", { visible: false });
    expect(syncNativeWindowSurfaceFn).toHaveBeenCalledWith();
    expect(get(activeProvider)).toBe("codex");
    expect(get(activePeriod)).toBe("5h");
  });

  it("keeps usage access disabled until the first-run disclosure is dismissed", async () => {
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    const applyGlassFn = vi.fn();
    const applyThemeFn = vi.fn();
    const syncNativeWindowThemeFn = vi.fn().mockResolvedValue(undefined);
    const syncNativeWindowSurfaceFn = vi.fn().mockResolvedValue(undefined);

    await initializeRuntimeFromSettings(
      makeSettings({ hasSeenWelcome: false }),
      { invokeFn, applyThemeFn, applyGlassFn, syncNativeWindowThemeFn, syncNativeWindowSurfaceFn },
    );

    expect(invokeFn).toHaveBeenCalledWith("set_usage_access_enabled", { enabled: false });
  });

  it("enables usage access and Cursor auth before the first tray config sync", async () => {
    const invokeOrder: string[] = [];
    const invokeFn = vi.fn().mockImplementation(async (cmd: string) => {
      invokeOrder.push(cmd);
    });
    const applyGlassFn = vi.fn();
    const applyThemeFn = vi.fn();
    const syncNativeWindowThemeFn = vi.fn().mockResolvedValue(undefined);
    const syncNativeWindowSurfaceFn = vi.fn().mockResolvedValue(undefined);

    await initializeRuntimeFromSettings(makeSettings(), {
      invokeFn,
      applyThemeFn,
      applyGlassFn,
      syncNativeWindowThemeFn,
      syncNativeWindowSurfaceFn,
    });

    const accessIdx = invokeOrder.indexOf("set_usage_access_enabled");
    const authIdx = invokeOrder.indexOf("set_cursor_auth_config");
    const trayIdx = invokeOrder.indexOf("set_tray_config");
    expect(accessIdx).toBeGreaterThanOrEqual(0);
    expect(authIdx).toBeGreaterThanOrEqual(0);
    expect(trayIdx).toBeGreaterThanOrEqual(0);
    expect(accessIdx).toBeLessThan(trayIdx);
    expect(authIdx).toBeLessThan(trayIdx);
  });

  it("starts the refresh loop without waiting for the tray paint or the float ball", async () => {
    // At launch these compute the day cost cold, which can take seconds.
    const slow = new Set(["set_currency", "set_tray_config", "create_float_ball"]);
    const invokeFn = vi.fn().mockImplementation((cmd: string) =>
      slow.has(cmd) ? new Promise<void>(() => {}) : Promise.resolve(undefined),
    );

    await initializeRuntimeFromSettings(makeSettings({ floatBall: true }), {
      invokeFn,
      applyThemeFn: vi.fn(),
      applyGlassFn: vi.fn(),
      syncNativeWindowThemeFn: vi.fn().mockResolvedValue(undefined),
      syncNativeWindowSurfaceFn: vi.fn().mockResolvedValue(undefined),
    });

    expect(invokeFn).toHaveBeenCalledWith("refresh_ready");
    const sent = invokeFn.mock.calls.map(([cmd]) => cmd);
    expect(sent).toEqual(expect.arrayContaining([...slow]));
  });

  it("tells the refresh loop it may start once the settings its first cycle reads have settled", async () => {
    let settleIntegrations!: () => void;
    const invokeFn = vi.fn().mockImplementation((cmd: string) =>
      cmd === "set_enabled_integrations"
        ? new Promise<void>((resolve) => {
            settleIntegrations = resolve;
          })
        : Promise.resolve(undefined),
    );

    const init = initializeRuntimeFromSettings(makeSettings(), {
      invokeFn,
      applyThemeFn: vi.fn(),
      applyGlassFn: vi.fn(),
      syncNativeWindowThemeFn: vi.fn().mockResolvedValue(undefined),
      syncNativeWindowSurfaceFn: vi.fn().mockResolvedValue(undefined),
    });
    await vi.waitFor(() =>
      expect(invokeFn).toHaveBeenCalledWith("set_enabled_integrations", expect.anything()),
    );
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(invokeFn).not.toHaveBeenCalledWith("refresh_ready");

    settleIntegrations();
    await init;

    const callOrder = (cmd: string) =>
      invokeFn.mock.invocationCallOrder[invokeFn.mock.calls.findIndex(([name]) => name === cmd)];
    expect(invokeFn).toHaveBeenCalledWith("refresh_ready");
    expect(callOrder("refresh_ready")).toBeGreaterThan(callOrder("set_enabled_integrations"));
  });

  it("forwards stored Cursor auth config on startup", async () => {
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    const applyGlassFn = vi.fn();
    const applyThemeFn = vi.fn();
    const syncNativeWindowThemeFn = vi.fn().mockResolvedValue(undefined);
    const syncNativeWindowSurfaceFn = vi.fn().mockResolvedValue(undefined);

    await initializeRuntimeFromSettings(makeSettings({ cursorApiKey: "key_test" }), {
      invokeFn,
      applyThemeFn,
      applyGlassFn,
      syncNativeWindowThemeFn,
      syncNativeWindowSurfaceFn,
    });

    expect(invokeFn).toHaveBeenCalledWith("set_cursor_auth_config", {
      apiKey: "key_test",
    });
  });

  it("falls back to a visible provider when the saved default tab is hidden", async () => {
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    const applyGlassFn = vi.fn();
    const applyThemeFn = vi.fn();
    const syncNativeWindowThemeFn = vi.fn().mockResolvedValue(undefined);
    const syncNativeWindowSurfaceFn = vi.fn().mockResolvedValue(undefined);

    const runtime = await initializeRuntimeFromSettings(
      makeSettings({
        defaultProvider: "codex",
        headerTabs: {
          all: { label: "Overview", enabled: true },
          claude: { label: "Claude", enabled: false },
          codex: { label: "Codex", enabled: false },
          cursor: { label: "Cursor", enabled: true },
          kimi: { label: "Kimi", enabled: true },
          gemini: { label: "Gemini", enabled: true },
        },
      }),
      { invokeFn, applyThemeFn, applyGlassFn, syncNativeWindowThemeFn, syncNativeWindowSurfaceFn },
    );

    expect(get(activeProvider)).toBe("all");
    expect(runtime).toEqual({ provider: "all", period: "day" });
  });

  it("applies glass effect on startup", async () => {
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    const applyGlassFn = vi.fn();
    const applyThemeFn = vi.fn();
    const syncNativeWindowThemeFn = vi.fn().mockResolvedValue(undefined);
    const syncNativeWindowSurfaceFn = vi.fn().mockResolvedValue(undefined);

    await initializeRuntimeFromSettings(
      makeSettings({ glassEffect: true }),
      { invokeFn, applyThemeFn, applyGlassFn, syncNativeWindowThemeFn, syncNativeWindowSurfaceFn },
    );

    expect(applyGlassFn).toHaveBeenCalledWith(true);
    expect(syncNativeWindowThemeFn).toHaveBeenCalledWith("dark");
    // Native glass effect is applied via Tauri Window API (setEffects), not invokeFn.
    expect(invokeFn).toHaveBeenCalledWith("set_dock_icon_visible", { visible: false });
    expect(syncNativeWindowSurfaceFn).toHaveBeenCalledWith();
  });

  it("does not enable glass when setting is false", async () => {
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    const applyGlassFn = vi.fn();
    const applyThemeFn = vi.fn();
    const syncNativeWindowThemeFn = vi.fn().mockResolvedValue(undefined);
    const syncNativeWindowSurfaceFn = vi.fn().mockResolvedValue(undefined);

    await initializeRuntimeFromSettings(
      makeSettings({ glassEffect: false }),
      { invokeFn, applyThemeFn, applyGlassFn, syncNativeWindowThemeFn, syncNativeWindowSurfaceFn },
    );

    expect(applyGlassFn).toHaveBeenCalledWith(false);
    expect(syncNativeWindowThemeFn).toHaveBeenCalledWith("dark");
    // Native glass effect is applied via Tauri Window API (setEffects), not invokeFn.
    expect(invokeFn).toHaveBeenCalledWith("set_dock_icon_visible", { visible: false });
    expect(syncNativeWindowSurfaceFn).toHaveBeenCalledWith();
  });

  it("applies dock icon visibility on startup", async () => {
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    const applyGlassFn = vi.fn();
    const applyThemeFn = vi.fn();
    const syncNativeWindowThemeFn = vi.fn().mockResolvedValue(undefined);
    const syncNativeWindowSurfaceFn = vi.fn().mockResolvedValue(undefined);

    await initializeRuntimeFromSettings(
      makeSettings({ showDockIcon: true }),
      { invokeFn, applyThemeFn, applyGlassFn, syncNativeWindowThemeFn, syncNativeWindowSurfaceFn },
    );

    expect(invokeFn).toHaveBeenCalledWith("set_dock_icon_visible", { visible: true });
  });

  it("creates the floating widget when floatBall setting is enabled", async () => {
    mockIsMacOS = false;
    mockUsesFloatingStatusWidget = true;
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    const applyGlassFn = vi.fn();
    const applyThemeFn = vi.fn();
    const syncNativeWindowThemeFn = vi.fn().mockResolvedValue(undefined);
    const syncNativeWindowSurfaceFn = vi.fn().mockResolvedValue(undefined);

    await initializeRuntimeFromSettings(
      makeSettings({ floatBall: true }),
      { invokeFn, applyThemeFn, applyGlassFn, syncNativeWindowThemeFn, syncNativeWindowSurfaceFn },
    );

    expect(invokeFn).toHaveBeenCalledWith("create_float_ball");
  });

  it("does not create the floating widget when floatBall setting is disabled", async () => {
    mockIsMacOS = false;
    mockUsesFloatingStatusWidget = true;
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    const applyGlassFn = vi.fn();
    const applyThemeFn = vi.fn();
    const syncNativeWindowThemeFn = vi.fn().mockResolvedValue(undefined);
    const syncNativeWindowSurfaceFn = vi.fn().mockResolvedValue(undefined);

    await initializeRuntimeFromSettings(
      makeSettings({ floatBall: false }),
      { invokeFn, applyThemeFn, applyGlassFn, syncNativeWindowThemeFn, syncNativeWindowSurfaceFn },
    );

    expect(invokeFn).not.toHaveBeenCalledWith("create_float_ball");
  });
});
