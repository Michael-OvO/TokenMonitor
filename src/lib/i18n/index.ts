import { derived } from "svelte/store";
import { settings } from "../stores/settings.js";
import { resolveLocale, type Locale } from "./locale.js";

export {
  DEFAULT_LANGUAGE,
  SUPPORTED_LANGUAGES,
  applyLanguage,
  detectSystemLocale,
  formatRelativeTimestamp,
  formatRelativeUnit,
  resolveLocale,
  toBcp47Locale,
  type LanguageSetting,
  type Locale,
} from "./locale.js";

export interface Messages {
  // Common
  all: string;
  auto: string;
  off: string;
  none: string;
  retry: string;
  cancel: string;
  install: string;
  download: string;
  failed: string;
  copy: string;
  copied: string;
  manage: string;
  settings: string;
  models: string;
  projects: string;

  // Appearance
  appearance: string;
  language: string;
  langAuto: string;
  langZh: string;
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
}

const EN: Messages = {
  all: "All",
  auto: "Auto",
  off: "Off",
  none: "None",
  retry: "Retry",
  cancel: "Cancel",
  install: "Install",
  download: "Download",
  failed: "Failed",
  copy: "Copy",
  copied: "Copied",
  manage: "Manage",
  settings: "Settings",
  models: "Models",
  projects: "Projects",

  appearance: "Appearance",
  language: "Language",
  langAuto: "Auto",
  langZh: "中文",
  langEn: "EN",
  theme: "Theme",
  themeLight: "Light",
  themeDark: "Dark",
  themeSystem: "System",
  displaySize: "Display Size",
  brandTheming: "Brand Theming",
  glassEffect: "Glass Effect",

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

  privacyAndPermissions: "Privacy & Permissions",
  permissions: "Permissions",
  quitApp: "Quit TokenMonitor",
};

const ZH: Messages = {
  all: "全部",
  auto: "自动",
  off: "关闭",
  none: "无上限",
  retry: "重试",
  cancel: "取消",
  install: "安装",
  download: "下载",
  failed: "失败",
  copy: "复制",
  copied: "已复制",
  manage: "管理",
  settings: "设置",
  models: "模型",
  projects: "项目",

  appearance: "外观",
  language: "界面语言",
  langAuto: "跟随系统",
  langZh: "中文",
  langEn: "EN",
  theme: "主题",
  themeLight: "浅色",
  themeDark: "深色",
  themeSystem: "跟随系统",
  displaySize: "界面缩放",
  brandTheming: "品牌配色",
  glassEffect: "毛玻璃效果",

  display: "显示",
  defaultProvider: "默认平台",
  defaultPeriod: "默认周期",
  periodUsage: "限额",
  periodDayShort: "日",
  periodWeekShort: "周",
  periodMonthShort: "月",
  periodMode: "周期模式",
  periodModeToDate: "自然周期",
  periodModeRolling: "滚动窗口",
  projectsTooltip: "按项目展示明细以及图表中的按项目分组（P）",
  dailyPlan: "每日配额计划",
  dailyPlanTooltip: "周限额进度按今日建议额度对比，而非按已过时间对比",
  dailyCap: "单日占比上限",
  dailyCapTooltip: "单日计划最多占周限额的比例（周末按 ×0.75 计算）",
  currency: "计价货币",
  costAlert: "花销告警",

  visibility: "显示项管理",
  headerTabs: "顶部平台标签",
  headerTabsAria: "顶部平台标签显示控制",
  ofCount: (a, b) => `已开 ${a}/${b}`,
  enableAtLeastOneTab: "请至少启用一个平台标签以查看预览。",
  atLeastOneTabVisible: "至少需保留一个可见标签。",
  toggleTabAria: (enabled, title) => `${enabled ? "隐藏" : "显示"} ${title} 标签`,
  hiddenCount: (n) => `已隐藏 ${n} 个`,
  loadingModelsAria: "正在加载模型列表",
  modelsLoadFailed: "加载模型列表失败，请折叠后重新展开重试。",
  noModelsDiscovered: "暂未发现模型使用记录",

  remoteDevices: "远程设备",
  syncAll: "全部同步",
  syncing: "同步中…",
  sshHosts: "SSH 主机",
  sshHostsAria: "SSH 主机列表",
  sshHostsDesc: "同步所选远程主机并将其用量纳入统计。",
  syncAndIncludeAria: (name) => `同步并将 ${name} 纳入统计`,
  testConnection: "测试连接",
  testConnectionAria: (name) => `测试连接 ${name}`,
  testing: "测试中…",
  testPassed: "连接成功",
  testFailed: "连接失败",
  noSshHosts: "~/.ssh/config 中未发现主机",
  autoSync: "自动同步目录",
  autoSyncDevicesAria: "自动同步设备列表",
  autoSyncDesc: "将自动同步的设备纳入统计。",
  loadingDevices: "正在加载设备…",
  includeDeviceAria: (name) => `将 ${name} 纳入统计`,
  noAutoSyncDevices: "未发现自动同步设备",
  savedIncludePreference: "已保存统计偏好",
  syncedAgo: (relative) => `已同步 · ${relative}`,
  sshConnectedProgress: (connected, total) => `已连接 ${connected}/${total} 台 SSH 主机`,
  syncFailedSummary: (hosts, elapsed) => `同步失败：${hosts}（${elapsed}秒）`,
  syncFinishedSummary: (elapsed) => `同步完成，耗时 ${elapsed} 秒`,
  devicesEnabled: (n) => `已启用 ${n} 台设备`,
  testAll: "全部测试",

  statusDisplays: "状态栏与悬浮球",
  menuBar: "状态栏",
  floatingBall: "桌面悬浮球",
  bars: "进度条",
  menuBarBars: "状态栏进度条",
  floatingBallBars: "悬浮球进度条",
  showPercentages: "显示百分比",
  format: "显示格式",
  showCostOption: "显示花销",
  precision: "小数精度",

  integrations: "平台集成",
  notConnected: "未连接",
  officialApiKey: "官方 API 密钥",
  connected: "已连接",
  disconnect: "断开连接",
  cursorKeyHint: "推荐方式：在 Cursor 控制台创建 Admin API 密钥并粘贴到此处。",
  cursorFindKeyBtn: "打开 Cursor 控制台获取密钥",
  cursorDashboardHint: "在 Cursor 控制台进入 Settings → Advanced → Admin API Keys。",
  waitingForCursor: "等待 Cursor 启动…",
  openCursorToRefresh: "打开 Cursor 刷新令牌",
  headlessClaudeCode: "无头模式 Claude Code",
  headlessClaudeHintBefore: "用于记录 ",
  headlessClaudeHintMiddle1: " 的无会话日志调用。开启后会在 Claude 的 ",
  headlessClaudeHintMiddle2: "（先自动备份）的 ",
  headlessClaudeHintAfter: " 中写入 4 个 OpenTelemetry 变量；关闭时会移除。TokenMonitor 未运行期间的调用不会被记录。",
  portInUse: (port, detail) => `端口 ${port} 已被占用${detail ? `：${detail}` : ""}。`,
  scriptsIsolateSettings: "隔离配置的脚本用法",
  scriptsIsolateHintBefore: "使用 ",
  scriptsIsolateHintMiddle: " 启动的命令会忽略 ",
  scriptsIsolateHintAfter: "，请改为向子进程传入以下环境变量：",
  codexResetWatch: "Codex 重置预测",
  codexResetWatchHint:
    "参考 codex-reset.com 的 24h/48h 重置概率调整 Codex 每日建议用量（显示时最多每 10 分钟检查一次，预测不可用或过期时回退至默认计划；仅社区估算，不上传任何用量或账号数据）。",

  system: "系统",
  launchAtLogin: "开机自启动",
  showDockIcon: "显示程序坞图标",
  refresh: "刷新频率",
  debugLogging: "调试日志",
  cache: "缓存与导入导出",
  importBtn: "导入",
  exportBtn: "导出",
  clearBtn: "清空",
  clearedDone: "已清空 ✓",
  reloadBtn: "重载",
  reloadedCount: (n) => `已重载 ${n}`,
  preparing: "准备中…",
  chooseFolder: "选择文件夹…",
  chooseFolderTitle: "选择自动同步目标文件夹",

  updates: "版本更新",
  automaticUpdates: "自动检查更新",
  currentVersion: "当前版本",
  checking: "检查中…",
  versionAvailable: (v) => `可更新至 v${v}`,
  unableToCheck: "检查失败",
  upToDate: "已是最新",
  notCheckedYet: "尚未检查",
  channel: "更新通道",
  official: "官方主线",
  lastChecked: "上次检查",
  checkForUpdates: "立即检查更新",
  installVersionLabel: (manual, v) => `${manual ? "下载" : "安装"} v${v}`,
  installingPercent: (percent) => (percent != null ? `正在安装 ${percent.toFixed(0)}%` : "正在安装…"),

  privacyAndPermissions: "隐私与权限",
  permissions: "权限明细",
  quitApp: "退出 TokenMonitor",
};

export const locale = derived<typeof settings, Locale>(settings, ($s) =>
  resolveLocale($s.language),
);

export const tr = derived<typeof locale, Messages>(locale, ($loc) =>
  $loc === "zh" ? ZH : EN,
);

export function getMessages(loc: Locale): Messages {
  return loc === "zh" ? ZH : EN;
}
