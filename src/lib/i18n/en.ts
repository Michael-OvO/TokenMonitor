import type { DateParts, Messages } from "./messages.js";

const MONTHS = [
  "January", "February", "March", "April", "May", "June",
  "July", "August", "September", "October", "November", "December",
];

/** Full month name, as chrono's `%B`. */
const month = (d: DateParts) => MONTHS[d.month - 1];
/** "Nov 24", as chrono's `%b %-d`. */
const shortDay = (d: DateParts) => `${month(d).slice(0, 3)} ${d.day}`;

export const en = {
  common: {
    allTab: "All",
    retry: "Retry",
    cancel: "Cancel",
    copy: "Copy",
    copied: "Copied",
  },

  time: {
    justNow: "just now",
    never: "never",
    secondsAgo: (n) => `${n}s ago`,
    minutesAgo: (n) => `${n}m ago`,
    hoursAgo: (n) => `${n}h ago`,
    daysAgo: (n) => `${n}d ago`,
    dayLabel: (d) => `${month(d)} ${d.day}, ${d.year}`,
    spanLabel: (start, end) => {
      if (start.year !== end.year) return `${shortDay(start)}, ${start.year} \u2013 ${shortDay(end)}, ${end.year}`;
      if (start.month !== end.month) return `${shortDay(start)} \u2013 ${shortDay(end)}, ${end.year}`;
      return `${shortDay(start)} \u2013 ${end.day}, ${end.year}`;
    },
    monthLabel: (d) => `${month(d)} ${d.year}`,
    yearLabel: (year) => `${year}`,
    rangeLabel: (start, end) => `${shortDay(start)}, ${start.year} \u2013 ${shortDay(end)}, ${end.year}`,
  },

  floatBall: {
    widgetAria: "Floating status widget",
    toggleAria: "Toggle floating status widget",
  },

  popover: {
    tabUsage: "Usage",
    tabToday: "Today",
    tabWeekToDate: "WTD",
    tabMonthToDate: "MTD",
    tabYearToDate: "YTD",
    tabLast24h: "Last 24h",
    tabLast7d: "Last 7d",
    tabLastMonth: "Last month",
    tabLastYear: "Last year",

    previousPeriodAria: "Previous period",
    currentPeriodAria: "Return to current period",
    nextPeriodAria: "Next period",

    cached: "cached",
    devicesAria: "Devices",
    calendarAria: "Calendar",
    settingsAria: "Settings",

    loadingData: "Loading data...",
    emptyToday: "Clean slate today",
    emptyThisWeek: "Nothing this week yet",
    emptyThisMonth: "Nothing this month yet",
    emptyYet: "No usage yet",
    emptyPastDay: "A quiet day",
    emptyPastPeriod: "No usage data for this period",
    notInstalledTitle: (provider) => `${provider} not installed`,
    installClaudeHint: "Install Claude Code CLI to start tracking usage.",
    installCodexHint: "Install Codex CLI to start tracking usage.",
    installCursorHint: "Install Cursor IDE to start tracking usage.",
    installProviderHint: "Install the provider to start tracking usage.",

    usageWarningTitle: "Usage warning",
    dismissWarningAria: "Dismiss warning",
    refreshFailedTitle: "Refresh failed",
    dismissRefreshErrorAria: "Dismiss refresh error",
  },

  permissions: {
    status: {
      enabled: "Enabled",
      afterWelcome: "After welcome",
      installed: "Installed",
      pendingInstall: "Pending install",
      off: "Off",
      on: "On",
      configured: "Configured",
      bannerOnly: "Banner only",
    },
    usageLogs: {
      title: "Session logs",
      why: "Reads Claude Code and Codex session logs to calculate tokens, cost, models, and local activity. Groups sessions into projects by the git repository they ran in.",
      requestCopy: "Reads files inside your home directory only — TokenMonitor never opens an OS-level permission prompt for these paths.",
    },
    claudeStatusline: {
      title: "Claude statusline",
      why: "Lets TokenMonitor see which Claude Code session is active so it can show live 5h and weekly utilization. The script is plain shell, runs as you, and writes a single JSON line per prompt.",
      requestCopy: "Click \"Install\" to write a small script under TokenMonitor's data directory and add a `statusLine` entry to ~/.claude/settings.json. No Keychain prompt, no network request.",
    },
    claudeOtel: {
      title: "Headless Claude Code",
      why: "Records claude -p runs that write no session log. Claude Code sends each request's model and token counts to TokenMonitor on 127.0.0.1; prompts and account details are not stored.",
      requestCopy: "Turn on in Settings → Integrations. Adds four OpenTelemetry variables to the env of ~/.claude/settings.json (backed up first); turning it off removes them.",
    },
    loginItem: {
      title: "Launch at login",
      why: "Registers TokenMonitor as a login item only when you enable Launch at Login.",
      requestCopy: "TokenMonitor changes this only from the welcome card or Settings toggle.",
    },
    sshConfig: {
      title: "SSH remote devices",
      why: "Reads SSH host config only when remote devices are configured, so remote usage can be shown separately.",
      requestCopy: "No SSH config is read for remote devices until hosts are configured.",
    },
    codexResetWatch: {
      title: "Codex reset watch",
      why: "Reads codex-reset.com's third-party 24h/48h reset forecast, shows its probabilities and source, and adjusts Codex daily recommendations. Unavailable or expired forecasts use the normal plan.",
      requestCopy: "Off until you turn it on in Settings. At most one GET every 10 minutes while the popover is shown; identifies TokenMonitor but sends no account or usage data.",
    },
    updates: {
      title: "Updates",
      why: "Checks for releases and shows update availability inside the app.",
      requestCopy: "The app does not request notification permission for update checks.",
    },
    paths: {
      sessionIndex: "~/.codex/session_index.jsonl (session titles)",
      sessionGit: "<session folder>/.git (project grouping; git is never run)",
      statuslineSettings: "~/.claude/settings.json (statusLine entry)",
      otelSettings: "~/.claude/settings.json (env entries)",
      sshIncludes: "Include files referenced by ~/.ssh/config",
    },
  },

  settings: {
    // General
    displaySizeAuto: "Auto",
    refreshOff: "Off",
    barsOff: "Off",
    dailyCapNone: "None",
    installUpdate: "Install",
    downloadUpdate: "Download",
    clearFailed: "Failed",
    installFailed: "Failed",
    manage: "Manage",
    title: "Settings",
    models: "Models",
    projects: "Projects",

    // Appearance
    appearance: "Appearance",
    language: "Language",
    langAuto: "Auto",
    langZhHans: "中文",
    langEn: "EN",
    theme: "Theme",
    themeLight: "Light",
    themeDark: "Dark",
    themeSystem: "System",
    displaySize: "Display Size",
    brandTheming: "Brand Theming",
    glassEffect: "Glass Effect",

    // Display
    display: "Display",
    defaultProvider: "Default Provider",
    defaultPeriod: "Default Period",
    periodUsage: "Usage",
    periodDayShort: "Day",
    periodWeekShort: "Week",
    periodMonthShort: "Mo",
    periodMode: "Period Mode",
    periodModeToDate: "To date",
    periodModeRolling: "Rolling",
    projectsTooltip: "Breakdown by project and the chart's P (by project) split",
    dailyPlan: "Daily Plan",
    dailyPlanTooltip: "Weekly limits pace against today's planned share instead of elapsed time",
    dailyCap: "Daily Cap",
    dailyCapTooltip: "Most of a weekly limit one day's plan asks for (×0.75 on weekends)",
    currency: "Currency",
    costAlert: "Cost Alert",

    // Visibility
    visibility: "Visibility",
    headerTabs: "Header Tabs",
    headerTabsAria: "Header tabs visibility",
    ofCount: (a, b) => `${a} of ${b}`,
    enableAtLeastOneTab: "Enable at least one tab to see the preview.",
    atLeastOneTabVisible: "At least one tab must stay visible.",
    toggleTabAria: (enabled, title) => `${enabled ? "Hide" : "Show"} ${title} tab`,
    hiddenCount: (n) => `${n} hidden`,
    loadingModelsAria: "Loading models",
    modelsLoadFailed: "Couldn't load models. Collapse and expand to retry.",
    noModelsDiscovered: "No models discovered yet",

    // Remote Devices (SSH / Auto Sync)
    remoteDevices: "Remote Devices",
    syncAll: "Sync All",
    syncing: "Syncing…",
    sshHosts: "SSH Hosts",
    sshHostsAria: "SSH hosts",
    sshHostsDesc: "Sync selected hosts and include their usage.",
    syncAndIncludeAria: (name) => `Sync and include ${name}`,
    testConnection: "Test connection",
    testConnectionAria: (name) => `Test connection to ${name}`,
    testing: "Testing…",
    testPassed: "Test passed",
    testFailed: "Test failed",
    noSshHosts: "No hosts found in ~/.ssh/config",
    autoSync: "Auto Sync",
    autoSyncDevicesAria: "Auto Sync devices",
    autoSyncDesc: "Include synced devices in your usage.",
    loadingDevices: "Loading devices…",
    includeDeviceAria: (name) => `Include ${name} in usage`,
    noAutoSyncDevices: "No Auto Sync devices found",
    savedIncludePreference: "Saved include preference",
    syncedAgo: (relative) => `Synced ${relative}`,
    sshConnectedProgress: (connected, total) => `${connected} of ${total} SSH hosts connected`,
    syncFailedSummary: (hosts, elapsed) => `Failed: ${hosts} (${elapsed}s)`,
    syncFinishedSummary: (elapsed) => `Finished syncing in ${elapsed}s`,
    devicesEnabled: (n) => `${n} ${n === 1 ? "device" : "devices"} enabled`,
    testAll: "Test All",

    // Status Displays (Tray / Float Ball)
    statusDisplays: "Status Displays",
    menuBar: "Menu Bar",
    floatingBall: "Floating Ball",
    bars: "Bars",
    menuBarBars: "Menu Bar Bars",
    floatingBallBars: "Floating Ball Bars",
    showPercentages: "Show Percentages",
    format: "Format",
    showCostOption: "Show Cost",
    precision: "Precision",

    // Integrations
    integrations: "Integrations",
    notConnected: "Not connected",
    officialApiKey: "Official API Key",
    connected: "Connected",
    disconnect: "Disconnect",
    cursorKeyHint: "Preferred path. Create an Admin API key in Cursor Dashboard settings, then paste it here.",
    cursorFindKeyBtn: "click me to find your cursor API key",
    cursorDashboardHint: "In Cursor Dashboard, open Settings → Advanced → Admin API Keys.",
    waitingForCursor: "Waiting for Cursor...",
    openCursorToRefresh: "Open Cursor to refresh token",
    headlessClaudeCode: "Headless Claude Code",
    headlessClaudeHintBefore: "Records ",
    headlessClaudeHintMiddle1: " runs, which write no session log. Turning this on adds four OpenTelemetry variables to the ",
    headlessClaudeHintMiddle2: " of Claude's ",
    headlessClaudeHintAfter: " (backed up first); turning it off removes them. Requests made while TokenMonitor is closed are not recorded.",
    portInUse: (port, detail) => `Port ${port} is in use${detail ? `: ${detail}` : ""}.`,
    scriptsIsolateSettings: "Scripts that isolate settings",
    scriptsIsolateHintBefore: "Runs started with ",
    scriptsIsolateHintMiddle: " ignore ",
    scriptsIsolateHintAfter: ". Pass these variables to their child processes instead:",
    codexResetWatch: "Codex Reset Watch",
    codexResetWatchHint:
      "Uses codex-reset.com's 24h/48h reset forecast to adjust Codex daily recommendations. Checks at most every 10 min while shown; unavailable or expired forecasts use the normal plan. Community estimates, not announcements; no usage or account data is sent.",

    // System
    system: "System",
    launchAtLogin: "Launch at Login",
    showDockIcon: "Show Dock Icon",
    refresh: "Refresh",
    debugLogging: "Debug Logging",
    cache: "Cache",
    importBtn: "Import",
    exportBtn: "Export",
    clearBtn: "Clear",
    clearedDone: "Cleared ✓",
    reloadBtn: "Reload",
    reloadedCount: (n) => `Reloaded ${n}`,
    preparing: "Preparing...",
    chooseFolder: "Choose Folder…",
    chooseFolderTitle: "Choose a destination folder",

    // Updates
    updates: "Updates",
    automaticUpdates: "Automatic Updates",
    currentVersion: "Current Version",
    checking: "Checking…",
    versionAvailable: (v) => `v${v} available`,
    unableToCheck: "Unable to check",
    upToDate: "Up to date",
    notCheckedYet: "Not checked yet",
    channel: "Channel",
    official: "Official",
    lastChecked: "Last Checked",
    checkForUpdates: "Check for updates",
    installVersionLabel: (manual, v) => `${manual ? "Download" : "Install"} v${v}`,
    installingPercent: (percent) => (percent != null ? `Installing ${percent.toFixed(0)}%` : "Installing…"),

    // Privacy & Quit
    privacyAndPermissions: "Privacy & Permissions",
    permissions: "Permissions",
    quitApp: "Quit TokenMonitor",

    exportNothing: "Nothing to export yet",
    exportSaved: (records, sources, file) =>
      `Saved ${records.toLocaleString()} records from ${sources === 1 ? "1 source" : `${sources} sources`} → ${file}`,
    importNothing: "No usage records found in that file",
    importNothingSkipped: (skipped) =>
      `No usable records found · ${skipped.toLocaleString()} line${skipped === 1 ? "" : "s"} skipped`,
    importDone: (seen, added, deduplicated) =>
      `Imported ${seen.toLocaleString()} records · ${added.toLocaleString()} new · ${deduplicated.toLocaleString()} deduplicated`,
    importSkippedSuffix: (skipped) => ` · ${skipped.toLocaleString()} line${skipped === 1 ? "" : "s"} skipped`,
    cursorAuthReadFailed: (error) => `Unable to read Cursor auth status: ${error}`,
    cursorDashboardOpenFailed: (error) => `Unable to open Cursor Dashboard: ${error}`,
    cursorLaunchFailed: (error) => `Unable to launch Cursor: ${error}`,
    autostartFailed: (enable, error) => `Couldn't ${enable ? "enable" : "disable"} Launch at Login (${error}).`,

    // Headless Claude Code (OpenTelemetry) status
    otelUnavailable: "Unavailable",
    otelPortBusy: "Port busy",
    otelConflict: "Conflict",
    otelOff: "Off",
    otelOn: "On",
    otelTurnOn: "Turn on",
    otelTurnOff: "Turn off",
    otelConflictMessage: (key, value) =>
      `${key} is set to "${value}" in Claude's settings.json, so TokenMonitor left it alone. Remove it to record headless runs.`,
  },
} satisfies Messages;
