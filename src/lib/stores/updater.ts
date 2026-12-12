import { writable } from "svelte/store";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type UpdateInfo = {
  version: string;
  currentVersion: string;
  notes: string | null;
  pubDate: string | null;
};

export type DownloadProgress = {
  downloaded: number;
  total: number | null;
  percent: number | null;
};

export type InstallMode = "auto" | "manual";

export type UpdaterSnapshot = {
  available: UpdateInfo | null;
  lastCheck: string | null;
  lastCheckError: string | null;
  skippedVersions: string[];
  autoCheckEnabled: boolean;
  dismissedForSession: boolean;
  progress: DownloadProgress | null;
  currentVersion: string;
  installMode: InstallMode;
  updateChannel: string;
};

const INITIAL: UpdaterSnapshot = {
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
};

export const updaterStore = writable<UpdaterSnapshot>(INITIAL);

type RustUpdaterState = {
  available: UpdateInfo | null;
  lastCheck: string | null;
  lastCheckError: string | null;
  skippedVersions: string[];
  autoCheckEnabled: boolean;
  progress: DownloadProgress | null;
  dismissedForSession: boolean;
  updateChannel: string;
};

type StatusPayload = {
  state: RustUpdaterState;
  currentVersion: string;
  installMode: InstallMode;
};

function project(payload: StatusPayload): UpdaterSnapshot {
  return {
    available: payload.state.available,
    lastCheck: payload.state.lastCheck,
    lastCheckError: payload.state.lastCheckError,
    skippedVersions: payload.state.skippedVersions,
    autoCheckEnabled: payload.state.autoCheckEnabled,
    dismissedForSession: payload.state.dismissedForSession,
    progress: payload.state.progress,
    currentVersion: payload.currentVersion,
    installMode: payload.installMode,
    updateChannel: payload.state.updateChannel ?? "main",
  };
}

export async function hydrateUpdater(): Promise<void> {
  try {
    const payload = await invoke<StatusPayload>("updater_status");
    updaterStore.set(project(payload));
  } catch {
    // leave defaults; the Rust side will emit status-changed later.
  }
}

let listenersInstalled = false;
export async function installUpdaterListeners(): Promise<void> {
  if (listenersInstalled) return;
  listenersInstalled = true;
  await listen("updater://status-changed", () => {
    hydrateUpdater();
  });
  await listen<DownloadProgress>("updater://progress", (e) => {
    updaterStore.update((s) => ({ ...s, progress: e.payload }));
  });
}

export async function checkNow(): Promise<void> {
  await invoke("updater_check_now");
}

export async function installUpdate(): Promise<void> {
  await invoke("updater_install");
}

export async function skipVersion(version: string): Promise<void> {
  await invoke("updater_skip_version", { version });
}

/** Undo a skip: the version shows in the banner and the tray badge again. */
export async function unskipVersion(version: string): Promise<void> {
  await invoke("updater_unskip_version", { version });
}

/** Whether the available version was skipped. */
export function isSkippedUpdate(s: UpdaterSnapshot): boolean {
  return s.available != null && s.skippedVersions.includes(s.available.version);
}

/** The banner hides a skipped version and one dismissed this session. */
export function bannerVisible(s: UpdaterSnapshot): boolean {
  return s.available != null && !s.dismissedForSession && !isSkippedUpdate(s);
}

/** Settings always offers the available version, skipped or dismissed, so a
 * skip can be taken back and the version installed later. */
export function settingsInstallVisible(s: UpdaterSnapshot): boolean {
  return s.available != null;
}

export async function dismissBanner(): Promise<void> {
  await invoke("updater_dismiss");
}

export async function setAutoCheck(enabled: boolean): Promise<void> {
  await invoke("updater_set_auto_check", { enabled });
}

export async function setChannel(channel: string): Promise<void> {
  await invoke("updater_set_channel", { channel });
}

export type ChannelInfo = {
  id: string;
  label: string;
  owner: string;
  repo: string;
  hasReleases: boolean;
};

export async function discoverChannels(): Promise<ChannelInfo[]> {
  return invoke<ChannelInfo[]>("updater_discover_channels");
}

export type ChannelKey = {
  pubkey: string;
  fingerprint: string;
  trusted: boolean;
};

export async function fetchChannelPubkey(channel: string): Promise<ChannelKey> {
  return invoke<ChannelKey>("updater_fetch_channel_pubkey", { channel });
}

export async function forgetChannelPubkey(channel: string): Promise<void> {
  await invoke("updater_forget_channel_pubkey", { channel });
}

/** The release page of `version` in the repository `channel` updates from. */
export function releasePageUrl(channel: string, version: string): string {
  const repo = !channel || channel === "main" ? "Michael-OvO/TokenMonitor" : channel;
  return `https://github.com/${repo}/releases/tag/v${version}`;
}

export async function trustChannelPubkey(channel: string, pubkey: string): Promise<void> {
  await invoke("updater_trust_channel_pubkey", { channel, pubkey });
}
