<script lang="ts">
  import CollapsibleRow from "./CollapsibleRow.svelte";
  import SettingsDisclosure from "./SettingsDisclosure.svelte";
  import { onMount, onDestroy } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { getVersion } from "@tauri-apps/api/app";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { open, save } from "@tauri-apps/plugin-dialog";
  import {
    detectedProviders,
    getVisibleHeaderProviders,
    hideUndetectedTabs,
    settings,
    updateSetting,
    type Settings as SettingsType,
  } from "../../stores/settings.js";
  import { clearUsageCache, fetchData, activeProvider, activePeriod, activeOffset } from "../../stores/usage.js";
  import {
    exportUsageData,
    importUsageData,
    formatExportSummary,
    formatImportSummary,
  } from "../../stores/usageIo.js";
  import { updaterStore, checkNow, setAutoCheck, setChannel, discoverChannels, fetchChannelPubkey, trustChannelPubkey, forgetChannelPubkey, releasePageUrl, installUpdate, dismissBanner, settingsInstallVisible, isSkippedUpdate, unskipVersion } from "../../stores/updater.js";
  import type { ChannelInfo, ChannelKey } from "../../stores/updater.js";
  import { isMacOS } from "../../utils/platform.js";
  import type { PermissionSurfaceId } from "../../permissions/surfaces.js";
  import { currencySymbol, formatRelativeTimestamp } from "../../utils/format.js";
  import { debounce } from "../../utils/debounce.js";
  import { logger } from "../../utils/logger.js";
  import { enable, disable, isEnabled } from "@tauri-apps/plugin-autostart";
  import SegmentedControl from "../SegmentedControl.svelte";
  import ToggleSwitch from "../ToggleSwitch.svelte";

  import AppearanceSettings from "./AppearanceSettings.svelte";
  import HeaderTabsSettings from "./HeaderTabsSettings.svelte";
  import TrayConfigSettings from "./TrayConfigSettings.svelte";
  import HiddenModelsSettings from "./HiddenModelsSettings.svelte";
  import SshHostsSettings from "./SshHostsSettings.svelte";
  import ClaudeDirsSettings from "./ClaudeDirsSettings.svelte";
  import CacheWarmupSettings from "./CacheWarmupSettings.svelte";
  import PermissionDisclosure from "../PermissionDisclosure.svelte";
  import ProviderLogo from "../ProviderLogo.svelte";
  import type { ClaudeOtelSetupState, ClaudeOtelStatus } from "../../types/index.js";
  import {
    telemetryAction,
    telemetryConflictMessage,
    telemetryEnvSnippet,
    telemetryStatusView,
  } from "../../views/claudeTelemetry.js";
  import { tr } from "../../i18n/index.js";

  interface Props {
    onBack: () => void;
  }

  let { onBack }: Props = $props();
  let current = $derived($settings as SettingsType);
  let appVersion = $state("");
  let autostartError = $state<string | null>(null);
  let checking = $state(false);
  let channels = $state<ChannelInfo[]>([]);
  let channelsLoading = $state(false);

  async function loadChannels() {
    // A list with only the official channel may be a failed lookup: ask again.
    if (channels.length > 1 || channelsLoading) return;
    channelsLoading = true;
    try {
      channels = await discoverChannels();
    } catch {
      channels = [{ id: "main", label: "Michael-OvO/TokenMonitor (official)", owner: "Michael-OvO", repo: "TokenMonitor", hasReleases: true }];
    }
    channelsLoading = false;
  }

  // A fork picked in the selector whose signing key the user has not confirmed yet.
  let pendingChannel = $state<{ id: string; key: ChannelKey | null } | null>(null);
  // The confirmed key of a fork channel, shown while that channel is selected.
  let confirmedKey = $state<{ id: string; key: ChannelKey } | null>(null);
  let channelError = $state<string | null>(null);
  let channelBusy = $state(false);
  let selectedChannel = $derived(pendingChannel?.id ?? $updaterStore.updateChannel);
  // The selected channel stays in the list even when the lookup did not return it.
  let channelOptions = $derived(
    channels.some((ch) => ch.id === selectedChannel)
      ? channels.map((ch) => ({ id: ch.id, label: ch.label }))
      : [
          ...channels.map((ch) => ({ id: ch.id, label: ch.label })),
          { id: selectedChannel, label: selectedChannel === "main" ? $tr.settings.official : selectedChannel },
        ],
  );

  /** Whether `channelId` can be used now; a fork with an unconfirmed key asks first. */
  async function channelIsTrusted(channelId: string): Promise<boolean> {
    if (channelId === "main") {
      pendingChannel = null;
      return true;
    }
    pendingChannel = { id: channelId, key: null };
    let key: ChannelKey;
    try {
      key = await fetchChannelPubkey(channelId);
    } catch {
      if (pendingChannel?.id === channelId) {
        pendingChannel = null;
        channelError = $tr.settings.channelKeyUnavailable(channelId);
      }
      return false;
    }
    if (pendingChannel?.id !== channelId) return false;
    if (!key.trusted) {
      pendingChannel = { id: channelId, key };
      return false;
    }
    pendingChannel = null;
    confirmedKey = { id: channelId, key };
    return true;
  }

  async function onChannelChange(channelId: string) {
    channelError = null;
    if (!(await channelIsTrusted(channelId))) return;
    try {
      await setChannel(channelId);
    } catch (e) {
      channelError = String(e);
    }
  }

  async function trustPendingChannel() {
    const pending = pendingChannel;
    if (!pending?.key || channelBusy) return;
    channelBusy = true;
    try {
      await trustChannelPubkey(pending.id, pending.key.pubkey);
      await setChannel(pending.id);
      confirmedKey = { id: pending.id, key: { ...pending.key, trusted: true } };
    } catch (e) {
      channelError = String(e);
    } finally {
      channelBusy = false;
      if (pendingChannel?.id === pending.id) pendingChannel = null;
    }
  }

  async function forgetChannelKey(channelId: string) {
    if (channelBusy) return;
    channelBusy = true;
    channelError = null;
    try {
      await forgetChannelPubkey(channelId);
      confirmedKey = null;
    } catch (e) {
      channelError = String(e);
    } finally {
      channelBusy = false;
    }
  }

  let cursorAuthStatus = $state<CursorAuthStatus | null>(null);
  let cursorAuthMessage = $state<string | null>(null);
  let cursorExpanded = $state(false);
  let otelStatus = $state<ClaudeOtelStatus | null>(null);
  let otelSetup = $state<ClaudeOtelSetupState | null>(null);
  let otelExpanded = $state(false);
  let announcedResetsExpanded = $state(false);
  let resetWatchExpanded = $state(false);
  let otelScriptsExpanded = $state(false);
  let otelBusy = $state(false);
  let otelError = $state<string | null>(null);
  let otelCopied = $state(false);
  let otelView = $derived(telemetryStatusView(otelSetup, otelStatus, $tr));
  let otelActionLabel = $derived(telemetryAction(otelSetup, $tr));
  let otelConflict = $derived(telemetryConflictMessage(otelSetup, $tr));
  let otelSnippet = $derived(telemetryEnvSnippet(otelStatus?.port ?? 53218));
  let privacyExpanded = $state(false);
  let cursorRetrying = $state(false);
  let cursorRetryTimer: ReturnType<typeof setTimeout> | null = null;
  let cursorRetryCount = $state(0);
  let costInput = $state("50.00");
  let costEnabled = $state(true);
  let costInputFocused = $state(false);

  $effect(() => {
    costEnabled = current.costAlertThreshold > 0;
    if (!costInputFocused) {
      costInput = current.costAlertThreshold > 0 ? current.costAlertThreshold.toFixed(2) : "50.00";
    }
  });

  function handleCostBlur() {
    const val = parseFloat(costInput);
    if (!isNaN(val) && val >= 0) {
      updateSetting("costAlertThreshold", val);
      costInput = val.toFixed(2);
    } else {
      costInput = current.costAlertThreshold.toFixed(2);
    }
  }

  function handleCostKeydown(e: KeyboardEvent) {
    if (e.key === "Enter") {
      (e.target as HTMLInputElement).blur();
    }
  }
  const CURSOR_RETRY_INTERVAL_MS = 4000;
  const CURSOR_RETRY_MAX = 8;

  type CursorAuthStatus = {
    source: string;
    configured: boolean;
    message: string;
    lastWarning: string | null;
  };

  type UpdateStatus = {
    label: string;
    tone: "ok" | "warn" | "amber" | "neutral";
  };
  let updateStatus = $derived.by<UpdateStatus>(() => {
    if (checking) return { label: $tr.settings.checking, tone: "neutral" };
    const s = $updaterStore;
    if (s.available) return { label: $tr.settings.versionAvailable(s.available.version), tone: "amber" };
    if (s.lastCheckError) return { label: $tr.settings.unableToCheck, tone: "warn" };
    if (s.lastCheck) return { label: $tr.settings.upToDate, tone: "ok" };
    return { label: $tr.settings.notCheckedYet, tone: "neutral" };
  });

  const currencies = [
    { value: "USD", label: "USD ($)" },
    { value: "EUR", label: "EUR (€)" },
    { value: "GBP", label: "GBP (£)" },
    { value: "JPY", label: "JPY (¥)" },
    { value: "CNY", label: "CNY (¥)" },
  ];

  let defaultProviderOptions = $derived.by(() =>
    getVisibleHeaderProviders(hideUndetectedTabs(current.headerTabs, $detectedProviders)).map((provider) => ({
      value: provider,
      label: provider === "all" ? $tr.common.allTab : current.headerTabs[provider].label,
    })),
  );


  onMount(() => {
    // A fork channel shows its key; one kept from a build that never asked
    // gets the question now.
    if ($updaterStore.updateChannel !== "main") void channelIsTrusted($updaterStore.updateChannel);
    getVersion().then((v) => { appVersion = v; }).catch((e) => logger.debug("settings", `getVersion failed: ${e}`));
    refreshCursorAuthStatus();
    refreshOtelStatus();
    isEnabled()
      .then((enabled) => {
        if (enabled !== current.launchAtLogin) {
          updateSetting("launchAtLogin", enabled);
        }
      })
      .catch((e) => logger.debug("settings", `isEnabled check failed: ${e}`));
  });

  function handleProvider(val: string) {
    updateSetting("defaultProvider", val as SettingsType["defaultProvider"]);
  }

  function handlePeriod(val: string) {
    updateSetting("defaultPeriod", val as SettingsType["defaultPeriod"]);
  }

  async function handlePeriodMode(val: string) {
    await updateSetting("rollingPeriods", val === "rolling");
    clearUsageCache();
    activeOffset.set(0);
    await fetchData($activeProvider, $activePeriod, 0);
  }

  function handleCurrency(val: string) {
    updateSetting("currency", val as string);
  }

  function handleRefresh(val: string) {
    const interval = parseInt(val, 10) || 0;
    logger.info("settings", `Refresh interval IPC: ${interval}s`);
    updateSetting("refreshInterval", interval);
    invoke("set_refresh_interval", { interval }).catch((e) => logger.debug("settings", `set_refresh_interval failed: ${e}`));
  }

  function cursorStatusLabel(status: CursorAuthStatus | null): string {
    if (!status?.configured) return $tr.settings.notConnected;
    if (status.source === "official_api_key") return $tr.settings.officialApiKey;
    return $tr.settings.connected;
  }

  function cursorStatusTone(status: CursorAuthStatus | null): UpdateStatus["tone"] {
    if (!status?.configured) return "warn";
    return status.lastWarning ? "amber" : "ok";
  }

  async function refreshOtelStatus() {
    try {
      [otelStatus, otelSetup] = await Promise.all([
        invoke<ClaudeOtelStatus>("get_claude_otel_status"),
        invoke<ClaudeOtelSetupState>("check_claude_otel"),
      ]);
      otelError = null;
      if (otelSetup) updateSetting("claudeOtelEnabled", otelSetup.state === "on");
    } catch (e) {
      logger.debug("settings", `claude otel status failed: ${e}`);
    }
  }

  async function toggleOtel() {
    if (!otelSetup || otelBusy) return;
    otelBusy = true;
    otelError = null;
    try {
      otelSetup = await invoke<ClaudeOtelSetupState>(
        otelSetup.state === "on" ? "disable_claude_otel" : "enable_claude_otel",
      );
      updateSetting("claudeOtelEnabled", otelSetup.state === "on");
    } catch (e) {
      otelError = String(e);
    } finally {
      otelBusy = false;
    }
  }

  async function copyOtelSnippet() {
    try {
      await navigator.clipboard.writeText(otelSnippet);
      otelCopied = true;
      setTimeout(() => (otelCopied = false), 1500);
    } catch (e) {
      logger.debug("settings", `clipboard write failed: ${e}`);
    }
  }

  async function refreshCursorAuthStatus() {
    try {
      cursorAuthStatus = await invoke<CursorAuthStatus>("get_cursor_auth_status");
    } catch (error) {
      cursorAuthStatus = null;
      cursorAuthMessage = $tr.settings.cursorAuthReadFailed(String(error));
    }
  }

  async function syncCursorAuth(apiKey: string) {
    cursorAuthStatus = await invoke<CursorAuthStatus>("set_cursor_auth_config", {
      apiKey,
    });
  }

  async function clearCursorAuth() {
    cursorAuthStatus = await invoke<CursorAuthStatus>("clear_cursor_auth_config");
  }

  /** Drop the computed views after a Cursor auth change. The backend also
   *  drops its Cursor data and requests a refresh, which publishes anew. */
  async function dropViewsForCursorAuth() {
    clearUsageCache();
    await invoke("clear_payload_cache").catch((e) => logger.debug("settings", `clear_payload_cache failed: ${e}`));
  }

  // Each keystroke saves and pushes the key, but the views are dropped (and a
  // refresh requested) once typing settles, not once per character.
  const CURSOR_KEY_SETTLE_MS = 800;
  const dropViewsOnceKeySettles = debounce(() => void dropViewsForCursorAuth(), CURSOR_KEY_SETTLE_MS);

  async function handleCursorApiKeyInput(value: string) {
    await updateSetting("cursorApiKey", value);
    if (!value.trim()) {
      await clearCursorAuth();
    } else {
      await syncCursorAuth(value);
    }
    dropViewsOnceKeySettles.schedule();
  }

  async function disconnectCursorAuth() {
    dropViewsOnceKeySettles.cancel();
    await updateSetting("cursorApiKey", "");
    await clearCursorAuth();
    await dropViewsForCursorAuth();
  }

  async function openCursorDashboard() {
    const url = "https://cursor.com/dashboard";
    cursorAuthMessage = null;
    logger.info("settings", `Opening Cursor Dashboard: ${url}`);
    try {
      await openUrl(url);
    } catch (error) {
      cursorAuthMessage = $tr.settings.cursorDashboardOpenFailed(String(error));
      logger.warn("settings", `Unable to open Cursor Dashboard: ${error}`);
    }
  }

  async function handleDebugLogging(checked: boolean) {
    logger.info("settings", `Debug logging: ${checked}`);
    updateSetting("debugLogging", checked);
    try {
      await invoke("set_log_level", { level: checked ? "debug" : "info" });
    } catch (e) {
      console.error("Failed to set log level:", e);
    }
  }

  async function handleAutostart(checked: boolean) {
    logger.info("settings", `Autostart: ${checked}`);
    // Optimistically reflect the user's intent so the controlled ToggleSwitch
    // doesn't visually snap back while the plugin call is in flight. On
    // failure (e.g. a blocked registry / LaunchAgent write) roll back AND show
    // why, instead of silently reverting the switch with no feedback.
    const previous = current.launchAtLogin;
    autostartError = null;
    updateSetting("launchAtLogin", checked);
    try {
      if (checked) {
        await enable();
      } else {
        await disable();
      }
      // Reconcile against the real OS state in case the plugin coerced it.
      const actual = await isEnabled().catch(() => checked);
      if (actual !== checked) updateSetting("launchAtLogin", actual);
    } catch (e) {
      logger.error("settings", `Failed to toggle autostart: ${e}`);
      autostartError = $tr.settings.autostartFailed(checked, String(e));
      updateSetting("launchAtLogin", previous);
    }
  }

  /** "Manage →" from the read-only Permissions panel: scroll to the section
   * that owns the real control. The panel never mutates these itself. */
  function handleManagePermission(id: PermissionSurfaceId) {
    const targetId =
      id === "login_item"
        ? "settings-system"
        : id === "ssh_config"
          ? "settings-visibility"
          : null;
    if (!targetId) return;
    document
      .getElementById(targetId)
      ?.scrollIntoView({ behavior: "smooth", block: "start" });
  }


  async function handleDockIcon(checked: boolean) {
    logger.info("settings", `Dock icon: ${checked}`);
    updateSetting("showDockIcon", checked);
    try {
      await invoke("set_dock_icon_visible", { visible: checked });
    } catch (e) {
      console.error("Failed to toggle Dock icon visibility:", e);
    }
  }

  async function onCheckUpdatesNow() {
    logger.info("settings", "Manual update check requested");
    checking = true;
    try {
      await checkNow();
    } catch (e) {
      logger.warn("settings", `Update check failed: ${e}`);
    } finally {
      checking = false;
    }
  }

  function formatRelativeTime(iso: string | null): string {
    return formatRelativeTimestamp(iso, $tr);
  }

  let resetStatus = $state<"idle" | "done" | "error">("idle");
  let resetTimer: ReturnType<typeof setTimeout> | null = null;

  async function resetCache() {
    logger.info("settings", "Cache reset by user");
    clearUsageCache();
    try {
      await invoke("clear_cache");
      resetStatus = "done";
    } catch (error) {
      console.error("Failed to clear backend cache:", error);
      resetStatus = "error";
    }
    if (resetTimer) clearTimeout(resetTimer);
    resetTimer = setTimeout(() => { resetStatus = "idle"; }, 2000);
  }

  // ── Usage import / export ──
  let ioBusy = $state(false);
  let ioMessage = $state<string | null>(null);
  let ioError = $state(false);
  let importInput = $state<HTMLInputElement | null>(null);

  function exportStamp(): string {
    const d = new Date();
    const p = (n: number) => String(n).padStart(2, "0");
    return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
  }

  async function exportUsage() {
    if (ioBusy) return;
    let path: string | null;
    try {
      // The native Save panel steals focus from the webview; suppress the
      // resulting blur so the main window doesn't auto-hide while it's open.
      await invoke("suppress_next_auto_hide");
      // Native Save dialog: user picks the destination + file name.
      path = await save({
        defaultPath: `TokenMonitor-Usage-${exportStamp()}.json`,
        filters: [{ name: "JSON", extensions: ["json"] }],
      });
    } catch (e) {
      ioError = true;
      ioMessage = e instanceof Error ? e.message : String(e);
      return;
    }
    if (!path) return; // dialog cancelled
    ioBusy = true;
    ioError = false;
    ioMessage = null;
    try {
      const result = await exportUsageData(path, current.hiddenModels);
      ioMessage = formatExportSummary(result, $tr);
    } catch (e) {
      ioError = true;
      ioMessage = e instanceof Error ? e.message : String(e);
    } finally {
      ioBusy = false;
    }
  }

  async function triggerImport() {
    if (ioBusy) return;
    // The native Open panel steals focus from the webview; suppress the
    // resulting blur so the main window doesn't auto-hide while it's open.
    await invoke("suppress_next_auto_hide");
    importInput?.click();
  }

  async function onImportFileSelected(event: Event) {
    const input = event.target as HTMLInputElement;
    const file = input.files?.[0];
    input.value = ""; // allow re-selecting the same file later
    if (!file) return;
    ioBusy = true;
    ioError = false;
    ioMessage = null;
    try {
      const text = await file.text();
      const result = await importUsageData(text, file.name);
      ioMessage = formatImportSummary(result, $tr);
      // Drop the frontend payload cache so merged data shows immediately;
      // the backend also emits data-updated after the merge.
      clearUsageCache();
    } catch (e) {
      ioError = true;
      ioMessage = e instanceof Error ? e.message : String(e);
    } finally {
      ioBusy = false;
    }
  }

  // ── Auto export ──
  /** Last path segment of the chosen folder, or a prompt when none is set. */
  function autoExportFolderLabel(path: string | null): string {
    if (!path) return $tr.settings.chooseFolder;
    const parts = path.split(/[\\/]/).filter(Boolean);
    return parts[parts.length - 1] || path;
  }

  async function pushAutoExportConfig(enabled: boolean, folder: string | null) {
    try {
      // Forward the current hidden-models set so the auto-export mirror filters
      // the same models the dashboard hides.
      await invoke("set_auto_export_config", {
        enabled,
        folder,
        hiddenModels: current.hiddenModels,
      });
    } catch (e) {
      logger.debug("settings", `set_auto_export_config failed: ${e}`);
    }
  }

  /** Open the native folder picker, returning the chosen path or null. */
  async function pickAutoExportFolder(): Promise<string | null> {
    // The native picker steals focus from the webview; suppress the resulting
    // blur so the main window doesn't auto-hide while it's open.
    await invoke("suppress_next_auto_hide");
    const selected = await open({ directory: true, multiple: false });
    return typeof selected === "string" ? selected : null;
  }

  async function changeAutoExportFolder() {
    const folder = await pickAutoExportFolder();
    if (!folder) return; // picker cancelled
    updateSetting("autoExportFolder", folder);
    await pushAutoExportConfig(current.autoExportEnabled, folder);
  }

  async function handleAutoExportToggle(checked: boolean) {
    // Enabling without a destination: prompt for one first. If the user
    // cancels, leave the toggle off (it's controlled, so it snaps back).
    if (checked && !current.autoExportFolder) {
      const folder = await pickAutoExportFolder();
      if (!folder) return;
      updateSetting("autoExportFolder", folder);
      updateSetting("autoExportEnabled", true);
      await pushAutoExportConfig(true, folder);
      return;
    }
    updateSetting("autoExportEnabled", checked);
    await pushAutoExportConfig(checked, current.autoExportFolder);
  }

  // ── Update install prompt (inline row beneath "Last Checked") ──
  let updateInstalling = $state(false);
  let updateInstallError = $state<string | null>(null);
  // Shown even when the version was skipped or the banner dismissed: this is
  // where a skip is taken back.
  const updateAvailable = $derived(settingsInstallVisible($updaterStore));
  const updateSkipped = $derived(isSkippedUpdate($updaterStore));
  const updateManualInstall = $derived($updaterStore.installMode === "manual");
  const installingLabel = $derived($tr.settings.installingPercent($updaterStore.progress?.percent));

  async function onInstallUpdate() {
    const s = $updaterStore;
    if (!s.available) return;
    if (updateManualInstall) {
      await openUrl(releasePageUrl(s.updateChannel, s.available.version));
      await dismissBanner();
      return;
    }
    updateInstalling = true;
    updateInstallError = null;
    try {
      await installUpdate();
    } catch (e) {
      updateInstallError = e instanceof Error ? e.message : String(e);
      updateInstalling = false;
    }
  }

  function onCancelUpdate() {
    updateInstallError = null;
  }

  async function onUnskipUpdate() {
    const version = $updaterStore.available?.version;
    if (version) await unskipVersion(version);
  }

  function stopCursorRetry() {
    cursorRetrying = false;
    cursorRetryCount = 0;
    if (cursorRetryTimer) {
      clearTimeout(cursorRetryTimer);
      cursorRetryTimer = null;
    }
  }

  function scheduleCursorRetry() {
    cursorRetryTimer = setTimeout(async () => {
      cursorRetryCount++;
      try {
        const status = await invoke<CursorAuthStatus>("retry_cursor_auth");
        cursorAuthStatus = status;
        if (status.configured && !status.lastWarning) {
          stopCursorRetry();
          clearUsageCache();
          await invoke("clear_payload_cache").catch(() => {});
          return;
        }
      } catch (_) {
        // Retry silently
      }
      if (cursorRetryCount < CURSOR_RETRY_MAX && cursorRetrying) {
        scheduleCursorRetry();
      } else {
        stopCursorRetry();
      }
    }, CURSOR_RETRY_INTERVAL_MS);
  }

  async function openCursorAndRetry() {
    cursorAuthMessage = null;
    try {
      await invoke("open_cursor_app");
      stopCursorRetry();
      cursorRetrying = true;
      cursorRetryCount = 0;
      scheduleCursorRetry();
    } catch (error) {
      cursorAuthMessage = $tr.settings.cursorLaunchFailed(String(error));
    }
  }

  onDestroy(() => {
    stopCursorRetry();
    // A key typed just before leaving Settings still drops the old views.
    dropViewsOnceKeySettles.flush();
  });
</script>

<div class="settings">
  <!-- Header -->
  <div class="header">
    <button class="back" type="button" onclick={onBack}>
      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
        <polyline points="15 18 9 12 15 6"></polyline>
      </svg>
      <span>{$tr.settings.title}</span>
    </button>
    {#if appVersion}<span class="ver">v{appVersion}</span>{/if}
  </div>

  <div class="scroll">
    <!-- 1. Appearance -->
    <AppearanceSettings />

    <!-- 2. Display -->
    <div class="group">
      <div class="group-label">
        <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <rect x="2" y="3" width="20" height="14" rx="2" ry="2"></rect>
          <line x1="8" y1="21" x2="16" y2="21"></line>
          <line x1="12" y1="17" x2="12" y2="21"></line>
        </svg>
        {$tr.settings.display}
      </div>
      <div class="card">
        <div class="row border">
          <span class="label">{$tr.settings.defaultProvider}</span>
          <SegmentedControl
            options={defaultProviderOptions}
            value={current.defaultProvider}
            onChange={handleProvider}
          />
        </div>
        <div class="row border">
          <span class="label">{$tr.settings.defaultPeriod}</span>
          <SegmentedControl
            options={[
              { value: "5h", label: $tr.settings.periodUsage },
              { value: "day", label: $tr.settings.periodDayShort },
              { value: "week", label: $tr.settings.periodWeekShort },
              { value: "month", label: $tr.settings.periodMonthShort },
            ]}
            value={current.defaultPeriod}
            onChange={handlePeriod}
          />
        </div>
        <div class="row border">
          <span class="label">{$tr.settings.periodMode}</span>
          <SegmentedControl
            options={[
              { value: "todate", label: $tr.settings.periodModeToDate },
              { value: "rolling", label: $tr.settings.periodModeRolling },
            ]}
            value={current.rollingPeriods ? "rolling" : "todate"}
            onChange={handlePeriodMode}
          />
        </div>
        <div class="row border" title={$tr.settings.projectsTooltip}>
          <span class="label">{$tr.settings.projects}</span>
          <ToggleSwitch
            label={$tr.settings.projects}
            checked={current.showProjects}
            onChange={(checked) => updateSetting("showProjects", checked)}
          />
        </div>
        <div class="row border" title={$tr.settings.dailyPlanTooltip}>
          <span class="label">{$tr.settings.dailyPlan}</span>
          <ToggleSwitch
            label={$tr.settings.dailyPlan}
            checked={current.showDailyPlan}
            onChange={(checked) => updateSetting("showDailyPlan", checked)}
          />
        </div>
        {#if current.showDailyPlan}
        <div class="row border" title={$tr.settings.dailyCapTooltip}>
          <span class="label">{$tr.settings.dailyCap}</span>
          <SegmentedControl
            options={[
              { value: "15", label: "15%" },
              { value: "25", label: "25%" },
              { value: "40", label: "40%" },
              { value: "100", label: $tr.settings.dailyCapNone },
            ]}
            value={String(current.dailyQuotaCapPercent)}
            onChange={(v) => updateSetting("dailyQuotaCapPercent", Number(v))}
          />
        </div>
        {/if}
        <div class="row border">
          <span class="label">{$tr.settings.currency}</span>
          <select
            class="currency-select"
            value={current.currency}
            onchange={(e) => handleCurrency((e.target as HTMLSelectElement).value)}
          >
            {#each currencies as cur}
              <option value={cur.value}>{cur.label}</option>
            {/each}
          </select>
        </div>
        <div class="row border">
          <span class="label">{$tr.settings.costAlert}</span>
          <div class="cost-row-right">
            {#if costEnabled}
              <div class="cost-input">
                <span class="dollar">{currencySymbol()}</span>
                <input
                  type="text"
                  bind:value={costInput}
                  onfocus={() => { costInputFocused = true; }}
                  onblur={() => { costInputFocused = false; handleCostBlur(); }}
                  onkeydown={handleCostKeydown}
                  class="cost-field"
                />
              </div>
            {/if}
            <ToggleSwitch
              label={$tr.settings.costAlert}
              checked={costEnabled}
              onChange={(checked) => {
                costEnabled = checked;
                if (!checked) {
                  updateSetting("costAlertThreshold", 0);
                } else {
                  const val = parseFloat(costInput);
                  updateSetting("costAlertThreshold", !isNaN(val) && val > 0 ? val : 50);
                }
              }}
            />
          </div>
        </div>
      </div>
    </div>

    <!-- 3. Visibility -->
    <div class="group" id="settings-visibility">
      <div class="group-label">
        <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"></path>
          <circle cx="12" cy="12" r="3"></circle>
        </svg>
        {$tr.settings.visibility}
      </div>
      <div class="card">
        <HeaderTabsSettings />
        <HiddenModelsSettings />
        <SshHostsSettings />
      </div>
    </div>

    <!-- 4. Menu Bar / Floating Ball -->
    <TrayConfigSettings />

    <!-- 5. Integrations -->
    <div class="group">
      <div class="group-label">
        <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <rect x="2" y="2" width="9" height="9" rx="2" ry="2"></rect>
          <rect x="13" y="2" width="9" height="9" rx="2" ry="2"></rect>
          <rect x="13" y="13" width="9" height="9" rx="2" ry="2"></rect>
          <path d="M8 13L8 22"></path>
          <path d="M3 18L13 18"></path>
        </svg>
        {$tr.settings.integrations}
      </div>
      <div class="card">
        <CollapsibleRow label="Cursor" open={cursorExpanded} onToggle={() => (cursorExpanded = !cursorExpanded)}>
          {#snippet icon()}<ProviderLogo kind="cursor" size={13} class="cursor-icon" />{/snippet}
          {#snippet right()}
            <span class="status status-{cursorStatusTone(cursorAuthStatus)}">
            <span class="status-dot"></span>{cursorStatusLabel(cursorAuthStatus)}
            </span>
          {/snippet}
        </CollapsibleRow>
        <SettingsDisclosure open={cursorExpanded}>
          <div class="cursor-section">
            <label class="label" for="cursor-api-key">{$tr.settings.officialApiKey}</label>
            <input
              id="cursor-api-key"
              class="secret-input"
              type="password"
              autocomplete="off"
              placeholder="key_..."
              value={current.cursorApiKey}
              oninput={(e) => handleCursorApiKeyInput((e.target as HTMLInputElement).value)}
            />
            <div class="hint">
              {$tr.settings.cursorKeyHint}
            </div>
            <div class="cursor-actions">
              <button
                type="button"
                class="btn secondary-btn"
                onclick={openCursorDashboard}
              >
                {$tr.settings.cursorFindKeyBtn}
              </button>
              <button
                type="button"
                class="btn secondary-btn"
                onclick={disconnectCursorAuth}
              >
                {$tr.settings.disconnect}
              </button>
            </div>
            <div class="hint">
              {$tr.settings.cursorDashboardHint}
            </div>
            {#if cursorAuthMessage || cursorAuthStatus?.lastWarning}
              <div class="cursor-message">{cursorAuthMessage ?? cursorAuthStatus?.lastWarning}</div>
              {#if cursorStatusTone(cursorAuthStatus) === "amber"}
                <div class="cursor-actions" style="margin-top: 6px;">
                  <button
                    type="button"
                    class="btn secondary-btn"
                    disabled={cursorRetrying}
                    onclick={openCursorAndRetry}
                  >
                    {cursorRetrying ? $tr.settings.waitingForCursor : $tr.settings.openCursorToRefresh}
                  </button>
                </div>
              {/if}
            {/if}
          </div>
        </SettingsDisclosure>
        <ClaudeDirsSettings />
        <CollapsibleRow label={$tr.settings.headlessClaudeCode} open={otelExpanded} onToggle={() => {
            otelExpanded = !otelExpanded;
            if (otelExpanded) refreshOtelStatus();
          }}>
          {#snippet icon()}<ProviderLogo kind="claude" size={13} class="cursor-icon" />{/snippet}
          {#snippet right()}
            <span class="status status-{otelView.tone}">
            <span class="status-dot"></span>{otelView.label}
            </span>
          {/snippet}
        </CollapsibleRow>
        <SettingsDisclosure open={otelExpanded}>
          <div class="cursor-section">
            <div class="hint" style="margin-top: 0;">
              {$tr.settings.headlessClaudeHintBefore}<code>claude -p --no-session-persistence</code>{$tr.settings.headlessClaudeHintMiddle1}<code>env</code>{$tr.settings.headlessClaudeHintMiddle2}<code>settings.json</code>{$tr.settings.headlessClaudeHintAfter}
            </div>
            {#if otelConflict}<div class="cursor-message">{otelConflict}</div>{/if}
            {#if otelStatus && !otelStatus.listening}
              <div class="cursor-message">{$tr.settings.portInUse(otelStatus.port, otelStatus.bindError)}</div>
            {/if}
            {#if otelError}<div class="cursor-message">{otelError}</div>{/if}
            <div class="cursor-actions" style="margin-top: 6px;">
              {#if otelActionLabel}
                <button type="button" class="btn secondary-btn" disabled={otelBusy || (otelSetup?.state === "off" && !otelStatus?.listening)} onclick={toggleOtel}>{otelActionLabel}</button>
              {/if}
              <button type="button" class="btn secondary-btn" onclick={() => (otelScriptsExpanded = !otelScriptsExpanded)}>
                {$tr.settings.scriptsIsolateSettings}
              </button>
            </div>
            <SettingsDisclosure open={otelScriptsExpanded}>
              <div class="hint">
                {$tr.settings.scriptsIsolateHintBefore}<code>--setting-sources ""</code>{$tr.settings.scriptsIsolateHintMiddle}<code>settings.json</code>{$tr.settings.scriptsIsolateHintAfter}
              </div>
              <pre class="otel-snippet">{otelSnippet}</pre>
              <button type="button" class="btn secondary-btn" onclick={copyOtelSnippet}>{otelCopied ? $tr.common.copied : $tr.common.copy}</button>
            </SettingsDisclosure>
          </div>
        </SettingsDisclosure>
        <CollapsibleRow label={$tr.settings.announcedResets} open={announcedResetsExpanded} onToggle={() => (announcedResetsExpanded = !announcedResetsExpanded)}>
          {#snippet icon()}
            <svg class="cursor-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M3 12a9 9 0 1 0 3-6.7L3 8"></path>
              <path d="M3 3v5h5"></path>
            </svg>
          {/snippet}
          {#snippet right()}
            <span class="status status-{current.announcedResets ? 'ok' : 'neutral'}">
            <span class="status-dot"></span>{current.announcedResets ? $tr.permissions.status.on : $tr.permissions.status.off}
            </span>
          {/snippet}
        </CollapsibleRow>
        <SettingsDisclosure open={announcedResetsExpanded}>
          <div class="cursor-section">
            <div class="hint" style="margin-top: 0;">{$tr.settings.announcedResetsHint}</div>
            <div class="row reset-watch-switch">
              <span class="label">{$tr.permissions.status.enabled}</span>
              <ToggleSwitch
                label={$tr.settings.announcedResets}
                checked={current.announcedResets}
                onChange={(checked) => updateSetting("announcedResets", checked)}
              />
            </div>
          </div>
        </SettingsDisclosure>
        <CollapsibleRow label={$tr.settings.codexResetWatch} open={resetWatchExpanded} onToggle={() => (resetWatchExpanded = !resetWatchExpanded)}>
          {#snippet icon()}<ProviderLogo kind="codex" size={13} class="cursor-icon" />{/snippet}
          {#snippet right()}
            <span class="status status-{current.codexResetWatch ? 'ok' : 'neutral'}">
            <span class="status-dot"></span>{current.codexResetWatch ? $tr.permissions.status.on : $tr.permissions.status.off}
            </span>
          {/snippet}
        </CollapsibleRow>
        <SettingsDisclosure open={resetWatchExpanded}>
          <div class="cursor-section">
            <div class="hint" style="margin-top: 0;">{$tr.settings.codexResetWatchHint}</div>
            <div class="row reset-watch-switch">
              <span class="label">{$tr.permissions.status.enabled}</span>
              <ToggleSwitch
                label={$tr.settings.codexResetWatch}
                checked={current.codexResetWatch}
                onChange={(checked) => updateSetting("codexResetWatch", checked)}
              />
            </div>
            {#if current.codexResetWatch}
              <div class="row reset-watch-switch">
                <span class="label">{$tr.settings.codexResetDot}</span>
                <ToggleSwitch
                  label={$tr.settings.codexResetDot}
                  checked={current.codexResetDot}
                  onChange={(checked) => updateSetting("codexResetDot", checked)}
                />
              </div>
              <div class="hint">{$tr.settings.codexResetDotHint}</div>
            {/if}
          </div>
        </SettingsDisclosure>
      </div>
    </div>

    <!-- 6. System -->
    <div class="group" id="settings-system">
      <div class="group-label">
        <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <circle cx="12" cy="12" r="3"></circle>
          <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z"></path>
        </svg>
        {$tr.settings.system}
      </div>
      <div class="card">
        <div class="row border">
          <span class="label">{$tr.settings.launchAtLogin}</span>
          <ToggleSwitch
            label={$tr.settings.launchAtLogin}
            checked={current.launchAtLogin}
            onChange={handleAutostart}
          />
        </div>
        {#if autostartError}
          <div class="row border autostart-error-row">
            <span class="autostart-error">{autostartError}</span>
          </div>
        {/if}
        {#if isMacOS()}
        <div class="row border">
          <span class="label">{$tr.settings.showDockIcon}</span>
          <ToggleSwitch
            label={$tr.settings.showDockIcon}
            checked={current.showDockIcon}
            onChange={handleDockIcon}
          />
        </div>
        {/if}
        <div class="row border">
          <span class="label">{$tr.settings.refresh}</span>
          <SegmentedControl
            options={[
              { value: "30", label: "30s" },
              { value: "60", label: "1m" },
              { value: "300", label: "5m" },
              { value: "0", label: $tr.settings.refreshOff },
            ]}
            value={String(current.refreshInterval)}
            onChange={handleRefresh}
          />
        </div>
        <div class="row border">
          <span class="label">{$tr.settings.debugLogging}</span>
          <ToggleSwitch
            label={$tr.settings.debugLogging}
            checked={current.debugLogging}
            onChange={handleDebugLogging}
          />
        </div>
        <div class="row border cache-row">
          <span class="label">{$tr.settings.cache}</span>
          <div class="cache-row-actions">
            <button class="btn cache-btn" onclick={triggerImport} disabled={ioBusy}>{$tr.settings.importBtn}</button>
            <button class="btn cache-btn" onclick={exportUsage} disabled={ioBusy}>{$tr.settings.exportBtn}</button>
            <button class="btn cache-btn" class:done={resetStatus === "done"} class:error={resetStatus === "error"} onclick={resetCache}>
              {#if resetStatus === "done"}{$tr.settings.clearedDone}
              {:else if resetStatus === "error"}{$tr.settings.clearFailed}
              {:else}{$tr.settings.clearBtn}{/if}
            </button>
            <CacheWarmupSettings />
          </div>
        </div>
        {#if ioMessage}
          <div class="row data-io-status">
            <span class="data-io-msg" class:error={ioError}>{ioMessage}</span>
          </div>
        {/if}
        <input
          bind:this={importInput}
          type="file"
          accept="application/json,.json,.jsonl"
          class="hidden-file-input"
          onchange={onImportFileSelected}
        />
        <div class="row auto-export-row">
          <span class="label">{$tr.settings.autoSync}</span>
          <div class="auto-export-right">
            <button
              class="btn cache-btn auto-export-folder"
              type="button"
              title={current.autoExportFolder ?? $tr.settings.chooseFolderTitle}
              onclick={changeAutoExportFolder}
            >{autoExportFolderLabel(current.autoExportFolder)}</button>
            <ToggleSwitch
              label={$tr.settings.autoSync}
              checked={current.autoExportEnabled}
              onChange={handleAutoExportToggle}
            />
          </div>
        </div>
      </div>
    </div>

    <!-- 7. Updates -->
    <div class="group">
      <div class="group-label">
        <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <path d="M21 12A9 9 0 0 1 3 12a9 9 0 0 1 15-6.7L21 8"></path>
          <polyline points="21 3 21 8 16 8"></polyline>
          <path d="M12 8v4l3 3"></path>
        </svg>
        {$tr.settings.updates}
      </div>
      <div class="card">
        <div class="row border">
          <span class="label">{$tr.settings.automaticUpdates}</span>
          <ToggleSwitch
            label={$tr.settings.automaticUpdates}
            checked={$updaterStore.autoCheckEnabled}
            onChange={(v) => setAutoCheck(v)}
          />
        </div>
        <div class="row border">
          <span class="label">{$tr.settings.currentVersion}</span>
          <div class="value-group">
            <span class="value">v{$updaterStore.currentVersion}</span>
            <span class="status status-{updateStatus.tone}">
              <span class="status-dot"></span>{updateStatus.label}
            </span>
          </div>
        </div>
        <div class="row border">
          <span class="label">{$tr.settings.channel}</span>
          <select
            class="channel-select"
            value={selectedChannel}
            disabled={channelBusy}
            onfocus={loadChannels}
            onchange={(e) => onChannelChange((e.target as HTMLSelectElement).value)}
          >
            {#each channelOptions as ch (ch.id)}
              <option value={ch.id} selected={ch.id === selectedChannel}>{ch.label}</option>
            {/each}
          </select>
          {#if channelsLoading || (pendingChannel && !pendingChannel.key)}
            <span class="channel-loading">...</span>
          {/if}
        </div>
        {#if pendingChannel?.key}
          <div class="channel-key border">
            <div class="cursor-message">{$tr.settings.channelKeyPrompt(pendingChannel.id)}</div>
            <code class="channel-fingerprint">{pendingChannel.key.fingerprint}</code>
            <div class="channel-key-actions">
              <button type="button" class="btn secondary-btn" disabled={channelBusy} onclick={() => (pendingChannel = null)}>{$tr.common.cancel}</button>
              <button type="button" class="btn secondary-btn" disabled={channelBusy} onclick={trustPendingChannel}>{$tr.settings.channelKeyTrust}</button>
            </div>
          </div>
        {:else if confirmedKey && !pendingChannel && confirmedKey.id === $updaterStore.updateChannel}
          <div class="channel-key border">
            <span class="label">{$tr.settings.channelKeyLabel}</span>
            <code class="channel-fingerprint">{confirmedKey.key.fingerprint}</code>
            <div class="channel-key-actions">
              <button type="button" class="btn secondary-btn" disabled={channelBusy} onclick={() => forgetChannelKey($updaterStore.updateChannel)}>{$tr.settings.channelKeyForget}</button>
            </div>
          </div>
        {/if}
        {#if channelError}
          <div class="channel-key border">
            <div class="cursor-message">{channelError}</div>
          </div>
        {/if}
        <div class="row border">
          <span class="label">{$tr.settings.lastChecked}</span>
          <div class="value-group">
            <span class="value">{formatRelativeTime($updaterStore.lastCheck)}</span>
            <button
              type="button"
              class="refresh-btn"
              class:spinning={checking}
              disabled={checking}
              aria-label={$tr.settings.checkForUpdates}
              title={$tr.settings.checkForUpdates}
              onclick={onCheckUpdatesNow}
            >
              <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                <polyline points="23 4 23 10 17 10"></polyline>
                <polyline points="1 20 1 14 7 14"></polyline>
                <path d="M3.51 9a9 9 0 0 1 14.85-3.36L23 10M1 14l4.64 4.36A9 9 0 0 0 20.49 15"></path>
              </svg>
            </button>
          </div>
        </div>
        {#if updateAvailable}
          <div class="row update-install-row">
            <span class="label">
              {$tr.settings.installVersionLabel(updateManualInstall, $updaterStore.available?.version ?? "")}
            </span>
            <div class="value-group">
              {#if updateInstallError}
                <span class="status status-warn"><span class="status-dot"></span>{$tr.settings.installFailed}</span>
                <button class="btn btn-primary update-btn" onclick={onInstallUpdate}>{$tr.common.retry}</button>
                <button class="btn update-btn" onclick={onCancelUpdate}>{$tr.common.cancel}</button>
              {:else if updateInstalling}
                <span class="value">{installingLabel}</span>
              {:else}
                {#if updateSkipped}
                  <span class="value">{$tr.settings.updateSkipped}</span>
                  <button class="btn update-btn" onclick={onUnskipUpdate}>{$tr.settings.unskipUpdate}</button>
                {/if}
                <button class="btn btn-primary update-btn" onclick={onInstallUpdate}>
                  {updateManualInstall ? $tr.settings.downloadUpdate : $tr.settings.installUpdate}
                </button>
              {/if}
            </div>
          </div>
        {/if}
      </div>
    </div>

    <!-- 8. Privacy & Permissions -->
    <div class="group">
      <div class="group-label">
        <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <rect x="3" y="11" width="18" height="11" rx="2" ry="2"></rect>
          <path d="M7 11V7a5 5 0 0 1 10 0v4"></path>
        </svg>
        {$tr.settings.privacyAndPermissions}
      </div>
      <div class="card">
        <CollapsibleRow label={$tr.settings.permissions} open={privacyExpanded} onToggle={() => (privacyExpanded = !privacyExpanded)} />
        <SettingsDisclosure open={privacyExpanded}>
          <div class="permissions-meta">
            <PermissionDisclosure mode="settings" onManage={handleManagePermission} />
          </div>
        </SettingsDisclosure>
      </div>
    </div>

    <div class="quit-section">
      <button type="button" class="btn btn-lg btn-danger quit-btn" onclick={() => invoke("quit_app")}>
        <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
          <path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"></path>
          <polyline points="16 17 21 12 16 7"></polyline>
          <line x1="21" y1="12" x2="9" y2="12"></line>
        </svg>
        {$tr.settings.quitApp}
      </button>
    </div>
  </div>
</div>

<style>
  .settings {
    height: var(--subview-h);
    display: flex;
    flex-direction: column;
  }

  .header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 10px 12px 6px;
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.15);
    position: relative;
    z-index: 1;
  }

  .back {
    display: flex;
    align-items: center;
    gap: 4px;
    background: none;
    border: none;
    cursor: var(--cursor-action);
    color: var(--t1);
    font: 600 var(--fs-strong)/1 var(--font-ui);
    padding: 0;
  }
  .back:hover { color: var(--t2); }

  .ver {
    font: 400 var(--fs-small)/1 var(--font-ui);
    color: var(--t4);
  }

  .scroll {
    flex: 1;
    overflow-y: auto;
    padding: 8px 10px 10px;
    scrollbar-width: none;
  }
  .scroll::-webkit-scrollbar { display: none; }

  /* `.group-label` is defined globally in `src/app.css` so every
     settings group renders with the same heading weight and size. */

  .autostart-error-row {
    justify-content: flex-start;
    padding-top: 0;
  }
  .autostart-error {
    font: 400 var(--fs-small)/1.35 var(--font-ui);
    color: var(--ch-minus);
  }

  .cursor-section {
    padding: 8px 10px;
  }
  .secret-input {
    width: 100%;
    box-sizing: border-box;
    margin-top: 6px;
    background: var(--surface-hover);
    border: 1px solid var(--border);
    border-radius: 5px;
    padding: 6px 7px;
    font: 400 var(--fs-label)/1 var(--font-ui);
    color: var(--t1);
    outline: none;
  }
  .secret-input:focus {
    border-color: color-mix(in srgb, var(--accent, #6366f1) 55%, var(--border));
  }
  .reset-watch-switch { padding: 6px 0 0; }
  .cursor-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .otel-snippet {
    margin: 6px 0;
    padding: 6px 7px;
    background: var(--surface-hover);
    border: 1px solid var(--border);
    border-radius: 5px;
    font: 400 var(--fs-small)/1.45 ui-monospace, SFMono-Regular, Menlo, monospace;
    color: var(--t2);
    white-space: pre-wrap;
    word-break: break-all;
    user-select: text;
  }
  .cursor-message {
    margin-top: 6px;
    font: 400 var(--fs-small)/1.35 var(--font-ui);
    color: #E8A060;
  }

  .actions {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .value {
    font: 400 var(--fs-strong)/1 var(--font-ui);
    color: var(--t3);
  }
  .value-group {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 10px;
    flex: 0 1 auto;
    flex-wrap: wrap;
    min-width: 0;
    max-width: 100%;
  }

  .refresh-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 20px;
    height: 20px;
    padding: 0;
    background: none;
    border: none;
    color: var(--t3);
    cursor: var(--cursor-action);
    border-radius: 4px;
    transition: color var(--t-fast) ease, background var(--t-fast) ease;
  }
  .refresh-btn:hover:not(:disabled) {
    color: var(--t1);
    background: var(--surface-hover);
  }
  .refresh-btn:disabled {
    cursor: default;
  }
  .refresh-btn.spinning svg {
    animation: refresh-spin 900ms linear infinite;
    transform-origin: center;
  }
  @keyframes refresh-spin {
    to { transform: rotate(360deg); }
  }

  .currency-select {
    width: fit-content;
    max-width: 100%;
    field-sizing: content;
    background: var(--surface-hover);
    border: 1px solid var(--border);
    border-radius: 5px;
    padding: 2px 5px;
    font: 400 var(--fs-small)/1 var(--font-ui);
    color: var(--t1);
    cursor: var(--cursor-action);
    outline: none;
    -webkit-appearance: none;
    appearance: none;
  }

  .cost-row-right {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    flex: 0 1 auto;
    flex-wrap: wrap;
    gap: 8px;
    min-width: 0;
  }
  .cost-input {
    display: flex;
    align-items: center;
    gap: 3px;
  }
  .dollar {
    font: 400 var(--fs-small)/1 var(--font-ui);
    color: var(--t3);
  }
  .cost-field {
    background: var(--surface-hover);
    border: 1px solid var(--border);
    border-radius: 5px;
    padding: 3px 6px;
    width: 54px;
    text-align: right;
    font: 400 var(--fs-small)/1 var(--font-ui);
    color: var(--t1);
    outline: none;
  }
  .cost-field:focus {
    border-color: var(--t3);
  }

  .cache-row {
    flex-wrap: nowrap;
  }
  .cache-row-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: 1 1 auto;
    flex-wrap: nowrap;
    justify-content: flex-end;
    min-width: 0;
  }
  .auto-export-right {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    flex: 1 1 160px;
    flex-wrap: wrap;
    min-width: 0;
  }
  .auto-export-folder {
    min-width: 0;
    max-width: 130px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .channel-select {
    width: fit-content;
    max-width: 100%;
    field-sizing: content;
    padding: 2px 6px;
    border: 1px solid var(--border-subtle);
    border-radius: 4px;
    background: var(--surface-2);
    color: var(--t1);
    font: 400 var(--fs-small)/1.4 var(--font-ui);
    outline: none;
    cursor: var(--cursor-action);
  }
  .channel-select:focus {
    border-color: var(--t3);
  }
  .channel-key {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 12px;
  }
  .channel-fingerprint {
    font: 400 var(--fs-small)/1.5 ui-monospace, monospace;
    color: var(--t1);
    word-break: break-all;
    user-select: text;
  }
  .channel-key-actions {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
  }
  .channel-loading {
    font: 400 var(--fs-fine)/1 var(--font-ui);
    color: var(--t4);
  }
  .cache-btn.done {
    color: var(--ch-plus);
  }
  .cache-btn.error {
    color: var(--ch-minus);
  }
  .data-io-status {
    padding-top: 0;
  }
  .data-io-msg {
    font: 400 var(--fs-fine)/1.4 var(--font-ui);
    color: var(--t3);
    word-break: break-word;
  }
  .data-io-msg.error {
    color: var(--ch-minus);
  }
  .hidden-file-input {
    display: none;
  }
  .update-install-row .value-group {
    gap: 8px;
  }

  .quit-section {
    display: flex;
    justify-content: center;
    padding: 12px 0 4px;
  }

</style>
