import type { Messages } from "./messages.js";

/** "3d 4h", "5h", "7 day", "5hr" inside a window name, worded in Chinese. */
function zhDurations(text: string): string {
  return text
    .replace(/(\d+)\s*(?:hr|hour|h)\b/g, "$1小时")
    .replace(/(\d+)\s*(?:day|d)\b/g, "$1天")
    .replace(/(\d+)\s*(?:min|m)\b/g, "$1分钟")
    .replace(/(\d+)\s*(?:wk|week|w)\b/g, "$1周")
    .replace(/(小时|天|分钟|周)\s+(?=\d)/g, "$1");
}

/** Rust names limit windows in English; keep model names, word the rest. */
function zhWindowLabel(label: string): string {
  if (/^Session \(5\s*hr\)$/i.test(label)) return "5小时会话";
  if (label === "Usage") return "用量";
  if (label === "Weekly OAuth Apps") return "OAuth 应用额度";
  const api = /^API \((.+) included\)$/.exec(label);
  if (api) return `API（含 ${api[1]}）`;
  // The weekly window is the plan's overall allowance: "总额度", not "每周".
  if (/^Weekly(?: limit)?(?: \(7\s*day\))?$/i.test(label)) return "总额度";
  // A model's own weekly window ("Weekly Fable", "Weekly · Opus"): "Fable 额度".
  const model = /^Weekly\s*(?:·\s*)?(.+)$/.exec(label);
  if (model && !model[1].startsWith("(")) return `${model[1]} 额度`;
  // `claude -p /usage` windows without a known name: "Seven Day Sonnet 4 5".
  const sevenDay = /^Seven Day (?!Overage Included$)(.+)$/.exec(label);
  if (sevenDay) return `${sevenDay[1]} 额度`;
  return zhDurations(
    label
      .replace(/\bFive Hour Limit\b/gi, "5小时限额")
      .replace(/\bWeekly limit\b/gi, "总额度")
      .replace(/\bWeekly\b/g, "总额度")
      .replace(/\bDaily\b/g, "每日")
      .replace(/\bSession\b/g, "会话")
      .replace(/\bBonus Pool\b/g, "奖励额度")
      .replace(/\bBonus\b/g, "奖励")
      .replace(/\bFirst-party models\b/g, "自家模型")
      .replace(/\bPrimary\b/g, "主额度")
      .replace(/\bSecondary\b/g, "次额度")
      .replace(/\s*limit\b/gi, "限额"),
  )
    .replace(/\s*\(([^)]*)\)/g, "（$1）");
}

/** Budget unit after "$X / ". */
function zhUnit(unit: string): string {
  if (unit === "wk") return "周";
  if (unit === "mo") return "月";
  if (unit === "day") return "天";
  if (unit === "hr") return "小时";
  return zhDurations(unit);
}

/** Chart bucket times: "15时", "12月1日", "12月". */
function zhBucketLabel(label: string, sortKey: string | undefined): string {
  // Device buckets carry the device name in both fields.
  if (!sortKey || sortKey === label) return label;
  const hour = /^(?:\d{4}-\d{2}-\d{2}T)?(\d{2})(?::|$)/.exec(sortKey);
  if (hour) return `${Number(hour[1])}时`;
  const date = /^\d{4}-(\d{2})(?:-(\d{2}))?$/.exec(sortKey);
  if (!date) return label;
  return `${Number(date[1])}月${date[2] ? `${Number(date[2])}日` : ""}`;
}

/** Forecast confidence as codex-reset.com words it. */
function zhConfidence(value: string): string {
  return { low: "低", medium: "中", high: "高" }[value.toLowerCase()] ?? value;
}

export const zhHans = {
  common: {
    allTab: "全部",
    retry: "重试",
    cancel: "取消",
    copy: "复制",
    copied: "已复制",
    free: "免费",
  },

  time: {
    justNow: "刚刚",
    never: "从未",
    secondsAgo: (n) => `${n}秒前`,
    minutesAgo: (n) => `${n}分钟前`,
    hoursAgo: (n) => `${n}小时前`,
    daysAgo: (n) => `${n}天前`,
    dayLabel: (d) => `${d.year}年${d.month}月${d.day}日`,
    spanLabel: (start, end) => {
      const from = `${start.year}年${start.month}月${start.day}日`;
      if (start.year !== end.year) return `${from} \u2013 ${end.year}年${end.month}月${end.day}日`;
      if (start.month !== end.month) return `${from} \u2013 ${end.month}月${end.day}日`;
      return `${from} \u2013 ${end.day}日`;
    },
    monthLabel: (d) => `${d.year}年${d.month}月`,
    yearLabel: (year) => `${year}年`,
    rangeLabel: (start, end) =>
      `${start.year}年${start.month}月${start.day}日 \u2013 ${end.year}年${end.month}月${end.day}日`,

    units: { w: "周", d: "天", h: "小时", m: "分钟" },
    joinUnits: (parts) => parts.join(""),
    resetsIn: (d) => `${d}后重置`,
    resetting: "正在重置…",
    retryIn: (d) => `${d}后重试`,
    retrying: "正在重试…",
    intlLocale: "zh-CN",
  },

  floatBall: {
    widgetAria: "悬浮状态组件",
    toggleAria: "展开或收起悬浮状态组件",
  },

  popover: {
    tabUsage: "限额",
    tabToday: "今日",
    tabWeekToDate: "本周至今",
    tabMonthToDate: "本月至今",
    tabYearToDate: "今年至今",
    tabLast24h: "近24小时",
    tabLast7d: "近7天",
    tabLastMonth: "近1个月",
    tabLastYear: "近1年",

    previousPeriodAria: "上一周期",
    currentPeriodAria: "回到当前周期",
    nextPeriodAria: "下一周期",

    cached: "已缓存",
    devicesAria: "设备",
    calendarAria: "日历",
    settingsAria: "设置",

    loadingData: "正在加载数据…",
    emptyToday: "今天还没有用量",
    emptyThisWeek: "本周还没有用量",
    emptyThisMonth: "本月还没有用量",
    emptyYet: "还没有用量",
    emptyPastDay: "这一天没有用量",
    emptyPastPeriod: "这段时间没有用量数据",
    notInstalledTitle: (provider) => `${provider} 未安装`,
    installClaudeHint: "安装 Claude Code CLI 后开始统计用量。",
    installCodexHint: "安装 Codex CLI 后开始统计用量。",
    installCursorHint: "安装 Cursor IDE 后开始统计用量。",
    installProviderHint: "安装该提供方后开始统计用量。",

    usageWarningTitle: "用量警告",
    dismissWarningAria: "关闭警告",
    refreshFailedTitle: "刷新失败",
    refreshFailedText: "无法刷新用量，正在显示上次的数据。",
    dismissRefreshErrorAria: "关闭刷新失败提示",
  },

  permissions: {
    status: {
      enabled: "已启用",
      afterWelcome: "欢迎页后启用",
      installed: "已安装",
      pendingInstall: "待安装",
      off: "已关闭",
      on: "已开启",
      configured: "已配置",
      bannerOnly: "仅横幅提示",
    },
    usageLogs: {
      title: "会话日志",
      why: "读取 Claude Code 和 Codex 的会话日志，计算 Token、费用、模型和本机活动；并按会话所在的 git 仓库把会话归入项目。",
      requestCopy: "只读取主目录内的文件；TokenMonitor 不会为这些路径弹出系统权限提示。",
    },
    claudeStatusline: {
      title: "Claude 状态栏",
      why: "让 TokenMonitor 知道当前活跃的是哪个 Claude Code 会话，从而显示5小时限额和总额度的实时用量。脚本是普通 shell 脚本，以你的身份运行，每次提示只写入一行 JSON。",
      requestCopy: "安装时会在 TokenMonitor 的数据目录下写入一个小脚本，并在 ~/.claude/settings.json 中添加 `statusLine` 项。不会弹出钥匙串提示，也不会发起网络请求。",
    },
    claudeOtel: {
      title: "无头 Claude Code",
      why: "记录不写会话日志的 claude -p 运行。Claude Code 会把每次请求的模型和 Token 数发给 127.0.0.1 上的 TokenMonitor；不保存提示词和账号信息。",
      requestCopy: "在“设置 → 集成”中开启。开启后会向 ~/.claude/settings.json 的 env 写入四个 OpenTelemetry 变量（修改前先备份）；关闭时删除这些变量。",
    },
    loginItem: {
      title: "登录时启动",
      why: "只有在你开启“登录时启动”后，才把 TokenMonitor 注册为登录项。",
      requestCopy: "TokenMonitor 只会通过欢迎卡片或设置里的开关修改此项。",
    },
    sshConfig: {
      title: "SSH 远程设备",
      why: "只有在配置了远程设备时才读取 SSH 主机配置，以便单独显示远程用量。",
      requestCopy: "配置主机之前，不会为远程设备读取任何 SSH 配置。",
    },
    announcedResets: {
      title: "重置公告",
      why: "从 claude-reset.com 和 gemini-resets.com 两个第三方网站读取 Anthropic 或 Google 最近一次公布的提前重置，显示在对应限额上方，并附该网站估计的再次重置概率和来源链接。有新的重置时撒花通告一次；开启 Codex 重置预测后，Codex 的重置也会通告。",
      requestCopy: "默认关闭，需在设置中开启。仅在弹窗显示期间请求，每个网站最多每10分钟发起一次 GET 请求；请求会标明来自 TokenMonitor，但不发送任何账号或用量数据。",
    },
    codexResetWatch: {
      title: "Codex 重置预测",
      why: "读取 codex-reset.com 提供的第三方24小时/48小时重置预测，显示其概率和来源，并据此调整 Codex 每日建议用量。预测不可用或过期时使用常规计划。",
      requestCopy: "默认关闭，需在设置中开启。弹窗显示期间（开启 托盘圆点 后则始终）最多每10分钟发起一次 GET 请求；请求会标明来自 TokenMonitor，但不发送任何账号或用量数据。",
    },
    updates: {
      title: "版本更新",
      why: "检查新版本，并在应用内显示是否有可用更新。",
      requestCopy: "检查更新时不会申请通知权限。",
    },
    paths: {
      sessionIndex: "~/.codex/session_index.jsonl（会话标题）",
      sessionGit: "<session folder>/.git（用于项目分组；不会运行 git）",
      statuslineSettings: "~/.claude/settings.json（statusLine 项）",
      otelSettings: "~/.claude/settings.json（env 项）",
      sshIncludes: "~/.ssh/config 中 Include 引用的文件",
    },
  },

  settings: {
    // General
    displaySizeAuto: "自动",
    refreshOff: "关闭",
    barsOff: "关闭",
    dailyCapNone: "不限",
    installUpdate: "安装",
    downloadUpdate: "下载",
    clearFailed: "失败",
    installFailed: "失败",
    manage: "管理",
    title: "设置",
    models: "模型",
    projects: "项目",

    // Appearance
    appearance: "外观",
    language: "界面语言",
    langAuto: "跟随系统",
    langZhHans: "中文",
    langEn: "EN",
    theme: "主题",
    themeLight: "浅色",
    themeDark: "深色",
    themeSystem: "跟随系统",
    displaySize: "显示大小",
    brandTheming: "品牌配色",
    glassEffect: "玻璃效果",
    cardDetails: "卡片详情",
    shrinkImmediately: "立即缩小窗口",

    // Display
    display: "显示",
    defaultProvider: "默认提供方",
    defaultPeriod: "默认周期",
    periodUsage: "限额",
    periodDayShort: "日",
    periodWeekShort: "周",
    periodMonthShort: "月",
    periodMode: "周期模式",
    periodModeToDate: "至今",
    periodModeRolling: "滚动窗口",
    projectsTooltip: "按项目展示明细以及图表中的按项目分组（P）",
    dailyPlan: "每日计划",
    dailyPlanTooltip: "总额度按今天的计划份额计速，而不是按已过去的时间",
    dailyCap: "每日上限",
    dailyCapTooltip: "一天的计划最多占总额度的比例（周末 ×0.75）",
    currency: "显示货币",
    costAlert: "费用提醒",

    // Visibility
    visibility: "显示内容",
    headerTabs: "页眉标签",
    headerTabsAria: "页眉标签显示控制",
    ofCount: (a, b) => `${a}/${b}`,
    enableAtLeastOneTab: "请至少启用一个标签以查看预览。",
    atLeastOneTabVisible: "至少需保留一个可见标签。",
    toggleTabAria: (enabled, title) => `${enabled ? "隐藏" : "显示"} ${title} 标签`,
    hiddenCount: (n) => `已隐藏 ${n} 个`,
    loadingModelsAria: "正在加载模型列表",
    modelsLoadFailed: "加载模型列表失败，请折叠后重新展开重试。",
    noModelsDiscovered: "暂未发现模型使用记录",

    // Remote Devices (SSH / Auto Sync)
    remoteDevices: "远程设备",
    syncAll: "全部同步",
    syncing: "正在同步…",
    sshHosts: "SSH 主机",
    sshHostsAria: "SSH 主机列表",
    sshHostsDesc: "同步所选远程主机并将其用量纳入统计。",
    syncAndIncludeAria: (name) => `同步并将 ${name} 纳入统计`,
    testConnection: "测试连接",
    testConnectionAria: (name) => `测试与 ${name} 的连接`,
    testing: "测试中…",
    testPassed: "连接成功",
    testFailed: "连接失败",
    noSshHosts: "~/.ssh/config 中未发现主机",
    autoSync: "自动同步",
    autoSyncDevicesAria: "自动同步设备列表",
    autoSyncDesc: "将自动同步的设备纳入统计。",
    loadingDevices: "正在加载设备…",
    includeDeviceAria: (name) => `将 ${name} 纳入统计`,
    noAutoSyncDevices: "未发现自动同步设备",
    savedIncludePreference: "仅保存了计入设置",
    syncedAgo: (relative) => `${relative}同步`,
    sshConnectedProgress: (connected, total) => `已连接 ${connected}/${total} 台 SSH 主机`,
    syncFailedSummary: (hosts, elapsed) => `同步失败：${hosts}（${elapsed}秒）`,
    syncFinishedSummary: (elapsed) => `同步完成，耗时${elapsed}秒`,
    devicesEnabled: (n) => `已启用 ${n} 台设备`,
    testAll: "全部测试",

    // Status Displays (Tray / Float Ball)
    statusDisplays: "托盘与悬浮球",
    menuBar: "菜单栏",
    floatingBall: "悬浮球",
    bars: "限额条",
    menuBarBars: "菜单栏限额条",
    floatingBallBars: "悬浮球限额条",
    showPercentages: "显示百分比",
    format: "显示格式",
    showCostOption: "显示费用",
    showIconOption: "显示图标",
    precision: "小数精度",

    // Integrations
    integrations: "集成",
    notConnected: "未连接",
    officialApiKey: "官方 API 密钥",
    connected: "已连接",
    disconnect: "断开连接",
    cursorKeyHint: "推荐方式：在 Cursor 控制台创建 Admin API 密钥并粘贴到此处。",
    cursorFindKeyBtn: "打开 Cursor 控制台获取密钥",
    cursorDashboardHint: "在 Cursor 控制台进入 Settings → Advanced → Admin API Keys。",
    waitingForCursor: "等待 Cursor 启动…",
    openCursorToRefresh: "打开 Cursor 刷新令牌",
    claudeDirs: "Claude 目录",
    claudeDirsHint:
      "除 CLAUDE_CONFIG_DIR 或默认目录外，还要统计的 Claude Code 配置目录，例如第二个账号的。添加后会一次性补入它过去的用量；移除目录时，已补入的用量会保留。5小时视图会在主账号限额下方显示其他账号的限额。",
    claudeDirAdd: "添加目录",
    claudeDirAlias: "名称（可选）",
    claudeDirAliasAria: (path) => `${path} 的名称`,
    claudeDirRemove: "移除",
    claudeDirRemoveAria: (path) => `移除 ${path}`,
    headlessClaudeCode: "无头 Claude Code",
    headlessClaudeHintBefore: "记录 ",
    headlessClaudeHintMiddle1: " 运行（这类运行不写会话日志）。开启后会向 Claude 配置中的 ",
    headlessClaudeHintMiddle2: " 写入四个 OpenTelemetry 变量，该字段位于 ",
    headlessClaudeHintAfter: "（修改前先备份）；关闭时删除这些变量。TokenMonitor 未运行期间的请求不会被记录。",
    portInUse: (port, detail) => `端口 ${port} 已被占用${detail ? `：${detail}` : ""}。`,
    scriptsIsolateSettings: "隔离设置的脚本",
    scriptsIsolateHintBefore: "使用 ",
    scriptsIsolateHintMiddle: " 启动的命令会忽略 ",
    scriptsIsolateHintAfter: "，请改为向子进程传入以下环境变量：",
    announcedResets: "重置公告",
    announcedResetsHint:
      "在 Claude 和 Gemini 限额上方显示 Anthropic 或 Google 最近一次公布的提前重置，保留7天，需领取的则显示到领取截止，并显示7天内再次重置的概率；有新的重置时撒花通告一次（开启 Codex 重置预测后也包括 Codex）。数据来自 claude-reset.com 和 gemini-resets.com，显示时最多每10分钟检查一次；不上传任何用量或账号数据。",
    codexResetWatch: "Codex 重置预测",
    codexResetWatchHint:
      "参考 codex-reset.com 的24小时/48小时重置预测调整 Codex 每日建议用量（显示时最多每10分钟检查一次，预测不可用或过期时回退至常规计划；仅社区估算，不上传任何用量或账号数据）。",
    codexResetDot: "托盘圆点",
    codexResetDotHint:
      "48小时内重置概率达到50%时，托盘图标显示红点；看过预测后变灰；检测到重置或概率低于40%后消失。弹窗关闭时也会检查预测。",

    // System
    system: "系统",
    launchAtLogin: "登录时启动",
    showDockIcon: "显示程序坞图标",
    refresh: "刷新间隔",
    debugLogging: "调试日志",
    cache: "缓存",
    importBtn: "导入",
    exportBtn: "导出",
    clearBtn: "清空",
    clearedDone: "已清空 ✓",
    reloadBtn: "预热",
    reloadedCount: (n) => `已预热 ${n} 项`,
    preparing: "准备中…",
    chooseFolder: "选择文件夹…",
    chooseFolderTitle: "选择同步文件夹",

    // Updates
    updates: "版本更新",
    automaticUpdates: "自动检查更新",
    currentVersion: "当前版本",
    checking: "检查中…",
    versionAvailable: (v) => `可更新至 v${v}`,
    unableToCheck: "检查失败",
    upToDate: "已是最新",
    notCheckedYet: "尚未检查",
    channel: "更新通道",
    channelKeyPrompt: (channel) =>
      `${channel} 用自己的密钥签名更新。只有当该 fork 所有者公布的 updater-pubkey.txt 的 SHA-256（shasum -a 256 updater-pubkey.txt）与下面一致时，才信任此密钥：`,
    channelKeyTrust: "信任此密钥",
    channelKeyLabel: "签名密钥（SHA-256）",
    channelKeyForget: "忘记此密钥",
    channelKeyUnavailable: (channel) => `${channel} 没有发布签名密钥，无法验证它的更新。`,
    official: "官方",
    lastChecked: "上次检查",
    checkForUpdates: "立即检查更新",
    installVersionLabel: (manual, v) => `${manual ? "下载" : "安装"} v${v}`,
    updateSkipped: "已跳过",
    unskipUpdate: "取消跳过",
    installingPercent: (percent) => (percent != null ? `正在安装 ${percent.toFixed(0)}%` : "正在安装…"),

    // Privacy & Quit
    privacyAndPermissions: "隐私与权限",
    permissions: "权限明细",
    quitApp: "退出 TokenMonitor",

    exportNothing: "暂无可导出的数据",
    exportSaved: (records, sources, file) =>
      `已从 ${sources} 个来源保存 ${records.toLocaleString()} 条记录 → ${file}`,
    importNothing: "该文件中没有用量记录",
    importNothingSkipped: (skipped) => `未找到可用记录 · 已跳过 ${skipped.toLocaleString()} 行`,
    importDone: (seen, added, deduplicated) =>
      `已导入 ${seen.toLocaleString()} 条记录 · 新增 ${added.toLocaleString()} 条 · 去重 ${deduplicated.toLocaleString()} 条`,
    importSkippedSuffix: (skipped) => ` · 已跳过 ${skipped.toLocaleString()} 行`,
    cursorAuthReadFailed: (error) => `无法读取 Cursor 登录状态：${error}`,
    cursorDashboardOpenFailed: (error) => `无法打开 Cursor 控制台：${error}`,
    cursorLaunchFailed: (error) => `无法启动 Cursor：${error}`,
    autostartFailed: (enable, error) => `无法${enable ? "开启" : "关闭"}“登录时启动”（${error}）。`,

    // Headless Claude Code (OpenTelemetry) status
    otelUnavailable: "不可用",
    otelPortBusy: "端口被占用",
    otelConflict: "配置冲突",
    otelOff: "已关闭",
    otelOn: "已开启",
    otelTurnOn: "开启记录",
    otelTurnOff: "关闭记录",
    otelConflictMessage: (key, value) =>
      `Claude 的 settings.json 中已将 ${key} 设为 "${value}"，TokenMonitor 未覆盖它。如需记录无头运行请先移除该项。`,
  },

  metrics: {
    cost: "费用",
    overBudget: "超出预算",
    tokens: "Token",
    files: (_n) => "个文件",
    models: (_n) => "个模型",
    perMillion: "每百万",
    projected: "预计",
    perHour: "/小时",
    cache: "缓存",
    burnRateTitle: "当前消耗速度",
    projectedTitle: "按当前速度，这个5小时窗口的预计费用",
    modelsTitle: "本时段用过的模型",
    perMillionTitle: "每百万 Token 的平均费用",
    linesAddedTitle: (n) => `新增行数：${n}`,
    linesRemovedTitle: (n) => `删除行数：${n}`,
    filesTouchedTitle: (n) => `改动文件数：${n}`,
    inputTokensTitle: (n) => `输入 Token：${n}`,
    outputTokensTitle: (n) => `输出 Token：${n}`,
    cacheTokensTitle: (n) => `缓存读写：${n}`,
    fileEdits: "文件编辑",
    fileEditsNote: "新增 + 删除行数占比",
    fileEditsTitle: "按文件类型分组的文件编辑。其他包括数据文件和无法识别的文件。不会从编辑推断会话目的或 Token 用途。",
    per100Lines: "/100行",
    code: "代码",
    docs: "文档",
    config: "配置",
    other: "其他",
    scopeLabel: (edit, total, share) => `来自 ${total} 个会话中的 ${edit} 个，占费用 ${share}`,
    scopeTitle: "有文件编辑的会话。其费用包含这些会话中的全部工作。",
    compositionAria: (shares, scope) => `文件编辑，新增和删除行数占比：${shares}${scope ? `，${scope}` : ""}`,
    noEditsAria: "没有文件编辑记录",
  },

  breakdown: {
    title: "明细",
    agents: "代理",
    main: "主代理",
    subagents: "子代理",
    mainShort: "主",
    subShort: "子",
    tokensIn: (n) => `输入 ${n}`,
    tokensOut: (n) => `输出 ${n}`,
    tokensCache: (n) => `缓存 ${n}`,
    projects: "项目",
    noProject: "无项目",
    noWorkingDirectory: "没有工作目录的会话",
    untitledSession: (id) => `未命名 · ${id}`,
    sessionTokens: (n) => `${n} Token`,
    subagentShare: (pct) => `子代理占 ${pct}%`,
    smallerSessions: (n) => `另有 ${n} 个较小的会话`,
    moreProjects: (n) => `另有 ${n} 个项目`,
    profiles: "账号",
    defaultProfile: "默认",
    models: "模型",
    devices: "设备",
    thisDevice: "本机",
    moreDevices: (n) => `另有 ${n} 台 →`,
  },

  chart: {
    aria: "用量图表",
    title: (byTokens, noun) => `${byTokens ? "Token" : "费用"} · 按${noun}`,
    nounModel: "模型",
    nounDevice: "设备",
    nounProject: "项目",
    showCost: "显示费用",
    showTokens: "显示 Token",
    byModel: "按模型",
    byDevice: "按设备",
    byProject: "按项目",
    showBar: "显示柱状图",
    showLine: "显示折线图",
    showPie: "显示饼图",
    total: "合计",
    showTotalLine: "显示合计线",
    hideTotalLine: "隐藏合计线",
    noData: "暂无数据",
    otherProjects: "其他项目",
    bucketLabel: (label, sortKey) => zhBucketLabel(label, sortKey),
    shareAria: (byTokens, noun) => `按${noun}的${byTokens ? " Token " : "费用"}占比`,
  },

  calendar: {
    title: "日历",
    monthTitle: (year, m) => `${year}年${m}月`,
    weekdays: { mon: "一", tue: "二", wed: "三", thu: "四", fri: "五", sat: "六", sun: "日" },
    mixedSources: "用量来源混合",
    legacyCalculation: "正在使用旧版用量计算",
    dismissWarningAria: "关闭警告",
    monthlyUsage: "本月用量",
    remaining: (amount) => `剩余 ${amount}`,
    loadFailed: "无法加载本月用量。",
  },

  devices: {
    title: "设备",
    loadingAria: "正在加载设备",
    loadFailed: "无法加载设备",
    dataLoadFailed: "无法加载数据",
    synced: (ago) => `${ago}同步`,
    noData: "暂无设备数据",
    noDataHint: "在设置中配置 SSH 主机后，可查看远程设备的费用。",
    settings: "设置",
    syncing: "正在同步…",
    syncAll: "全部同步",
    status: { online: "在线", offline: "离线", syncing: "正在同步", error: "出错", unknown: "未知" },
  },

  update: {
    failed: "更新失败",
    installing: (v) => `正在安装 v${v}`,
    available: (v) => `v${v} 可更新`,
    download: "下载",
    install: "安装",
    skip: "跳过",
    skipConfirm: (v) => `跳过 v${v}？之后仍可在设置中安装。`,
    dismissAria: "关闭",
  },

  setup: {
    title: "没有找到用量数据",
    text: "使用 Claude Code 或 Codex CLI 后即可开始记录 Token 用量。",
  },

  rateLimits: {
    windowLabel: (label) => zhWindowLabel(label),
    percentUsed: (pct) => `已用 ${pct}%`,
    budgetUnit: (unit) => zhUnit(unit),
    statuslineAttention: "状态栏需要处理",
    statuslineBody: "重新安装状态栏以恢复实时更新。",
    reinstalling: "正在重新安装…",
    reinstallStatusline: "重新安装状态栏",
    offTitle: "实时限额已关闭",
    offBody: "开启后可查看实时限额百分比。",
    offBodyLocal: "TokenMonitor 在本机向 Claude Code 读取，不弹窗，也不额外调用 API。",
    enable: "开启限额",
    unavailable: "限额暂不可用",
    unableToLoadData: "暂时无法加载限额数据。",
    unableToLoad: "暂时无法加载限额。",
    rateLimited: "请求过于频繁",
    noCurrentUsage: "当前没有用量",
    noData: "没有限额数据",
    idleIntegration: "正在记录用量，但这个来源还没有返回限额信息。",
    idleDefault: "这个提供方没有返回进行中的限额窗口。",
    idle: {
      claude: "这个提供方没有返回进行中的限额窗口。",
      codex: "正在记录用量，但这个 Codex 会话还没有返回限额信息。",
      cursor: "没有 Cursor 用量数据。请确认本机的 Cursor IDE 已登录。",
      kimi: "没有 Kimi 限额数据。请确认本机的 Kimi Code CLI 已登录。",
      gemini: "没有 Gemini 配额数据。请用 Google 账号登录 Gemini CLI，或保持 Antigravity 运行。",
    },
    estimateTitle: "没有实时读数。每条限额按上一次真实读数加上此后的费用估算，费用按 TokenMonitor 为每个模型学到的预算折算。",
    estimatedFromSpend: "按已记录的费用估算",
    estimateSignedOut: "估算值：Claude Code 已退出登录",
    estimateNoReading: "估算值：没有实时读数",
    signIn: "登录",
    signInToClaude: "登录 Claude Code",
    waitingForBrowser: "等待浏览器…",
    signInTitle: "在浏览器中打开 Claude Code 的登录页，与运行 `claude auth login` 相同；只在桌面应用中使用 Claude Code 时也可用。",
    resetAnnounced: (at) => ["已重置", at],
    resetToClaim: (by) => ["重置待领取", `截止 ${by}`],
    resetAgain: (days, percent) => `${days}天内再重置 ${percent}%`,
    resetOdds: (days, percent) => ["重置概率", `${days}天 ${percent}%`],
    resetOddsTitle: (tracker, days, percent) => `${tracker} 估计${days}天内宣布提前重置的概率为 ${percent}%。这是估计，不是官方公告；每日建议不参考它。`,
    announcedResetTitle: (tracker) => `厂商最近一次公布的提前重置，由第三方网站 ${tracker} 整理，不一定适用于所有套餐。`,
    newReset: (provider) => `${provider} 限额已重置`,
    newResetToClaim: (provider) => `${provider} 有一次重置待领取`,
    newResetClaimBy: (by) => `领取截止 ${by}`,
    newResetDismiss: "关闭",
    resetForecast: (p24, p48) => ["重置概率", `24小时 ${p24}%`, `48小时 ${p48}%`],
    resetForecastTitle: (p24, p48, observed, confidence) =>
      `社区重置预测：自 ${observed} 起24小时内 ${p24}%，48小时内 ${p48}%。可信度：${zhConfidence(confidence)}。这是估计，不是官方公告。每日建议会参考这项预测；预测不可用或已过期时按常规计划。`,
    today: "今日",
    ofTarget: (target) => ` / ${target}%`,
    planTitle: (target, used) => `今日建议用量：此限额的 ${target}。今日已用：${used}。`,
    onPace: "节奏正常",
    under: (n) => `低于节奏 ${n}%`,
    over: (n) => `超出节奏 ${n}%`,
    limitIn: (d) => `约${d}后用尽`,
    stale: (label) => `${label}（可能已过期）`,
    awaitingRefresh: "等待刷新",
    includedInPlan: "已包含在套餐中",
    roughBudget: "按 API 价格折算的套餐预算（记录更多用量后会更准确）",
    unlimitedCredits: "额度不限",
    credits: (amount) => `额度 ${amount}`,
    creditsAvailable: "有可用额度",
    noCredits: "没有额度",
    untrackedLabel: (pct) => `此窗口约 ${pct}% 的用量不在本地日志中`,
    untrackedTitle: (points, hint) =>
      `读数比已记录的费用多上涨了约 ${points} 个百分点。可能原因：不写会话日志的运行、其他电脑或云端会话。${hint ? "如需记录 claude -p 运行，请在“设置 → 集成 → 无头 Claude Code”中开启。" : ""}`,
    onDemand: "按需用量",
    extraUsage: "额外用量",
    onDemandNote: "按需消费上限",
    extraUsageNote: "每月超额预算",
    resetChipTitle: "重置",
    resets: "重置次数",
    resetsAvailable: (n) => `可用 ${n} 次`,
    nextIn: (left) => `${left}后到期`,
    expires: (when) => `${when} 到期`,
    granted: (when) => `${when} 发放`,
  },

  onboarding: {
    tagline: "你的编程代理用量，就在菜单栏。",
    taglineReturning: "欢迎回来，已更新完毕。",
    currentVersionAria: "当前版本",
    highlightsAria: "亮点",
    liveCost: "实时费用与 Token",
    liveCostBody: "从本地会话日志持续更新。",
    liveLimits: "实时限额窗口",
    liveLimitsBody: "通过一个很小的本地状态栏脚本读取5小时限额与总额度。",
    staysLocal: "数据只留在本机",
    staysLocalBody: "无需账号，不同步云端，不收集遥测。",
    whatsNew: "新功能",
    grantPermissions: "授予权限",
    allReadyAria: "所有权限已就绪",
    partialAria: (done, total) => `已开启 ${done}/${total} 项权限`,
    of: "/",
    hintBoth: "都已就绪，准备好后点继续。",
    hintNone: "只读访问你的 CLI 用量日志，外加一个 Claude Code 每次提示时调用的小状态栏脚本。所有数据都留在本机。",
    hintOne: "快好了，还差一项。",
    appData: "应用数据访问",
    appDataBullet1: "读取 CLI 会话日志",
    appDataBullet2: "记录 Claude Code 与 Codex 的 Token 用量",
    appDataBullet3: "计算费用、模型与时间窗口",
    statusline: "Claude 状态栏",
    statuslineBullet1: "实时5小时限额与总额度",
    statuslineBullet2: "在 ~/.claude/settings.json 中添加一个小条目",
    statuslineBullet3: "运行本地脚本，不读钥匙串，不联网",
    cursor: "Cursor IDE",
    cursorBullet1: "记录 Cursor 用量与限额",
    cursorBullet2: "从 Cursor IDE 的登录状态自动识别",
    authorized: "已授权",
    installed: "已安装",
    connected: "已连接",
    notConnected: "未连接",
    notConnectedSetup: "未连接，可在设置中配置",
    allowed: "已允许",
    off: "未开启",
    allowAccess: "允许访问",
    openSystemSettings: "打开系统设置",
    openingSettings: "正在打开设置…",
    requesting: "正在请求…",
    install: "安装",
    installing: "正在安装…",
    allSet: "一切就绪",
    allSetBody: "TokenMonitor 会在后台开始记录你的用量。",
    allSetRevisit: "之后可随时从页脚的齿轮图标回到这些设置。",
    getStarted: "开始",
    continue: "继续",
    back: "返回",
    loading: "加载中…",
    openApp: "打开 TokenMonitor",
  },
} satisfies Messages;
