import { describe, expect, it } from "vitest";
import type { Settings } from "../stores/settings.js";
import { getMessages } from "../i18n/index.js";
import { getPermissionSurfaces, permissionSurfaceById } from "./surfaces.js";

const EN = getMessages("en");
const ZH = getMessages("zh-Hans");

function settings(overrides: Partial<Settings> = {}): Settings {
  return {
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
    headerTabs: {
      all: { label: "All", enabled: true },
      claude: { label: "Claude", enabled: true },
      codex: { label: "Codex", enabled: true },
      cursor: { label: "Cursor", enabled: true },
    },
    brandTheming: true,
    trayConfig: {
      barDisplay: "both",
      barProvider: "claude",
      barProviders: ["claude", "codex"],
      floatBallBarProviders: ["claude", "codex"],
      showPercentages: false,
      percentageFormat: "compact",
      showCost: true,
      costPrecision: "full",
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
    keychainAccessRequested: false,
    rateLimitsEnabled: false,
    hasSeenWelcome: false,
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
    ...overrides,
  };
}

describe("permission surfaces", () => {
  it("documents every surfaced permission with a request policy and copy", () => {
    const surfaces = getPermissionSurfaces(settings(), { macos: true }, EN);

    expect(surfaces.length).toBeGreaterThan(0);
    for (const surface of surfaces) {
      expect(surface.title).not.toEqual("");
      expect(surface.why).not.toEqual("");
      expect(surface.requestCopy).not.toEqual("");
      expect(surface.requestPolicy).toMatch(/^[a-z_]+$/);
    }
  });

  it("surfaces the statusline as the explicit-install path for live limits", () => {
    const surfaces = getPermissionSurfaces(settings(), { macos: true }, EN);
    const statusline = permissionSurfaceById(surfaces, "claude_statusline");

    expect(statusline).toBeDefined();
    expect(statusline?.requestPolicy).toBe("explicit_install");
    // The user-visible reassurance that no OS prompt is involved is the
    // load-bearing claim of this rewrite — pin it explicitly so a future
    // copy edit can't quietly drop it.
    expect(statusline?.requestCopy).toContain("No Keychain prompt");
  });

  it("marks the statusline as Installed once the user has set it up", () => {
    const surfaces = getPermissionSurfaces(
      settings({ statuslineInstalled: true, rateLimitsEnabled: true }),
      { macos: true },
      EN,
    );
    const statusline = permissionSurfaceById(surfaces, "claude_statusline");

    expect(statusline?.status).toBe("Installed");
    expect(statusline?.tone).toBe("ok");
  });

  it("marks headless Claude Code capture as On once enabled", () => {
    const surfaces = getPermissionSurfaces(settings({ claudeOtelEnabled: true }), { macos: true }, EN);
    expect(permissionSurfaceById(surfaces, "claude_otel")?.status).toBe("On");
  });

  it("documents update checks as banner-only with no notification prompt", () => {
    const surfaces = getPermissionSurfaces(settings(), { macos: true }, EN);
    const updates = permissionSurfaceById(surfaces, "updates");

    expect(updates?.status).toBe("Banner only");
    expect(updates?.requestPolicy).toBe("never_requests_os_prompt");
  });

  it("discloses the third-party reset watch and follows its toggle", () => {
    const off = permissionSurfaceById(getPermissionSurfaces(settings(), { macos: true }, EN), "codex_reset_watch");
    expect(off?.status).toBe("Off");
    expect(off?.why).toContain("codex-reset.com");
    const on = getPermissionSurfaces(settings({ codexResetWatch: true }), { macos: true }, EN);
    expect(permissionSurfaceById(on, "codex_reset_watch")?.status).toBe("Enabled");
  });

  it("does not include any keychain surface", () => {
    const surfaces = getPermissionSurfaces(settings(), { macos: true }, EN);
    expect(surfaces.find((s) => s.id.includes("keychain" as never))).toBeUndefined();
  });

  // Three configurations reach every status value between them.
  const configs = [
    settings(),
    settings({
      hasSeenWelcome: true,
      statuslineInstalled: true,
      claudeOtelEnabled: true,
      launchAtLogin: true,
      codexResetWatch: true,
      announcedResets: true,
      sshHosts: [{ alias: "box", enabled: true, include_in_stats: true } as never],
    }),
    settings({ rateLimitsEnabled: true, statuslineInstalled: false }),
  ];
  const HAN = /\p{Script=Han}/u;

  it("words every status value in zh-Hans", () => {
    const pairs = new Map<string, string>();
    for (const config of configs) {
      const en = getPermissionSurfaces(config, { macos: true }, EN);
      const zh = getPermissionSurfaces(config, { macos: true }, ZH);
      en.forEach((surface, i) => pairs.set(surface.status, zh[i].status));
    }
    expect([...pairs.keys()].sort()).toEqual(
      ["After welcome", "Banner only", "Configured", "Enabled", "Installed", "Off", "On", "Pending install"],
    );
    for (const [en, zh] of pairs) {
      expect(zh).not.toBe(en);
      expect(zh).toMatch(HAN);
    }
  });

  it("words every title, reason and request note in zh-Hans", () => {
    for (const surface of getPermissionSurfaces(settings(), { macos: true }, ZH)) {
      expect(surface.title).toMatch(HAN);
      expect(surface.why).toMatch(HAN);
      expect(surface.requestCopy).toMatch(HAN);
    }
  });

  it("keeps every path exactly and only translates the notes beside them", () => {
    const en = getPermissionSurfaces(configs[1], { macos: true }, EN);
    const zh = getPermissionSurfaces(configs[1], { macos: true }, ZH);
    const noted: Record<string, string> = {
      "~/.codex/session_index.jsonl (session titles)": "~/.codex/session_index.jsonl",
      "<session folder>/.git (project grouping; git is never run)": "<session folder>/.git",
      "~/.claude/settings.json (statusLine entry)": "~/.claude/settings.json",
      "~/.claude/settings.json (env entries)": "~/.claude/settings.json",
      "Include files referenced by ~/.ssh/config": "~/.ssh/config",
    };
    let notedSeen = 0;
    en.forEach((surface, i) => {
      expect(zh[i].paths).toHaveLength(surface.paths.length);
      surface.paths.forEach((path, j) => {
        const zhPath = zh[i].paths[j];
        const fragment = noted[path];
        if (fragment) {
          notedSeen += 1;
          expect(zhPath).toContain(fragment);
          expect(zhPath).toMatch(HAN);
        } else {
          expect(zhPath).toBe(path);
        }
      });
    });
    expect(notedSeen).toBe(5);
  });
});
