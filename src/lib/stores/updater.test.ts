import { describe, it, expect, vi, beforeEach } from "vitest";

// Mock @tauri-apps/api/core and /event before importing the store.
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

import { invoke } from "@tauri-apps/api/core";
import {
  updaterStore,
  hydrateUpdater,
  checkNow,
  installUpdate,
  skipVersion,
  unskipVersion,
  bannerVisible,
  settingsInstallVisible,
  isSkippedUpdate,
  dismissBanner,
  setAutoCheck,
} from "./updater.js";

const mockInvoke = vi.mocked(invoke);

beforeEach(() => {
  mockInvoke.mockReset();
  updaterStore.set({
    available: null,
    lastCheck: null,
    lastCheckError: null,
    skippedVersions: [],
    autoCheckEnabled: true,
    dismissedForSession: false,
    progress: null,
    currentVersion: "0.0.0",
    installMode: "auto",
    updateChannel: "main",
  });
});

describe("updater store", () => {
  it("hydrate fetches status from IPC", async () => {
    mockInvoke.mockResolvedValueOnce({
      state: {
        available: { version: "0.8.0", currentVersion: "0.7.2", notes: null, pubDate: null },
        lastCheck: "2026-04-18T00:00:00Z",
        lastCheckError: null,
        skippedVersions: [],
        autoCheckEnabled: true,
        progress: null,
        dismissedForSession: false,
      },
      currentVersion: "0.7.2",
      installMode: "auto",
    });
    await hydrateUpdater();
    const s = getStoreValue();
    expect(s.available?.version).toBe("0.8.0");
    expect(s.currentVersion).toBe("0.7.2");
    expect(s.installMode).toBe("auto");
  });

  it("checkNow calls updater_check_now", async () => {
    mockInvoke.mockResolvedValueOnce(undefined);
    await checkNow();
    expect(mockInvoke).toHaveBeenCalledWith("updater_check_now");
  });

  it("installUpdate calls updater_install", async () => {
    mockInvoke.mockResolvedValueOnce(undefined);
    await installUpdate();
    expect(mockInvoke).toHaveBeenCalledWith("updater_install");
  });

  it("skipVersion passes version argument", async () => {
    mockInvoke.mockResolvedValueOnce(undefined);
    await skipVersion("0.8.0");
    expect(mockInvoke).toHaveBeenCalledWith("updater_skip_version", { version: "0.8.0" });
  });

  it("dismissBanner calls updater_dismiss", async () => {
    mockInvoke.mockResolvedValueOnce(undefined);
    await dismissBanner();
    expect(mockInvoke).toHaveBeenCalledWith("updater_dismiss");
  });

  it("setAutoCheck passes enabled flag", async () => {
    mockInvoke.mockResolvedValueOnce(undefined);
    await setAutoCheck(false);
    expect(mockInvoke).toHaveBeenCalledWith("updater_set_auto_check", { enabled: false });
  });
});

function getStoreValue() {
  let v: any;
  updaterStore.subscribe((val) => (v = val))();
  return v;
}

describe("skipped versions", () => {
  const base = {
    available: { version: "0.24.0", currentVersion: "0.23.0", notes: null, pubDate: null },
    lastCheck: null,
    lastCheckError: null,
    skippedVersions: [] as string[],
    autoCheckEnabled: true,
    dismissedForSession: false,
    progress: null,
    currentVersion: "0.23.0",
    installMode: "auto" as const,
    updateChannel: "main",
  };

  it("hides a skipped version from the banner but not from Settings", () => {
    const skipped = { ...base, skippedVersions: ["0.24.0"] };
    expect(isSkippedUpdate(skipped)).toBe(true);
    expect(bannerVisible(skipped)).toBe(false);
    expect(settingsInstallVisible(skipped)).toBe(true);
  });

  it("keeps the Settings row after the banner is dismissed", () => {
    const dismissed = { ...base, dismissedForSession: true };
    expect(bannerVisible(dismissed)).toBe(false);
    expect(settingsInstallVisible(dismissed)).toBe(true);
  });

  it("shows neither without an available update", () => {
    const none = { ...base, available: null };
    expect(bannerVisible(none)).toBe(false);
    expect(settingsInstallVisible(none)).toBe(false);
    expect(isSkippedUpdate(none)).toBe(false);
  });

  it("a skip of an older version does not hide a newer one", () => {
    const older = { ...base, skippedVersions: ["0.23.5"] };
    expect(bannerVisible(older)).toBe(true);
  });

  it("unskipVersion invokes the backend", async () => {
    mockInvoke.mockResolvedValue(undefined);
    await unskipVersion("0.24.0");
    expect(mockInvoke).toHaveBeenCalledWith("updater_unskip_version", { version: "0.24.0" });
  });
});
