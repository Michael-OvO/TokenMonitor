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
    /** Cost of a model that is priced at zero. */
    free: string;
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
    /** Duration unit suffixes, joined by `joinUnits`: "3d 4h" / "3天4小时". */
    units: { w: string; d: string; h: string; m: string };
    joinUnits: (parts: string[]) => string;
    resetsIn: (duration: string) => string;
    resetting: string;
    retryIn: (duration: string) => string;
    retrying: string;
    /** BCP 47 tag for Intl date formatting (reset chips). */
    intlLocale: string;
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
    refreshFailedText: string;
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
    announcedResets: PermissionCopy;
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
    cardDetails: string;
    shrinkImmediately: string;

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
    showIconOption: string;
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
    claudeDirs: string;
    claudeDirsHint: string;
    claudeDirAdd: string;
    claudeDirAlias: string;
    claudeDirAliasAria: (path: string) => string;
    claudeDirRemove: string;
    claudeDirRemoveAria: (path: string) => string;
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
    announcedResets: string;
    announcedResetsHint: string;
    codexResetWatch: string;
    codexResetWatchHint: string;
    codexResetDot: string;
    codexResetDotHint: string;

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
    channelKeyPrompt: (channel: string) => string;
    channelKeyTrust: string;
    channelKeyLabel: string;
    channelKeyForget: string;
    channelKeyUnavailable: (channel: string) => string;
    official: string;
    lastChecked: string;
    checkForUpdates: string;
    installVersionLabel: (manual: boolean, version: string) => string;
    /** Beside a skipped version in Settings. */
    updateSkipped: string;
    unskipUpdate: string;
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

  /** Cost and Tokens cards, and the File edits row under them. */
  metrics: {
    cost: string;
    overBudget: string;
    tokens: string;
    /** Word after a file count: "23 files". */
    files: (n: number) => string;
    /** Word after a model count: "3 models". */
    models: (n: number) => string;
    perMillion: string;
    projected: string;
    perHour: string;
    cache: string;
    burnRateTitle: string;
    projectedTitle: string;
    modelsTitle: string;
    perMillionTitle: string;
    linesAddedTitle: (n: string) => string;
    linesRemovedTitle: (n: string) => string;
    filesTouchedTitle: (n: string) => string;
    inputTokensTitle: (n: string) => string;
    outputTokensTitle: (n: string) => string;
    cacheTokensTitle: (n: string) => string;
    fileEdits: string;
    fileEditsNote: string;
    fileEditsTitle: string;
    per100Lines: string;
    code: string;
    docs: string;
    config: string;
    other: string;
    /** Composition covers only sessions that edited files. */
    scopeLabel: (editSessions: number, totalSessions: number, share: string) => string;
    scopeTitle: string;
    compositionAria: (shares: string, scope: string | null) => string;
    noEditsAria: string;
  };

  /** Breakdown section: agents, projects, models, devices. */
  breakdown: {
    title: string;
    agents: string;
    main: string;
    subagents: string;
    /** Short scope tags on the change-attribution row. */
    mainShort: string;
    subShort: string;
    tokensIn: (n: string) => string;
    tokensOut: (n: string) => string;
    tokensCache: (n: string) => string;
    projects: string;
    noProject: string;
    noWorkingDirectory: string;
    untitledSession: (id: string) => string;
    sessionTokens: (n: string) => string;
    subagentShare: (pct: string) => string;
    smallerSessions: (n: number) => string;
    moreProjects: (n: number) => string;
    /** Claude log roots (CLAUDE_CONFIG_DIR profiles). */
    profiles: string;
    /** The default Claude directories, as one profile. */
    defaultProfile: string;
    models: string;
    devices: string;
    thisDevice: string;
    moreDevices: (n: number) => string;
  };

  /** Cost / tokens chart. */
  chart: {
    aria: string;
    /** Header: "Cost by model". */
    title: (byTokens: boolean, noun: string) => string;
    nounModel: string;
    nounDevice: string;
    nounProject: string;
    showCost: string;
    showTokens: string;
    byModel: string;
    byDevice: string;
    byProject: string;
    showBar: string;
    showLine: string;
    showPie: string;
    total: string;
    showTotalLine: string;
    hideTotalLine: string;
    noData: string;
    /** Segment for the projects past the named ones. */
    otherProjects: string;
    /** Axis and tooltip label of a bucket. Rust writes `label` in English; `sortKey` is its machine-readable time. */
    bucketLabel: (label: string, sortKey: string | undefined) => string;
    shareAria: (byTokens: boolean, noun: string) => string;
  };

  /** Calendar heatmap screen. */
  calendar: {
    title: string;
    monthTitle: (year: number, month: number) => string;
    /** One-letter weekday column heads. */
    weekdays: { mon: string; tue: string; wed: string; thu: string; fri: string; sat: string; sun: string };
    mixedSources: string;
    legacyCalculation: string;
    dismissWarningAria: string;
    monthlyUsage: string;
    remaining: (amount: string) => string;
    loadFailed: string;
  };

  /** Devices screen and the single-device view. */
  devices: {
    title: string;
    loadingAria: string;
    loadFailed: string;
    dataLoadFailed: string;
    synced: (ago: string) => string;
    noData: string;
    noDataHint: string;
    settings: string;
    syncing: string;
    syncAll: string;
    /** Sync status by backend value; unknown values are shown as they are. */
    status: Partial<Record<string, string>>;
  };

  /** Update banner. */
  update: {
    failed: string;
    installing: (version: string) => string;
    available: (version: string) => string;
    download: string;
    install: string;
    skip: string;
    /** Inline confirmation after Skip. */
    skipConfirm: (version: string) => string;
    dismissAria: string;
  };

  /** Shown when no provider has logged any usage yet. */
  setup: {
    title: string;
    text: string;
  };

  /** Rate-limit bars, their empty states and the reset strip. */
  rateLimits: {
    /** Window names come from Rust in English ("Session (5hr)"); this words them. */
    windowLabel: (label: string) => string;
    /** "21% used". */
    percentUsed: (pct: string) => string;
    /** Budget unit after "$X / ": "5h", "hr", "wk", "day", "mo", or "3d". */
    budgetUnit: (unit: string) => string;
    statuslineAttention: string;
    statuslineBody: string;
    reinstalling: string;
    reinstallStatusline: string;
    offTitle: string;
    offBody: string;
    offBodyLocal: string;
    enable: string;
    unavailable: string;
    unableToLoadData: string;
    unableToLoad: string;
    rateLimited: string;
    noCurrentUsage: string;
    noData: string;
    idleIntegration: string;
    idleDefault: string;
    /** Per provider, when usage is logged but no limits came back. */
    idle: Partial<Record<string, string>>;
    estimateTitle: string;
    estimatedFromSpend: string;
    estimateSignedOut: string;
    estimateNoReading: string;
    signIn: string;
    signInToClaude: string;
    waitingForBrowser: string;
    signInTitle: string;
    resetAnnounced: (at: string) => string[];
    resetToClaim: (by: string) => string[];
    /** After a reset's date: the odds of another. */
    resetAgain: (days: number, percent: number) => string;
    resetOdds: (days: number, percent: number) => string[];
    resetOddsTitle: (tracker: string, days: number, percent: number) => string;
    announcedResetTitle: (tracker: string) => string;
    newReset: (provider: string) => string;
    newResetToClaim: (provider: string) => string;
    newResetClaimBy: (by: string) => string;
    newResetDismiss: string;
    /** Reset badges: the kind of reset, then its facts. */
    resetForecast: (p24: number, p48: number) => string[];
    resetForecastTitle: (p24: number, p48: number, observed: string, confidence: string) => string;
    today: string;
    /** After today's used share: " of 17%". */
    ofTarget: (target: string) => string;
    planTitle: (target: string, used: string) => string;
    onPace: string;
    under: (n: number) => string;
    over: (n: number) => string;
    limitIn: (duration: string) => string;
    stale: (label: string) => string;
    awaitingRefresh: string;
    includedInPlan: string;
    roughBudget: string;
    unlimitedCredits: string;
    credits: (amount: string) => string;
    creditsAvailable: string;
    noCredits: string;
    untrackedLabel: (pct: number) => string;
    untrackedTitle: (points: number, headlessHint: boolean) => string;
    onDemand: string;
    extraUsage: string;
    onDemandNote: string;
    extraUsageNote: string;
    resetChipTitle: string;
    /** Usage-limit reset strip header: "Resets  2 available  next in 11d". */
    resets: string;
    resetsAvailable: (n: number) => string;
    nextIn: (left: string) => string;
    expires: (when: string) => string;
    granted: (when: string) => string;
  };

  /** First-run and What's New wizard. */
  onboarding: {
    tagline: string;
    taglineReturning: string;
    currentVersionAria: string;
    highlightsAria: string;
    liveCost: string;
    liveCostBody: string;
    liveLimits: string;
    liveLimitsBody: string;
    staysLocal: string;
    staysLocalBody: string;
    whatsNew: string;
    grantPermissions: string;
    allReadyAria: string;
    partialAria: (done: number, total: number) => string;
    /** Between the counts in "1 of 2". */
    of: string;
    hintBoth: string;
    hintNone: string;
    hintOne: string;
    appData: string;
    appDataBullet1: string;
    appDataBullet2: string;
    appDataBullet3: string;
    statusline: string;
    statuslineBullet1: string;
    statuslineBullet2: string;
    statuslineBullet3: string;
    cursor: string;
    cursorBullet1: string;
    cursorBullet2: string;
    authorized: string;
    installed: string;
    connected: string;
    notConnected: string;
    notConnectedSetup: string;
    allowed: string;
    off: string;
    allowAccess: string;
    openSystemSettings: string;
    openingSettings: string;
    requesting: string;
    install: string;
    installing: string;
    allSet: string;
    allSetBody: string;
    allSetRevisit: string;
    getStarted: string;
    continue: string;
    back: string;
    loading: string;
    openApp: string;
  };
}
