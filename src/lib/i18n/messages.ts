/**
 * Shape of every UI string catalog. Each locale file (`en.ts`, `zh-Hans.ts`)
 * declares an object that `satisfies Messages`, so a missing or extra key is a
 * type error. Keys are namespaced by the feature that owns them; add a new
 * namespace (`popover`, `rateLimits`, …) rather than reusing a key whose
 * meaning only fits another screen.
 *
 * Entries that take arguments are functions so their parameters are type
 * checked. Keep them to formatting: they must never branch on a language code.
 */
/** A calendar date as its parts; `month` is 1–12. */
export interface DateParts {
  year: number;
  month: number;
  day: number;
}

/** Copy for one row of the Privacy & Permissions panel. */
export interface PermissionCopy {
  title: string;
  why: string;
  requestCopy: string;
}

export interface Messages {
  /** Words that mean exactly the same on every screen. */
  common: {
    /** The header tab that sums every provider. */
    allTab: string;
    retry: string;
    cancel: string;
    copy: string;
    copied: string;
  };

  /** Relative time ("5m ago"). Built from these words, not Intl, so output does not depend on the engine's ICU data. */
  time: {
    justNow: string;
    never: string;
    secondsAgo: (n: number) => string;
    minutesAgo: (n: number) => string;
    hoursAgo: (n: number) => string;
    daysAgo: (n: number) => string;
    /**
     * Date bar text for `UsagePayload.period_range`, one function per `kind`.
     * English matches the label Rust writes (`commands/period.rs`) exactly.
     */
    dayLabel: (date: DateParts) => string;
    /** Calendar span; names the shared year (and month) only once. */
    spanLabel: (start: DateParts, end: DateParts) => string;
    monthLabel: (date: DateParts) => string;
    yearLabel: (year: number) => string;
    /** Rolling window; both ends in full. */
    rangeLabel: (start: DateParts, end: DateParts) => string;
  };

  /** Float ball window. It reads no settings; Rust tells it the language. */
  floatBall: {
    widgetAria: string;
    toggleAria: string;
  };

  /** Main popover: period tabs, date bar, footer, loading and empty states. */
  popover: {
    // Period tabs (calendar "to date" mode, then rolling mode)
    tabUsage: string;
    tabToday: string;
    tabWeekToDate: string;
    tabMonthToDate: string;
    tabYearToDate: string;
    tabLast24h: string;
    tabLast7d: string;
    tabLastMonth: string;
    tabLastYear: string;

    // Date bar
    previousPeriodAria: string;
    currentPeriodAria: string;
    nextPeriodAria: string;

    // Footer
    cached: string;
    devicesAria: string;
    calendarAria: string;
    settingsAria: string;

    // Loading and empty states
    loadingData: string;
    emptyToday: string;
    emptyThisWeek: string;
    emptyThisMonth: string;
    emptyYet: string;
    emptyPastDay: string;
    emptyPastPeriod: string;
    notInstalledTitle: (provider: string) => string;
    installClaudeHint: string;
    installCodexHint: string;
    installCursorHint: string;
    installProviderHint: string;

    // Warning banners (their body text comes from Rust and stays English)
    usageWarningTitle: string;
    dismissWarningAria: string;
    refreshFailedTitle: string;
    dismissRefreshErrorAria: string;
  };

  /** Privacy & Permissions panel in Settings (`permissions/surfaces.ts`). */
  permissions: {
    status: {
      enabled: string;
      afterWelcome: string;
      installed: string;
      pendingInstall: string;
      off: string;
      on: string;
      configured: string;
      bannerOnly: string;
    };
    usageLogs: PermissionCopy;
    claudeStatusline: PermissionCopy;
    claudeOtel: PermissionCopy;
    loginItem: PermissionCopy;
    sshConfig: PermissionCopy;
    codexResetWatch: PermissionCopy;
    updates: PermissionCopy;
    /** Paths with a note; the path part must stay exactly as written. */
    paths: {
      sessionIndex: string;
      sessionGit: string;
      statuslineSettings: string;
      otelSettings: string;
      sshIncludes: string;
    };
  };

  /** Settings screen. */
  settings: {
    // General
    displaySizeAuto: string;
    refreshOff: string;
    barsOff: string;
    dailyCapNone: string;
    installUpdate: string;
    downloadUpdate: string;
    clearFailed: string;
    installFailed: string;
    manage: string;
    title: string;
    models: string;
    projects: string;

    // Appearance
    appearance: string;
    language: string;
    langAuto: string;
    langZhHans: string;
    langEn: string;
    theme: string;
    themeLight: string;
    themeDark: string;
    themeSystem: string;
    displaySize: string;
    brandTheming: string;
    glassEffect: string;

    // Display
    display: string;
    defaultProvider: string;
    defaultPeriod: string;
    periodUsage: string;
    periodDayShort: string;
    periodWeekShort: string;
    periodMonthShort: string;
    periodMode: string;
    periodModeToDate: string;
    periodModeRolling: string;
    projectsTooltip: string;
    dailyPlan: string;
    dailyPlanTooltip: string;
    dailyCap: string;
    dailyCapTooltip: string;
    currency: string;
    costAlert: string;

    // Visibility
    visibility: string;
    headerTabs: string;
    headerTabsAria: string;
    ofCount: (a: number, b: number) => string;
    enableAtLeastOneTab: string;
    atLeastOneTabVisible: string;
    toggleTabAria: (enabled: boolean, title: string) => string;
    hiddenCount: (n: number) => string;
    loadingModelsAria: string;
    modelsLoadFailed: string;
    noModelsDiscovered: string;

    // Remote Devices (SSH / Auto Sync)
    remoteDevices: string;
    syncAll: string;
    syncing: string;
    sshHosts: string;
    sshHostsAria: string;
    sshHostsDesc: string;
    syncAndIncludeAria: (name: string) => string;
    testConnection: string;
    testConnectionAria: (name: string) => string;
    testing: string;
    testPassed: string;
    testFailed: string;
    noSshHosts: string;
    autoSync: string;
    autoSyncDevicesAria: string;
    autoSyncDesc: string;
    loadingDevices: string;
    includeDeviceAria: (name: string) => string;
    noAutoSyncDevices: string;
    savedIncludePreference: string;
    syncedAgo: (relative: string) => string;
    sshConnectedProgress: (connected: number, total: number) => string;
    syncFailedSummary: (hosts: string, elapsed: string) => string;
    syncFinishedSummary: (elapsed: string) => string;
    devicesEnabled: (n: number) => string;
    testAll: string;

    // Status Displays (Tray / Float Ball)
    statusDisplays: string;
    menuBar: string;
    floatingBall: string;
    bars: string;
    menuBarBars: string;
    floatingBallBars: string;
    showPercentages: string;
    format: string;
    showCostOption: string;
    precision: string;

    // Integrations
    integrations: string;
    notConnected: string;
    officialApiKey: string;
    connected: string;
    disconnect: string;
    cursorKeyHint: string;
    cursorFindKeyBtn: string;
    cursorDashboardHint: string;
    waitingForCursor: string;
    openCursorToRefresh: string;
    headlessClaudeCode: string;
    headlessClaudeHintBefore: string;
    headlessClaudeHintMiddle1: string;
    headlessClaudeHintMiddle2: string;
    headlessClaudeHintAfter: string;
    portInUse: (port: number, detail: string | null) => string;
    scriptsIsolateSettings: string;
    scriptsIsolateHintBefore: string;
    scriptsIsolateHintMiddle: string;
    scriptsIsolateHintAfter: string;
    codexResetWatch: string;
    codexResetWatchHint: string;

    // System
    system: string;
    launchAtLogin: string;
    showDockIcon: string;
    refresh: string;
    debugLogging: string;
    cache: string;
    importBtn: string;
    exportBtn: string;
    clearBtn: string;
    clearedDone: string;
    reloadBtn: string;
    reloadedCount: (n: number) => string;
    preparing: string;
    chooseFolder: string;
    chooseFolderTitle: string;

    // Updates
    updates: string;
    automaticUpdates: string;
    currentVersion: string;
    checking: string;
    versionAvailable: (v: string) => string;
    unableToCheck: string;
    upToDate: string;
    notCheckedYet: string;
    channel: string;
    official: string;
    lastChecked: string;
    checkForUpdates: string;
    installVersionLabel: (manual: boolean, version: string) => string;
    installingPercent: (percent: number | null | undefined) => string;

    // Privacy & Quit
    privacyAndPermissions: string;
    permissions: string;
    quitApp: string;

    // Import / export results and inline errors
    exportNothing: string;
    exportSaved: (records: number, sources: number, file: string) => string;
    importNothing: string;
    importNothingSkipped: (skipped: number) => string;
    importDone: (seen: number, added: number, deduplicated: number) => string;
    importSkippedSuffix: (skipped: number) => string;
    cursorAuthReadFailed: (error: string) => string;
    cursorDashboardOpenFailed: (error: string) => string;
    cursorLaunchFailed: (error: string) => string;
    autostartFailed: (enable: boolean, error: string) => string;

    // Headless Claude Code (OpenTelemetry) status
    otelUnavailable: string;
    otelPortBusy: string;
    otelConflict: string;
    otelOff: string;
    otelOn: string;
    otelTurnOn: string;
    otelTurnOff: string;
    otelConflictMessage: (key: string, value: string) => string;
  };
}
