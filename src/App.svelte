<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import { get } from "svelte/store";
  import { listen } from "@tauri-apps/api/event";
  import { invoke } from "@tauri-apps/api/core";
  import { logger } from "./lib/utils/logger.js";
  import { currentMonitor, getCurrentWindow } from "@tauri-apps/api/window";
  import {
    activeProvider,
    activePeriod,
    activeOffset,
    usageData,
    isLoading,
    isPlaceholderLoading,
    fetchData,
    holdWarmupsUntilPublish,
    notePublish,
    warmCache,
    warmAllPeriods,
    warmStartupViews,
    seedUsageCache,
    usageRefreshError,
  } from "./lib/stores/usage.js";
  import {
    isDefaultView,
    readUsageSnapshot,
    usageSnapshotKey,
    writeUsageSnapshot,
  } from "./lib/stores/usageSnapshot.js";
  import {
    ALL_USAGE_PROVIDER_ID,
    DEFAULT_USAGE_PROVIDER,
    getAdjacentWarmProviders,
    getRateLimitIdleSummary,
    getUsageProviderLabel,
    getUsageProviderTitle,
    isRateLimitProvider,
    rateLimitProvidersForScope,
    effectiveIntegrationIds,
    resolveUsageScope,
  } from "./lib/providerMetadata.js";

  import {
    rateLimitsData,
    rateLimitsRequestState,
    hydrateRateLimits,
    fetchRateLimits,
    setRateLimitRetriesPaused,
  } from "./lib/stores/rateLimits.js";
  import { popoverVisible, refreshWhenVisible, trackPopoverVisibility } from "./lib/visibility.js";
  import { providerPayload } from "./lib/views/rateLimitMonitor.js";
  import { hasRateLimitWindows } from "./lib/views/rateLimits.js";
  import {
    DEFAULT_HEADER_TABS,
    areHeaderTabsEqual,
    detectedProviders,
    hideUndetectedTabs,
    applyProvider,
    getLastWindowHeight,
    getVisibleHeaderProviders,
    loadSettings,
    resolveVisibleProvider,
    setLastWindowHeight,
    settings,
    updateSetting,
  } from "./lib/stores/settings.js";
  import { initializeRuntimeFromSettings } from "./lib/bootstrap.js";
  import { syncTrayConfig } from "./lib/tray/sync.js";
  import { DEFAULT_MAX_WINDOW_HEIGHT, WINDOW_WIDTH, windowWidthForScale } from "./lib/window/sizing.js";
  import { createResizeOrchestrator, type ResizeOrchestrator } from "./lib/window/resizeOrchestrator.js";
  import { syncNativeWindowSurface } from "./lib/window/appearance.js";
  import {
    formatDebugError,
    initResizeDebug,
    logResizeDebug,
  } from "./lib/window/uiStability.js";
  import { setupAppEventListeners } from "./lib/appEventListeners.js";
  import { isWindows } from "./lib/utils/platform.js";
  import { installStatusline, checkStatusline, type InstalledState } from "./lib/permissions/statusline.js";

  import Toggle from "./lib/components/Toggle.svelte";
  import TimeTabs from "./lib/components/TimeTabs.svelte";
  import MetricsRow from "./lib/components/MetricsRow.svelte";
  import Chart from "./lib/components/Chart.svelte";
  import UsageBars from "./lib/components/UsageBars.svelte";
  import ClaudeProfileLimits from "./lib/components/ClaudeProfileLimits.svelte";
  import Breakdown from "./lib/components/Breakdown.svelte";
  import Footer from "./lib/components/Footer.svelte";
  import SetupScreen from "./lib/components/SetupScreen.svelte";
  import SplashScreen from "./lib/components/SplashScreen.svelte";
  import Settings from "./lib/components/settings/Settings.svelte";
  import Calendar from "./lib/components/Calendar.svelte";
  import DateNav from "./lib/components/DateNav.svelte";
  import { tr } from "./lib/i18n/index.js";
  import { formatPeriodLabel } from "./lib/utils/format.js";
  import DevicesView from "./lib/components/DevicesView.svelte";
  import SingleDeviceView from "./lib/components/SingleDeviceView.svelte";
  import UpdateBanner from "./lib/components/UpdateBanner.svelte";
  import ResetCelebration from "./lib/components/ResetCelebration.svelte";
  import PermissionsOnboarding from "./lib/components/PermissionsOnboarding.svelte";
  import type { ChartHoverDetail, HeaderTabs, UsagePeriod, UsageProvider, RateLimitsPayload } from "./lib/types/index.js";

  let showSplash = $state(true);
  let appReady = $state(false);
  let showSettings = $state(false);
  let showCalendar = $state(false);
  let showDevices = $state(false);
  let selectedDevice = $state<string | null>(null);
  let provider = $state<UsageProvider>(DEFAULT_USAGE_PROVIDER);
  let period = $state<UsagePeriod>("day");
  let offset = $state(0);
  let data = $state($usageData);
  let loading = $state(false);
  let placeholderLoading = $state(false);
  let refreshError = $state(false);
  let showRefresh = $state(false);
  let rateLimits = $state<RateLimitsPayload | null>(null);
  let rateLimitsRequest = $state({
    loading: false,
    loaded: false,
    error: null as string | null,
    deferredUntil: null as string | null,
  });
  let rateLimitsEnableBusy = $state(false);
  let statuslineBusy = $state(false);
  let statuslineInstalled = $state<boolean | null>(null);
  let statuslineProbeStatus = $state<InstalledState["status"] | null>(null);
  /** Bartender-style onboarding wizard. Driven by the `hasSeenWelcome`
   * setting now that the test-only auto-open `$effect` has been removed
   * — first launch shows the wizard, every subsequent launch skips it. */
  let showPermissionsOnboarding = $derived(!$settings.hasSeenWelcome);

  async function handleOnboardingFinish() {
    // Order matters: enable parser → wait for the first usage fetch to
    // populate `data` → only then flip `hasSeenWelcome`. The derived
    // `showPermissionsOnboarding` watches that flag, so flipping it is
    // what unmounts the wizard. Doing it last guarantees the dashboard
    // has data ready and the user never sees a "No usage data found"
    // flash between wizard close and first IPC return.
    await invoke("set_usage_access_enabled", { enabled: true }).catch((err) => {
      logger.error("permissions", `Failed to enable usage access: ${err}`);
    });
    await loadInitialData();
    await updateSetting("hasSeenWelcome", true);
    await tick();
    syncSizeAndVerify("onboarding-finish");
  }

  let brandTheming = $state(true);
  let headerTabs = $state<HeaderTabs>(DEFAULT_HEADER_TABS);
  let savedHeaderTabs: HeaderTabs = DEFAULT_HEADER_TABS;
  let detected: string[] | null = null;
  function syncHeaderTabs() {
    const next = hideUndetectedTabs(savedHeaderTabs, detected);
    if (areHeaderTabsEqual(headerTabs, next)) return;
    headerTabs = next;
    // Startup is handled by bootstrap (set_enabled_integrations) and the
    // initial load; only live edits from Settings need the runtime update.
    if (appReady) void applyHeaderTabsToRuntime(next);
  }
  let popEl: HTMLDivElement | null = null;
  /** The main view's scroll pane, between its header and footer. */
  let scrollPaneEl: HTMLDivElement | null = $state(null);
  let resizeOrch: ResizeOrchestrator | null = null;
  let scrollThresholdH = $state(DEFAULT_MAX_WINDOW_HEIGHT);
  // Written by the orchestrator callback. Drives both the scroll affordance on
  // `.pop-scroll` and the bottom fade that tells the user there is more below —
  // without it the window silently stops growing and the overflow is invisible,
  // because `.pop-scroll` also hides the native scrollbar.
  let isScrollLocked = $state(false);
  // Height the popover content is held at while the chart's detail panel is
  // open on a bottom-anchored window: the panel opens into the scroll instead
  // of growing the window upward and moving the bar under the pointer.
  let chartPinH = $state<number | null>(null);
  let dismissedWarningText = $state<string | null>(null);
  let initialDataLoad: Promise<void> | null = null;

  // ── View transition logic ──
  type ViewKey = 'splash' | 'welcome' | 'setup' | 'settings' | 'calendar' | 'single-device' | 'devices' | 'main' | 'loading';
  const DRILL_VIEWS: ViewKey[] = ['settings', 'calendar', 'devices', 'single-device'];

  let viewKey = $derived.by<ViewKey>(() => {
    if (showSplash) return 'splash';
    if (!$settings.hasSeenWelcome) return 'welcome';
    if (appReady && !data) return 'setup';
    if (showSettings) return 'settings';
    if (showCalendar) return 'calendar';
    if (selectedDevice) return 'single-device';
    if (showDevices) return 'devices';
    if (data) return 'main';
    return 'loading';
  });

  let prevViewKey: ViewKey = 'splash';
  let viewTransitionClass = $state('');

  const NO_TRANSITION_VIEWS: ViewKey[] = ['splash', 'loading'];

  $effect(() => {
    const current = viewKey;
    const prev = untrack(() => prevViewKey);
    if (current === prev) return;

    if (NO_TRANSITION_VIEWS.includes(current) || NO_TRANSITION_VIEWS.includes(prev)) {
      viewTransitionClass = '';
    } else {
      const isDrillIn = DRILL_VIEWS.includes(current) && !DRILL_VIEWS.includes(prev);
      const isDrillOut = !DRILL_VIEWS.includes(current) && DRILL_VIEWS.includes(prev);
      const isDeeper = DRILL_VIEWS.indexOf(current) > DRILL_VIEWS.indexOf(prev) && DRILL_VIEWS.includes(current) && DRILL_VIEWS.includes(prev);

      if (isDrillIn || isDeeper) {
        viewTransitionClass = 'view-enter-right';
      } else if (isDrillOut) {
        viewTransitionClass = 'view-enter-left';
      } else {
        viewTransitionClass = 'view-enter-fade';
      }
      resizeOrch?.followContentDuringTransition(200, `view-transition-${current}`);
    }
    prevViewKey = current;
  });

  // ── Data content fade on provider/period/offset switch ──
  let dataKey = $derived(`${provider}-${period}-${offset}`);
  let dataTransitionCounter = $state(0);

  $effect(() => {
    void dataKey;
    dataTransitionCounter = untrack(() => dataTransitionCounter) + 1;
  });

  // Footer mounts outside the measured scroll body — remeasure when it appears/leaves.
  $effect(() => {
    tick().then(() => resizeOrch?.syncSizeAndVerify("footer-chrome"));
  });

  let headerToggleOptions = $derived.by(() =>
    getVisibleHeaderProviders(headerTabs).map((value) => ({
      value,
      label: value === ALL_USAGE_PROVIDER_ID ? $tr.common.allTab : headerTabs[value].label,
    })),
  );
  let visibleUsableRateLimitProviders = $derived.by(() =>
    rateLimitProvidersForScope(backendScope(provider)).filter((candidate) =>
      hasRateLimitWindows(providerPayload(rateLimits, candidate)),
    ),
  );
  let resetProviders = $derived(
    $settings.rateLimitsEnabled
      ? (["claude", "codex", "gemini"] as const).filter((p) => hasRateLimitWindows(providerPayload(rateLimits, p)))
      : [],
  );
  // Subscribe to stores
  $effect(() => {
    const unsub1 = usageData.subscribe((v) => (data = v));
    const unsub2 = isLoading.subscribe((v) => (loading = v));
    const unsubRefreshErr = usageRefreshError.subscribe((v) => (refreshError = v));
    const unsubProvider = activeProvider.subscribe((v) => (provider = v));
    const unsubPeriod = activePeriod.subscribe((v) => (period = v));
    const unsubPL = isPlaceholderLoading.subscribe((v) => {
      placeholderLoading = v;
      tick().then(() => resizeOrch?.syncSizeAndVerify(v ? "content-loading" : "content-loaded"));
    });
    const unsub3 = settings.subscribe((s) => {
      brandTheming = s.brandTheming;
      savedHeaderTabs = s.headerTabs;
      syncHeaderTabs();
    });
    const unsubDetected = detectedProviders.subscribe((v) => {
      detected = v;
      syncHeaderTabs();
    });
    const unsub4 = rateLimitsData.subscribe((v) => (rateLimits = v));
    const unsub5 = rateLimitsRequestState.subscribe((v) => (rateLimitsRequest = v));
    return () => { unsub1(); unsub2(); unsubRefreshErr(); unsubProvider(); unsubPeriod(); unsubPL(); unsub3(); unsubDetected(); unsub4(); unsub5(); };
  });

  // Keep the default view's latest computed payload on disk for the next
  // launch (see loadInitialData). Only a settled, freshly computed payload:
  // never the loading placeholder, a failed fetch's empty payload, or a
  // payload that itself came from a cache.
  $effect(() => {
    const payload = data;
    if (!appReady || !payload || payload.from_cache || loading || placeholderLoading || refreshError) return;
    // Settings are read untracked: only a new payload triggers a write, so a
    // settings edit never re-saves the old payload under the new key.
    untrack(() => {
      const s = $settings;
      if (!isDefaultView(provider, period, offset, s)) return;
      void writeUsageSnapshot(usageSnapshotKey(provider, period, s), period, payload);
    });
  });

  // Apply/remove data-provider attribute reactively
  $effect(() => {
    applyProvider(provider, brandTheming);
  });

  // Off screen: freeze every CSS animation and hold the rate-limit retries.
  $effect(() => {
    const hidden = !$popoverVisible;
    document.documentElement.classList.toggle("popover-hidden", hidden);
    setRateLimitRetriesPaused(hidden);
  });

  $effect(() => {
    const nextProvider = resolveVisibleProvider(provider, headerTabs);
    if (nextProvider !== provider) {
      void handleProviderChange(nextProvider);
    }
  });

  // Only show refresh indicator after 300ms — hides it entirely for
  // cache-warm loads that resolve in milliseconds.
  $effect(() => {
    if (loading && data) {
      const timer = setTimeout(() => { showRefresh = true; }, 300);
      return () => { clearTimeout(timer); showRefresh = false; };
    } else {
      showRefresh = false;
    }
  });

  function emptyPeriodLabel(p: UsagePeriod, o: number): string {
    const t = $tr.popover;
    if (o === 0) {
      if (p === "day") return t.emptyToday;
      if (p === "week") return t.emptyThisWeek;
      if (p === "month") return t.emptyThisMonth;
      return t.emptyYet;
    }
    if (p === "day") return t.emptyPastDay;
    return t.emptyPastPeriod;
  }

  function providerNotInstalledTitle(p: UsageProvider): string {
    return $tr.popover.notInstalledTitle(getUsageProviderTitle(p));
  }

  function providerNotInstalledHint(p: UsageProvider): string {
    const t = $tr.popover;
    if (p === "claude") return t.installClaudeHint;
    if (p === "codex") return t.installCodexHint;
    if (p === "cursor") return t.installCursorHint;
    return t.installProviderHint;
  }

  async function loadInitialData() {
    if (initialDataLoad) return initialDataLoad;

    initialDataLoad = (async () => {
      // The rate limits load beside the first view, and the tray sync after
      // them; neither holds the dashboard back (they paint their own parts).
      const rateLimitsLoad = period === "5h"
        ? fetchRateLimits(backendScope(provider))
        : hydrateRateLimits();
      void rateLimitsLoad
        .catch((e) => logger.debug("rateLimits", `initial rate-limit load failed: ${e}`))
        .then(() => syncTrayConfig(get(settings).trayConfig, get(rateLimitsData)))
        .catch((e) => logger.debug("tray", `syncTrayConfig failed: ${e}`));

      // Paint the default view's last payload from the previous session
      // (labelled "cached") while its first compute runs behind it.
      const saved = get(settings);
      if (isDefaultView(provider, period, offset, saved)) {
        const snapshot = await readUsageSnapshot(usageSnapshotKey(provider, period, saved));
        if (snapshot) seedUsageCache(provider, period, offset, snapshot);
      }

      await fetchData(provider, period, offset);
      logResizeDebug("app:data-ready", { provider, period, offset });

      warmStartupViews([provider, ...getAdjacentWarmProviders(provider)], { provider, period });
    })();

    return initialDataLoad;
  }

  async function enableRateLimits() {
    await updateSetting("rateLimitsEnabled", true);
    await invoke("set_rate_limits_enabled", { enabled: true });
    // Force the fetch — the cached payload may carry a cooldownUntil from a
    // previous CLI rejection that the user has just resolved by re-granting,
    // and the normal eligibility filter would otherwise skip the call.
    await fetchRateLimits(backendScope(provider), { force: true });
    await tick();
    syncSizeAndVerify("rate-limits-enabled");
  }

  async function handleEnableRateLimits() {
    if (rateLimitsEnableBusy) return;
    rateLimitsEnableBusy = true;
    try {
      await enableRateLimits();
    } finally {
      rateLimitsEnableBusy = false;
    }
  }

  async function handleInstallStatusline() {
    if (statuslineBusy) return;
    statuslineBusy = true;
    try {
      await installStatusline();
      statuslineInstalled = true;
      statuslineProbeStatus = "installed";
      await updateSetting("statuslineInstalled", true);
    } catch (e) {
      console.error("Statusline install failed:", e);
    } finally {
      statuslineBusy = false;
    }
  }

  async function refreshStatuslineProbe() {
    try {
      const state = await checkStatusline();
      statuslineInstalled = state.status === "installed";
      statuslineProbeStatus = state.status;
      if (statuslineInstalled !== $settings.statuslineInstalled) {
        await updateSetting("statuslineInstalled", statuslineInstalled);
      }
    } catch {
      // non-critical
    }
  }

  /** Backend scope for a tab: the All tab covers only the enabled integrations. */
  function backendScope(tab: UsageProvider): UsageProvider {
    return resolveUsageScope(tab, headerTabs);
  }

  /** A Header Tabs change reshapes the All scope: tell the tray, then refetch
   * the All view (and its 5h rate limits) so the dashboard follows at once. */
  let headerTabsRuntimeGeneration = 0;
  async function applyHeaderTabsToRuntime(tabs: HeaderTabs) {
    // Two quick toggles overlap here; only the latest set may drive the
    // refetch and the rate-limit scope.
    const generation = ++headerTabsRuntimeGeneration;
    try {
      await invoke("set_enabled_integrations", { ids: effectiveIntegrationIds(tabs) });
    } catch (e) {
      logger.warn("settings", `set_enabled_integrations failed: ${e}`);
    }
    if (generation !== headerTabsRuntimeGeneration) return;
    if (provider !== ALL_USAGE_PROVIDER_ID) return;
    const prov = provider;
    const per = period;
    const off = offset;
    await fetchData(prov, per, off);
    if (generation !== headerTabsRuntimeGeneration) return;
    if (provider !== prov || period !== per || offset !== off) return;
    if (per === "5h") await fetchRateLimits(resolveUsageScope(prov, tabs));
    await tick();
    syncSizeAndVerify("header-tabs-change");
  }

  async function handleProviderChange(p: UsageProvider) {
    const nextProvider = resolveVisibleProvider(p, headerTabs);
    if (provider === nextProvider) return;
    logger.info("navigation", `Provider: ${nextProvider}`);
    provider = nextProvider;
    activeProvider.set(nextProvider);
    await fetchData(nextProvider, period, offset);
    if (provider !== nextProvider) return;
    if (period === "5h") await fetchRateLimits(backendScope(nextProvider));
    if (provider !== nextProvider) return;
    await tick();
    syncSizeAndVerify("provider-change");
    warmAllPeriods(nextProvider, period);
    for (const warmProvider of getAdjacentWarmProviders(nextProvider)) {
      warmCache(warmProvider, period);
    }
  }

  async function handlePeriodChange(p: UsagePeriod) {
    if (period === p && offset === 0) return;
    logger.info("navigation", `Period: ${p}`);
    const prov = provider;
    period = p;
    offset = 0;
    activePeriod.set(p);
    activeOffset.set(0);
    await fetchData(prov, p, 0);
    if (period !== p || provider !== prov) return;
    if (p === "5h") await fetchRateLimits(backendScope(provider));
    if (period !== p || provider !== prov) return;
    await tick();
    syncSizeAndVerify("period-change");
  }

  async function handleOffsetChange(delta: number) {
    logger.info("navigation", `Offset: delta=${delta}`);
    const prov = provider;
    const per = period;
    offset += delta;
    activeOffset.set(offset);
    await fetchData(prov, per, offset);
    if (period !== per || provider !== prov) return;
    await tick();
    syncSizeAndVerify("offset-change");
    // Warm adjacent offsets for instant navigation
    warmCache(prov, per, offset - 1);
    if (offset < 0) warmCache(prov, per, offset + 1);
  }

  async function handleOffsetReset() {
    if (offset === 0) return;
    logger.info("navigation", "Offset reset");
    const prov = provider;
    const per = period;
    offset = 0;
    activeOffset.set(0);
    await fetchData(prov, per, 0);
    if (period !== per || provider !== prov) return;
    await tick();
    syncSizeAndVerify("offset-reset");
  }

  async function handleSettingsOpen() {
    logger.info("navigation", "Settings opened");
    showCalendar = false;
    showSettings = true;
    await tick();
    syncSizeAndVerify("settings-open");
  }

  async function handleSettingsClose() {
    logger.info("navigation", "Settings closed");
    showSettings = false;
    await tick();
    syncSizeAndVerify("settings-close");
  }

  async function handleCalendarOpen() {
    logger.info("navigation", "Calendar opened");
    showSettings = false;
    showCalendar = true;
    await tick();
    syncSizeAndVerify("calendar-open");
  }

  async function handleCalendarClose() {
    logger.info("navigation", "Calendar closed");
    showCalendar = false;
    await tick();
    syncSizeAndVerify("calendar-close");
  }

  function handleDeviceSelect(device: string) {
    logger.info("device", `Selected: ${device}`);
    selectedDevice = device;
  }

  async function handleDeviceBack() {
    logger.info("device", "Device view closed");
    selectedDevice = null;
    await tick();
    syncSizeAndVerify("device-back");
  }

  // ── Window resize ──
  //
  // All resize state, measurement, throttling, and animation logic lives in
  // the orchestrator closure. App.svelte only holds the reactive Svelte state
  // (scrollThresholdH, isScrollLocked) which the orchestrator updates via
  // callbacks, and delegates all calls through resizeOrch.

  const tauriWindow = getCurrentWindow();

  /** Convenience wrapper — forwards to orchestrator or no-ops before init. */
  function syncSizeAndVerify(source?: string) {
    resizeOrch?.syncSizeAndVerify(source);
  }

  onMount(() => {
    let cancelled = false;
    let observer: ResizeObserver | undefined;
    let unlisten: (() => void) | undefined;
    let unlistenPublish: (() => void) | undefined;
    let stopVisibility: (() => void) | undefined;
    let viewRefresh: ReturnType<typeof refreshWhenVisible> | undefined;
    let unlistenWindowResize: (() => void) | undefined;
    let onViewportPointerEnter: (() => void) | undefined;
    let onViewportPointerLeave: (() => void) | undefined;
    let onViewportPointerMove: (() => void) | undefined;
    let monitorRecalibrationTimer: ReturnType<typeof setTimeout> | null = null;
    let lastViewportWidth = typeof window === "undefined" ? WINDOW_WIDTH : Math.round(window.innerWidth);
    let lastDevicePixelRatio = typeof window === "undefined" ? 1 : window.devicePixelRatio;
    let lastTauriWindowWidth: number | null = null;

    void trackPopoverVisibility(
      (handler) => tauriWindow.listen<boolean>("popover-visibility", ({ payload }) => handler(payload)),
      () => tauriWindow.isVisible(),
    )
      .then((stop) => {
        if (cancelled) stop();
        else stopVisibility = stop;
      })
      .catch((e) => logger.debug("visibility", `popover visibility tracking failed: ${e}`));

    // Create the resize orchestrator (all resize state lives in its closure)
    let persistedWindowHeight = 0;
    let persistWindowHeightTimer: ReturnType<typeof setTimeout> | null = null;
    const persistWindowHeight = (height: number) => {
      if (height <= 0 || height === persistedWindowHeight) return;
      persistedWindowHeight = height;
      if (persistWindowHeightTimer) clearTimeout(persistWindowHeightTimer);
      persistWindowHeightTimer = setTimeout(() => {
        persistWindowHeightTimer = null;
        void setLastWindowHeight(height);
      }, 400);
    };

    let settingsLoaded = false;
    resizeOrch = createResizeOrchestrator({
      getPopEl: () => popEl,
      getScrollPaneEl: () => scrollPaneEl,
      invoke: (cmd, args) => invoke(cmd, args),
      onScrollLockChange: (locked) => {
        isScrollLocked = locked;
      },
      currentMonitor: () => currentMonitor(),
      logDebug: logResizeDebug,
      formatDebugError,
      onHeightApplied: persistWindowHeight,
      // Null until saved settings load, so the first scale uses the saved
      // Display Size instead of flashing the auto scale.
      getDisplayScaleSetting: () => (settingsLoaded ? get(settings).displayScale : null),
      setTextScale: (scale) => {
        document.documentElement.style.setProperty("--text-scale", String(scale));
      },
    });

    const applyMonitorMetricsToView = () => {
      const fixedH = resizeOrch?.getFixedWindowH() ?? 0;
      const rawThreshold = resizeOrch?.getScrollThresholdH() ?? DEFAULT_MAX_WINDOW_HEIGHT;
      scrollThresholdH = fixedH > 0 ? Math.min(rawThreshold, fixedH) : rawThreshold;
    };

    // Re-resolve the display scale (monitor or setting may have changed). A
    // changed scale resets the text scale and resizes the window inside
    // refreshWindowMetrics.
    async function refreshDisplayScale(source: string) {
      if (!resizeOrch) return;
      try {
        await resizeOrch.refreshWindowMetrics();
        if (!cancelled) applyMonitorMetricsToView();
      } catch (error) {
        logResizeDebug("resize:display-scale-refresh-failed", {
          source,
          error: formatDebugError(error),
        });
      }
    }

    let lastDisplayScaleSetting = get(settings).displayScale;
    const unsubDisplayScale = settings.subscribe((s) => {
      if (s.displayScale === lastDisplayScaleSetting) return;
      lastDisplayScaleSetting = s.displayScale;
      void refreshDisplayScale("display-scale-setting");
    });

    // Only a bottom-anchored window holds shrinks while the pointer is over it
    // (see resizeOrchestrator); "Shrink Instantly" turns that hold off.
    let windowBottomAnchored = false;
    function applyShrinkMode() {
      const hold = windowBottomAnchored && !get(settings).shrinkImmediately;
      resizeOrch?.setAnchorEdge(hold ? "bottom" : "top");
    }
    let lastShrinkImmediately = get(settings).shrinkImmediately;
    const unsubShrinkMode = settings.subscribe((s) => {
      if (s.shrinkImmediately === lastShrinkImmediately) return;
      lastShrinkImmediately = s.shrinkImmediately;
      applyShrinkMode();
    });

    async function recalibrateWindowGeometry(source: string) {
      if (!resizeOrch) return;
      try {
        logResizeDebug("resize:monitor-recalibration-start", {
          source,
          viewportWidth: Math.round(window.innerWidth),
          devicePixelRatio: window.devicePixelRatio,
        });
        await resizeOrch.refreshWindowMetrics();
        if (cancelled) return;
        applyMonitorMetricsToView();
        await tick();
        if (cancelled) return;
        resizeOrch.reconcileWindowGeometry(source);
      } catch (error) {
        logResizeDebug("resize:monitor-recalibration-failed", {
          source,
          error: formatDebugError(error),
        });
      }
    }

    function scheduleWindowGeometryRecalibration(source: string, delayMs = 120) {
      if (!isWindows()) return;
      if (monitorRecalibrationTimer) clearTimeout(monitorRecalibrationTimer);
      monitorRecalibrationTimer = setTimeout(() => {
        monitorRecalibrationTimer = null;
        void recalibrateWindowGeometry(source);
      }, delayMs);
    }

    initResizeDebug();

    const cleanupListeners = setupAppEventListeners({
      onResize: () => {
        const viewportWidth = Math.round(window.innerWidth);
        const devicePixelRatio = window.devicePixelRatio;
        const viewportChanged =
          viewportWidth !== lastViewportWidth ||
          devicePixelRatio !== lastDevicePixelRatio;
        lastViewportWidth = viewportWidth;
        lastDevicePixelRatio = devicePixelRatio;
        logResizeDebug("browser:resize", {
          viewportWidth,
          devicePixelRatio,
          viewportChanged,
        });
        if (viewportChanged) {
          scheduleWindowGeometryRecalibration("browser-resize");
        }
      },
      onFocus: () => {
        logResizeDebug("window:focus", {});
        // A focused window is on screen; the show's own event usually said so
        // first. Showing runs the one refetch publishes queued while hidden.
        popoverVisible.set(true);
        void syncNativeWindowSurface().catch((e) => logger.debug("appearance", `syncNativeWindowSurface failed: ${e}`));
        scheduleWindowGeometryRecalibration("window-focus", 0);
        // Windows recalibrates above; elsewhere re-check the display scale so
        // a popover opened on another monitor picks up that monitor's size.
        if (!isWindows()) void refreshDisplayScale("window-focus");
        syncSizeAndVerify("window-focus");
        // With the refresh interval Off, a look at older data refreshes it.
        invoke("refresh_on_focus").catch(() => {});
      },
      onBlur: () => {
        logResizeDebug("window:blur", {});
        // Safety net: if the popover is dismissed without a mouseleave firing,
        // treat blur as "pointer gone" so a queued shrink still flushes.
        resizeOrch?.setMouseOverWindow(false);
      },
      onError: (event) => {
        logResizeDebug("window:error", {
          message: event.message,
          filename: event.filename || null,
          lineno: event.lineno || null,
          colno: event.colno || null,
          error: formatDebugError(event.error),
        });
      },
      onUnhandledRejection: (event) => {
        logResizeDebug("window:unhandledrejection", {
          reason: formatDebugError(event.reason),
        });
      },
      onVisibilityChange: () => {
        logResizeDebug("document:visibility-change", {
          hidden: document.hidden,
          visibilityState: document.visibilityState,
        });
      },
      onColorSchemeChange: (matchesLight) => {
        const followsSystemTheme = !document.documentElement.hasAttribute("data-theme");
        logResizeDebug("theme:system-change", {
          matchesLight,
          followsSystemTheme,
        });

        const updates: Promise<unknown>[] = [syncTrayConfig(get(settings).trayConfig, null)];
        if (followsSystemTheme) {
          updates.push(syncNativeWindowSurface());
        }

        void Promise.allSettled(updates);
      },
    });
    logResizeDebug("app:mount", {});

    const init = async () => {
      await resizeOrch!.refreshWindowMetrics();
      applyMonitorMetricsToView();

      // Warm-ups wait for the first publish: the backend's first refresh
      // drops what it computed before, so one sent earlier would run twice.
      // Listening before bootstrap lets the loop start, so none is missed.
      holdWarmupsUntilPublish();
      try {
        unlistenPublish = await listen("data-updated", () => notePublish());
      } catch {
        notePublish();
      }
      if (cancelled) {
        unlistenPublish?.();
        return;
      }

      // Load persisted settings and apply theme + defaults (non-blocking)
      try {
        const saved = await loadSettings();
        if (cancelled) return;
        const runtime = await initializeRuntimeFromSettings(saved);
        if (cancelled) return;
        logResizeDebug("app:settings-loaded", {
          provider: runtime.provider,
          period: runtime.period,
        });
      } catch {
        // Settings load failed — continue with defaults
        logResizeDebug("app:settings-load-failed", {});
      }
      settingsLoaded = true;
      await refreshDisplayScale("settings-loaded");
      if (cancelled) return;

      // Restore the window to its last-known height before the chart renders.
      // In fixed-height mode, don't restore persisted height — content will
      // drive the height until data arrives, then fixedH locks in.
      const fixedH = resizeOrch!.getFixedWindowH?.() ?? 0;
      if (fixedH <= 0) {
        const restoredHeight = await getLastWindowHeight();
        if (!cancelled && restoredHeight) {
          try {
            await invoke("set_window_size_and_align", {
              width: windowWidthForScale(resizeOrch!.getDisplayScale()),
              height: Math.round(restoredHeight),
            });
            persistedWindowHeight = restoredHeight;
            logResizeDebug("app:window-height-restored", { height: restoredHeight });
          } catch (e) {
            logResizeDebug("app:window-height-restore-failed", {
              error: formatDebugError(e),
            });
          }
        }
      }

      // The anchor edge is a cheap IPC: ask for it beside the first view.
      const anchorEdge = isWindows()
        ? invoke<string>("get_window_anchor_edge").catch(() => null)
        : null;
      if (get(settings).hasSeenWelcome) {
        await loadInitialData();
        if (cancelled) return;
      }
      if (anchorEdge) {
        const edge = await anchorEdge;
        if (edge) {
          document.documentElement.setAttribute("data-anchor", edge);
          windowBottomAnchored = edge === "bottom";
          resizeOrch?.setChartHoverPinned(windowBottomAnchored);
          applyShrinkMode();
        }
      } else {
        // The macOS tray popover and the Linux top-right window shrink from
        // the bottom, so shrinks never need to wait for the pointer to leave.
        resizeOrch?.setAnchorEdge("top");
      }

      void refreshStatuslineProbe();
      appReady = true;

      if (popEl) {
        observer = new ResizeObserver((entries) => {
          logResizeDebug("resize:observer-fired", {
            entries: entries.map((entry) => ({
              width: entry.contentRect.width,
              height: entry.contentRect.height,
            })),
          });
          resizeOrch?.resizeToContent("resize-observer");
        });
        observer.observe(popEl);
        // Defer shrink-resizes while the cursor is anywhere over the popover
        // window; collapse (eased) only once it leaves the window. Track at the
        // viewport (documentElement), NOT popEl: while a shrink is deferred the
        // window stays tall but the content is short, so popEl no longer fills
        // the window. A pointer move into that bare strip — or any move that
        // crosses popEl's shrunken box while the cursor is still inside the
        // window — would fire popEl's mouseleave and flush the shrink early,
        // collapsing the window out from under the user. documentElement is the
        // root element and owns every viewport point a child doesn't cover, so
        // its mouseleave fires only at the true window edge. The mousemove
        // re-arm covers the case where the popover opens under a stationary
        // cursor (no enter event fires); setMouseOverWindow early-returns when
        // the state is unchanged, so these frequent calls are cheap no-ops.
        const docEl = document.documentElement;
        onViewportPointerEnter = () => resizeOrch?.setMouseOverWindow(true);
        onViewportPointerLeave = () => resizeOrch?.setMouseOverWindow(false);
        onViewportPointerMove = () => resizeOrch?.setMouseOverWindow(true);
        docEl.addEventListener("mouseenter", onViewportPointerEnter);
        docEl.addEventListener("mouseleave", onViewportPointerLeave);
        window.addEventListener("mousemove", onViewportPointerMove);
        syncSizeAndVerify("initial-mount");
        // Wait one frame so the Chart finishes its first paint, then allow
        // shrink-direction resizes. Until now the orchestrator has buffered
        // shrinks so the window doesn't collapse between "data arrived" and
        // "chart rendered".
        await tick();
        resizeOrch?.markInitialContentReady();
      }

      // Silent background refresh — the backend just recomputed. Clearing
      // the cache + cold-fetching here re-showed the loading spinner over
      // live data every ~120s; keep the view and swap in fresh numbers.
      // While the popover is hidden, a 5h/day view refetches on a publish
      // every 5 min at most, so a show paints recent numbers at the right
      // height without rebuilding the rolling window at every tick. Longer
      // views are not kept warm while hidden: a refetch would compute them
      // under the backend's compute gate for nobody, so they wait for the
      // next show, which paints the cached payload and swaps in the refetch.
      viewRefresh = refreshWhenVisible(() => {
        fetchData(provider, period, offset, { silent: true });
        if (period === "5h") fetchRateLimits(backendScope(provider));
      }, () => (period === "5h" || period === "day" ? 5 * 60_000 : Infinity));
      unlisten = await listen("data-updated", () => {
        logResizeDebug("app:data-updated-event", {
          provider,
          period,
          offset,
        });
        viewRefresh?.request();
      });
      // A publish may have come before this listener: catch it up too.
      viewRefresh.request();

      unlistenWindowResize = await tauriWindow.onResized(({ payload }) => {
        const resizedWidth = Math.round(payload.width);
        const widthChanged =
          lastTauriWindowWidth !== null &&
          resizedWidth !== lastTauriWindowWidth;
        lastTauriWindowWidth = resizedWidth;
        logResizeDebug("tauri:window-resized", {
          width: payload.width,
          height: payload.height,
          widthChanged,
        });
        if (widthChanged) {
          scheduleWindowGeometryRecalibration("tauri-window-resized");
        }
      });

      if (cancelled) {
        unlisten();
        unlisten = undefined;
        unlistenWindowResize?.();
        unlistenWindowResize = undefined;
      }
    };

    function onChartHover(e: Event) {
      const { active, durationMs } = (e as CustomEvent<ChartHoverDetail>).detail;
      if (!active) {
        chartPinH = null;
      } else if (windowBottomAnchored && chartPinH === null && popEl) {
        chartPinH = popEl.clientHeight;
      }
      resizeOrch?.setChartHoverActive(active, durationMs);
    }
    window.addEventListener("chart-hover", onChartHover);

    init();

    return () => {
      cancelled = true;
      unlisten?.();
      unlistenPublish?.();
      stopVisibility?.();
      viewRefresh?.stop();
      unlistenWindowResize?.();
      const docEl = document.documentElement;
      if (onViewportPointerEnter) docEl.removeEventListener("mouseenter", onViewportPointerEnter);
      if (onViewportPointerLeave) docEl.removeEventListener("mouseleave", onViewportPointerLeave);
      if (onViewportPointerMove) window.removeEventListener("mousemove", onViewportPointerMove);
      if (monitorRecalibrationTimer) clearTimeout(monitorRecalibrationTimer);
      observer?.disconnect();
      window.removeEventListener("chart-hover", onChartHover);
      resizeOrch?.destroy();
      resizeOrch = null;
      unsubDisplayScale();
      unsubShrinkMode();
      cleanupListeners();
    };
  });
</script>

<div class="pop">
  <div
    class="pop-content"
    class:is-scroll-locked={isScrollLocked}
    bind:this={popEl}
    style:max-height="{chartPinH ?? scrollThresholdH}px"
    style:overflow-y={chartPinH !== null || isScrollLocked || scrollThresholdH < DEFAULT_MAX_WINDOW_HEIGHT ? 'auto' : 'visible'}
  >
      {#if !showSettings}<UpdateBanner />{/if}
      {#if !showSplash && !showPermissionsOnboarding && !showSettings}
        <ResetCelebration providers={resetProviders} />
      {/if}
      {#if showSplash}
        <SplashScreen ready={appReady} onComplete={() => { showSplash = false; tick().then(() => syncSizeAndVerify("splash-complete")); }} />
      {:else if showPermissionsOnboarding}
        <PermissionsOnboarding
          onFinish={handleOnboardingFinish}
        />
      {:else if appReady && !data}
        <div class={viewTransitionClass}><SetupScreen /></div>
      {:else if showSettings}
        <div class={viewTransitionClass}><Settings onBack={handleSettingsClose} /></div>
      {:else if showCalendar}
        <div class={viewTransitionClass}><Calendar onBack={handleCalendarClose} /></div>
      {:else if selectedDevice}
        <div class={viewTransitionClass}><SingleDeviceView device={selectedDevice} onBack={handleDeviceBack} /></div>
      {:else if showDevices}
        <div class={viewTransitionClass}><DevicesView onBack={() => { showDevices = false; }} onDeviceSelect={handleDeviceSelect} onSettings={handleSettingsOpen} /></div>
      {:else if data}
        <div class="data-view {viewTransitionClass}">
        {#if showRefresh}<div class="refresh-bar" aria-hidden="true"></div>{/if}
        <div class="app-header">
          <Toggle
            active={provider}
            options={headerToggleOptions}
            onChange={handleProviderChange}
            {brandTheming}
          />
          <TimeTabs active={period} onChange={handlePeriodChange} />
        </div>
        <div class="app-scroll" bind:this={scrollPaneEl}>
        <div class="edge-fade top" aria-hidden="true"></div>
        {#if period !== "5h" && data}
          <DateNav
            periodLabel={formatPeriodLabel(data, $tr)}
            hasEarlierData={data.has_earlier_data}
            isAtPresent={offset === 0}
            onBack={() => handleOffsetChange(-1)}
            onForward={() => handleOffsetChange(1)}
            onReset={handleOffsetReset}
          />
        {/if}
        {#if placeholderLoading}
          <div class="loading">
            <div class="spinner"></div>
            <div class="loading-text">{$tr.popover.loadingData}</div>
          </div>
        {:else}
          <div class="data-content" style:animation-name={dataTransitionCounter > 1 ? 'contentFade' : 'none'}>
          <MetricsRow {data} />
          {#if data.usage_warning && data.usage_warning !== dismissedWarningText}
            <div class="usage-warning">
              <div class="usage-warning-header">
                <div class="usage-warning-title">{$tr.popover.usageWarningTitle}</div>
                <button
                  class="usage-warning-dismiss"
                  onclick={() => { dismissedWarningText = data?.usage_warning ?? null; }}
                  aria-label={$tr.popover.dismissWarningAria}
                >&times;</button>
              </div>
              <div class="usage-warning-text">{data.usage_warning}</div>
            </div>
          {/if}
          {#if refreshError}
            <div class="usage-warning">
              <div class="usage-warning-header">
                <div class="usage-warning-title">{$tr.popover.refreshFailedTitle}</div>
                <button
                  class="usage-warning-dismiss"
                  onclick={() => usageRefreshError.set(false)}
                  aria-label={$tr.popover.dismissRefreshErrorAria}
                >&times;</button>
              </div>
              <div class="usage-warning-text">{$tr.popover.refreshFailedText}</div>
              <button
                class="usage-warning-retry"
                onclick={() => fetchData(provider, period, offset, { silent: true })}
              >{$tr.common.retry}</button>
            </div>
          {/if}
          <div class="hr"></div>

          {#if period === "5h"}
            {#if $settings.rateLimitsEnabled && visibleUsableRateLimitProviders.length > 0}
              {#each visibleUsableRateLimitProviders as rateLimitProvider, index (rateLimitProvider)}
                <UsageBars
                  providerLabel={provider === ALL_USAGE_PROVIDER_ID ? getUsageProviderLabel(rateLimitProvider) : undefined}
                  rateLimits={providerPayload(rateLimits, rateLimitProvider)!}
                />
                {#if rateLimitProvider === "claude"}
                  <ClaudeProfileLimits fetchedAt={providerPayload(rateLimits, "claude")!.fetchedAt} />
                {/if}
                {#if index < visibleUsableRateLimitProviders.length - 1}
                  <div class="hr"></div>
                {/if}
              {/each}
              {#if statuslineProbeStatus === "script_missing" || statuslineProbeStatus === "not_installed"}
                <div class="rate-limit-stale-banner" data-state="warn">
                  <div class="rl-stale-row">
                    <span class="rl-stale-dot" aria-hidden="true"></span>
                    <span class="rl-stale-headline">{$tr.rateLimits.statuslineAttention}</span>
                  </div>
                  <div class="rl-stale-body">
                    {$tr.rateLimits.statuslineBody}
                  </div>
                  <button
                    type="button"
                    class="rate-limit-cta"
                    onclick={handleInstallStatusline}
                    disabled={statuslineBusy}
                  >
                    {statuslineBusy ? $tr.rateLimits.reinstalling : $tr.rateLimits.reinstallStatusline}
                  </button>
                </div>
              {/if}
            {:else if !$settings.rateLimitsEnabled}
              <div class="rate-limit-empty">
                <svg class="empty-icon" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="var(--t4)" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
                  <rect x="3" y="11" width="18" height="11" rx="2" ry="2"></rect>
                  <path d="M7 11V7a5 5 0 0 1 10 0v4"></path>
                </svg>
                <div class="rate-limit-empty-title">{$tr.rateLimits.offTitle}</div>
                <div class="rate-limit-empty-text">
                  {$tr.rateLimits.offBody}
                  {$tr.rateLimits.offBodyLocal}
                </div>
                <button
                  type="button"
                  class="rate-limit-cta"
                  onclick={handleEnableRateLimits}
                  disabled={rateLimitsEnableBusy}
                >
                  {$tr.rateLimits.enable}
                </button>
              </div>
            {:else if rateLimitsRequest.loading}
              <div class="rate-limit-skeleton" aria-busy="true">
                {#each [1, 2] as _}
                  <div class="rate-limit-skeleton-row">
                    <div class="skeleton" style="width: 50px; height: 8px"></div>
                    <div class="skeleton" style="width: 100%; height: 14px; border-radius: 7px"></div>
                  </div>
                {/each}
              </div>
            {:else}
              <div class="rate-limit-empty">
                <svg class="empty-icon" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="var(--t4)" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
                  <circle cx="12" cy="12" r="10"></circle>
                  <line x1="12" y1="8" x2="12" y2="12"></line>
                  <line x1="12" y1="16" x2="12.01" y2="16"></line>
                </svg>
                <div class="rate-limit-empty-title">{$tr.rateLimits.unavailable}</div>
                <div class="rate-limit-empty-text">
                  {#if isRateLimitProvider(provider) && (data.total_tokens > 0 || data.total_cost > 0)}
                    {$tr.rateLimits.idle[provider] ?? getRateLimitIdleSummary(provider)}
                  {:else}
                    {rateLimitsRequest.error ?? $tr.rateLimits.unableToLoadData}
                  {/if}
                </div>
              </div>
            {/if}
          {:else if data.total_cost === 0 && data.total_tokens === 0}
            <div class="empty-period">
              {#if data.provider_detected === false}
                <svg class="empty-icon" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="var(--t4)" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
                  <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"></path>
                  <polyline points="7 10 12 15 17 10"></polyline>
                  <line x1="12" y1="15" x2="12" y2="3"></line>
                </svg>
                <span class="empty-title">{providerNotInstalledTitle(provider)}</span>
                <span class="empty-subtitle">{providerNotInstalledHint(provider)}</span>
              {:else}
                <svg class="empty-icon" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="var(--t4)" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
                  <path d="M12 2L2 7l10 5 10-5-10-5z"></path>
                  <path d="M2 17l10 5 10-5"></path>
                  <path d="M2 12l10 5 10-5"></path>
                </svg>
                <span>{emptyPeriodLabel(period, offset)}</span>
              {/if}
            </div>
          {:else}
            <Chart buckets={data.chart_buckets} dataKey={`${provider}-${period}-${offset}`} deviceBuckets={data.device_chart_buckets} projectBuckets={$settings.showProjects ? data.project_chart_buckets : null} />
          {/if}

          {#if (period !== "5h" && data.model_breakdown.length > 0) || data.subagent_stats || ($settings.showProjects && data.project_stats?.length) || data.profile_stats?.length || (data.device_breakdown && data.device_breakdown.length > 0)}
            <div class="hr"></div>
            <Breakdown
              models={period !== "5h" ? data.model_breakdown : []}
              totalTokens={data.total_tokens}
              onAccordionToggle={(detail) => resizeOrch?.handleBreakdownAccordionToggle(detail)}
              subagentStats={data.subagent_stats}
              projectStats={$settings.showProjects ? data.project_stats : null}
              profileStats={data.profile_stats}
              deviceBreakdown={data.device_breakdown}
              onDeviceSelect={handleDeviceSelect}
              onShowAllDevices={() => { showDevices = true; }}
            />
          {/if}
      </div>
      {/if}
        <div class="edge-fade bottom" aria-hidden="true"></div>
        </div>
      <div class="app-footer">
        <Footer {data} onSettings={handleSettingsOpen} onCalendar={handleCalendarOpen} onDevices={() => { showDevices = true; }} />
      </div>
      </div>
    {:else}
      <div class="loading">
        <div class="spinner"></div>
        <div class="loading-text">{$tr.popover.loadingData}</div>
      </div>
    {/if}
  </div>
</div>

<style>
  .pop {
    width: 100%;
    box-shadow: none;
    animation: popIn var(--t-slow) var(--ease-out) both;
  }
  .pop-content {
    position: relative;
    min-width: 0;
    scrollbar-width: none;
    -ms-overflow-style: none;
    /* `none` disables the macOS rubber-band overscroll on this region.
       Without it, an over-swipe past the top translates the entire
       scroll content (including any sticky header in it) as a
       single visual unit — the header rides along with the bounce
       instead of staying pinned, which reads as a bug since the header
       is the user's stable anchor. With elastic motion off, the sticky
       header truly stays put on every gesture. Also implies
       `overscroll-behavior: contain`, so bounces don't chain to
       ancestors. */
    overscroll-behavior: none;
  }
  /* The only thing that tells the user the window stopped growing and the rest
     is below. It has to be a mask, not an element: `.pop-content`'s height is
     measured by the resize orchestrator and fed straight back into setSize, so
     anything that participates in layout re-enters that loop (the one
     RESIZE_HYSTERESIS_PX exists to damp). A mask is paint-only.
     ponytail: the fade is static — it stays put once you scroll to the bottom.
     Making it retract there needs a scroll listener plus a second piece of
     state; add that only if the constant fade reads as noise. */
  .pop-content.is-scroll-locked:not(:has(.app-footer)) {
    -webkit-mask-image: linear-gradient(to bottom, #000 calc(100% - 24px), transparent 100%);
    mask-image: linear-gradient(to bottom, #000 calc(100% - 24px), transparent 100%);
  }
  .pop-content::-webkit-scrollbar {
    display: none;
  }
  /* The main view is header | scroll pane | footer, and only the pane
     scrolls. Content never passes under the bars, so they paint no backdrop
     of their own: in glass mode one doubled the translucent tint into darker
     slabs with hard edges, and its blur was recomputed on every scroll frame.
     The popover's max-height caps the view and the pane gives way; the resize
     orchestrator adds the pane's hidden overflow back when it measures
     (getScrollPaneEl). The provider Toggle and TimeTabs stay in the header;
     DateNav scrolls with the data. */
  .pop-content:has(> .data-view) {
    display: flex;
    flex-direction: column;
  }
  .data-view {
    display: flex;
    flex-direction: column;
    flex: 0 1 auto;
    min-height: 0;
  }
  .app-header,
  .app-footer {
    flex: none;
  }
  .app-scroll {
    flex: 0 1 auto;
    min-height: 0;
    overflow-y: auto;
    scrollbar-width: none;
    /* Native momentum and edge bounce stay on: with the bars outside the
       pane, a bounce moves only the content. `contain` stops it chaining. */
    overscroll-behavior: contain;
  }
  .app-scroll::-webkit-scrollbar {
    display: none;
  }
  /* Outside glass mode the surface is opaque, so a strip of it fades content
     into the bars: under the header once content is scrolled past the top,
     above the footer while more is below. The strips are sticky children of
     the pane that take no height, so the compositor carries them with the
     scroll. Glass mode clips at the bars instead: its translucent surface
     can't cover content, and a tinted strip over glass reads as a slab.
     Measured against alternatives in a scroll trace: a mask on the pane
     repaints the whole pane whenever it changes, and strips laid over the
     pane from outside it, or toggled by scroll-event flags, drop frames. */
  .edge-fade {
    display: none;
    position: sticky;
    z-index: 1;
    height: 24px;
    pointer-events: none;
    background: var(--surface);
    background-image: linear-gradient(var(--provider-bg), var(--provider-bg));
    opacity: 0;
  }
  :global(:root:not([data-glass="true"])) .edge-fade {
    display: block;
  }
  /* Glass mode fades the content itself into the bars, as the system's own
     scroll edges do: a strip of any colour over glass reads as a slab, and a
     backdrop-filter strip inside the scroller breaks WebKit's clipping (the
     content showed through the header). The mask's fade lengths are driven by
     the scroll, so it changes only over the first and last 24px and is a
     static mask in between; without scroll timelines there is no fade. */
  @supports (animation-timeline: scroll()) {
    :global(:root[data-glass="true"]) .app-scroll {
      -webkit-mask-image: linear-gradient(to bottom, transparent 0, #000 var(--fade-top),
        #000 calc(100% - var(--fade-bottom)), transparent 100%);
      mask-image: linear-gradient(to bottom, transparent 0, #000 var(--fade-top),
        #000 calc(100% - var(--fade-bottom)), transparent 100%);
      animation-name: scrollFadeTop, scrollFadeBottom;
      animation-timing-function: linear;
      animation-fill-mode: both;
      animation-timeline: scroll(self block), scroll(self block);
      animation-range: 0px 24px, calc(100% - 24px) 100%;
    }
  }
  @keyframes scrollFadeTop {
    from { --fade-top: 0px; }
    to { --fade-top: 24px; }
  }
  @keyframes scrollFadeBottom {
    from { --fade-bottom: 24px; }
    to { --fade-bottom: 0px; }
  }
  .edge-fade.top {
    top: 0;
    margin-bottom: -24px;
    -webkit-mask-image: linear-gradient(to bottom, #000, transparent);
    mask-image: linear-gradient(to bottom, #000, transparent);
  }
  .edge-fade.bottom {
    bottom: 0;
    margin-top: -24px;
    -webkit-mask-image: linear-gradient(to top, #000, transparent);
    mask-image: linear-gradient(to top, #000, transparent);
  }
  /* Scroll-driven, so the compositor runs them with the scroll and the main
     thread never wakes: the top strip grows in over the first 24px of scroll
     and the bottom one retracts over the last 24px. Without scroll timelines
     there are no strips. */
  @supports (animation-timeline: scroll()) {
    .edge-fade {
      animation-timing-function: linear;
      animation-fill-mode: both;
      animation-timeline: scroll(nearest block);
    }
    .edge-fade.top {
      animation-name: edgeFadeIn;
      animation-range: 0px 24px;
    }
    .edge-fade.bottom {
      animation-name: edgeFadeOut;
      animation-range: calc(100% - 24px) 100%;
    }
  }
  @keyframes edgeFadeIn {
    from { opacity: 0; }
    to { opacity: 1; }
  }
  @keyframes edgeFadeOut {
    from { opacity: 1; }
    to { opacity: 0; }
  }
  .hr { height: 1px; background: var(--border-subtle); margin: 0 12px; }
  .loading {
    display: flex; flex-direction: column; align-items: center;
    justify-content: center; padding: 12px 24px;
  }
  .spinner {
    width: 18px; height: 18px;
    border: 2px solid var(--border);
    border-top-color: var(--t2);
    border-radius: 50%;
    animation: spin 0.8s linear infinite;
    margin-bottom: 10px;
  }
  .loading-text {
    font: 400 var(--fs-label)/1 var(--font-ui);
    color: var(--t3);
  }
  .loading-bars {
    display: flex; align-items: center; justify-content: center;
    padding: 24px 0;
  }
  .rate-limit-empty,
  .rate-limit-stale-banner {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 18px 14px 16px;
    animation: fadeUp .28s ease both .09s;
  }
  .rate-limit-stale-banner {
    padding-top: 8px;
  }
  .rl-stale-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .rl-stale-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--t4);
    flex-shrink: 0;
  }
  .rate-limit-stale-banner[data-state="warn"] .rl-stale-dot {
    background: #d88d31;
  }
  .rl-stale-headline {
    font: 500 var(--fs-label)/1 var(--font-ui);
    color: var(--t2);
  }
  .rl-stale-body {
    font: 400 var(--fs-small)/1.4 var(--font-ui);
    color: var(--t3);
    padding-left: 12px;
  }
  .rate-limit-empty-title {
    font: 500 var(--fs-body)/1 var(--font-ui);
    color: var(--t1);
  }
  .rate-limit-empty-text {
    font: 400 var(--fs-small)/1.4 var(--font-ui);
    color: var(--t3);
  }
  .usage-warning {
    margin: 8px 14px 0;
    padding: 8px 9px;
    border-radius: 8px;
    background: color-mix(in srgb, #d88d31 12%, transparent);
    border: 1px solid color-mix(in srgb, #d88d31 30%, transparent);
  }
  .usage-warning-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 3px;
  }
  .usage-warning-header .usage-warning-title {
    margin-bottom: 0;
  }
  .usage-warning-title {
    font: 600 var(--fs-small)/1.2 var(--font-ui);
    color: var(--t1);
  }
  .usage-warning-dismiss {
    background: none;
    border: none;
    padding: 0;
    width: 18px;
    height: 18px;
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--t3);
    cursor: var(--cursor-action);
    font-size: var(--fs-title);
    line-height: 1;
    border-radius: 3px;
    flex-shrink: 0;
  }
  .usage-warning-dismiss:hover {
    color: var(--t1);
    background: var(--surface-hover);
  }
  .usage-warning-text {
    font: 400 var(--fs-small)/1.35 var(--font-ui);
    color: var(--t2);
  }
  .usage-warning-retry {
    margin-top: 6px;
    padding: 3px 8px;
    border: 1px solid color-mix(in srgb, #d88d31 40%, transparent);
    border-radius: 5px;
    background: transparent;
    color: var(--t1);
    font: 500 var(--fs-small)/1 var(--font-ui);
    cursor: var(--cursor-action);
  }
  .usage-warning-retry:hover {
    background: var(--surface-hover);
  }
  .rate-limit-cta {
    margin-top: 10px;
    align-self: flex-start;
    padding: 6px 11px;
    border: none;
    border-radius: 6px;
    background: var(--accent, #6366f1);
    color: white;
    font: 500 var(--fs-label)/1 var(--font-ui);
    cursor: var(--cursor-action);
    transition: filter var(--t-fast) ease;
  }
  .rate-limit-cta:hover:not(:disabled) { filter: brightness(1.08); }
  .rate-limit-cta:disabled {
    cursor: default;
    opacity: .55;
  }

  /* Polished re-grant CTA — quieter than the welcome flow's primary button.
     Reads as a soft tinted chip, not a saturated action. */
  .kc-cta {
    margin-top: 8px;
    align-self: flex-start;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 6px 11px 6px 9px;
    border: 1px solid var(--accent-soft, rgba(255,255,255,0.10));
    border-radius: 999px;
    background: var(--accent-soft, rgba(255,255,255,0.06));
    color: var(--accent, var(--t1));
    font: 500 var(--fs-label)/1 var(--font-ui);
    letter-spacing: .15px;
    cursor: var(--cursor-action);
    transition: background var(--t-fast) ease, border-color var(--t-fast) ease;
  }
  .kc-cta:hover:not(:disabled) {
    background: color-mix(in srgb, var(--accent, white) 18%, transparent);
    border-color: color-mix(in srgb, var(--accent, white) 30%, transparent);
  }
  .kc-cta:active:not(:disabled) {
    background: color-mix(in srgb, var(--accent, white) 26%, transparent);
  }
  .kc-cta:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .kc-cta-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 16px; height: 16px;
    color: var(--accent, var(--t1));
    opacity: 0.85;
  }
  .refresh-bar {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    height: 2px;
    /* Overlays the top edge of the popover. */
    z-index: 4;
    pointer-events: none;
    background: linear-gradient(90deg, transparent 0%, var(--t3) 50%, transparent 100%);
    background-size: 200% 100%;
    animation: shimmer 1.2s ease-in-out infinite;
    border-radius: 14px 14px 0 0;
  }
  @keyframes shimmer {
    0% { background-position: 200% 0; }
    100% { background-position: -200% 0; }
  }
  .empty-period {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    text-align: center;
    color: var(--t3);
    font: 400 var(--fs-label)/1 var(--font-ui);
    padding: 32px 0;
  }

  /* ── View entrance transitions ── */
  .view-enter-fade {
    animation: viewFadeIn var(--t-normal) var(--ease-out) both;
  }
  .view-enter-right {
    animation: viewSlideInRight var(--t-normal) var(--ease-out) both;
  }
  .view-enter-left {
    animation: viewSlideInLeft var(--t-normal) var(--ease-out) both;
  }

  /* ── Data content fade on provider/period switch ── */
  .data-content {
    animation-duration: var(--t-normal);
    animation-timing-function: var(--ease-out);
    animation-fill-mode: both;
  }

  /* ── Empty state icons ── */
  .empty-icon {
    display: block;
    margin-bottom: 2px;
    opacity: 0.6;
  }
  .rate-limit-empty .empty-icon {
    margin-bottom: 6px;
  }
  .empty-title {
    font: 600 var(--fs-body)/1 var(--font-ui);
    color: var(--t2);
  }
  .empty-subtitle {
    font: 400 var(--fs-label)/1.4 var(--font-ui);
    color: var(--t3);
    max-width: 220px;
  }

  /* ── Rate limit skeleton loading ── */
  .rate-limit-skeleton {
    padding: 14px 14px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .rate-limit-skeleton-row {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
</style>
