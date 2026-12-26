# CHANGELOG

## v0.26.0 — Far lighter in the background, limits per Claude account, Claude and Gemini resets / 后台占用大幅降低、Claude 多账号限额、Claude 与 Gemini 重置公告

### English

#### Added
- **Limits for each Claude account**: with more than one Claude directory (Settings → Integrations → Claude directories, or `CLAUDE_CONFIG_DIR`), the 5h view shows each other account's own bars and reset times under the main one's. Directories signed in to the same account show once. The tray, float ball and budgets stay with the main account (#80, asked for by zzy-swimming in #48)
- **Announced Resets**: a new switch in Settings → Integrations, off by default. The Claude and Gemini limits show the last early reset the vendor announced and the estimated odds of another within 7 days; a reset you have to claim shows its deadline. Data from claude-reset.com and gemini-resets.com; no usage or account data is sent (#79, #83, suggested by legitimate-apps in #77)
- **A new reset is celebrated once**: the first time the popover opens after one, a card says which limits were reset, with a short burst of paper confetti. For Claude and Gemini with Announced Resets on, and for Codex with Codex Reset Watch on. No confetti with reduced motion (#79, #82)
- **Tray Dot for Codex resets**: a new switch under Codex Reset Watch, off by default. A red dot on the tray icon means a reset within 48 hours is likely; it turns gray once you have opened the popover, and goes after the reset (#78, suggested by XFSeven7 in #73)
- **Cost or tokens in the breakdown**: the `$` / `T` switch on the chart now also applies to Agents, Projects, Profiles and Devices (thanks zzy-swimming, #71)

#### Performance
- **Far less CPU and memory with large, active logs**: a log being written is now read from where the last refresh stopped instead of from the start, and rows of quiet logs leave memory once counted. On one machine with a 3.3 GB live log, refreshing every 30 s: CPU time from 8.5 s to 0.45 s per minute, idle memory from 923 MB to 257 MB. Memory still peaks while logs are first read at launch (#81)

#### Changed
- Codex Reset Watch shows its odds as small badges instead of a gray line (#79)

#### Fixed
- **Antigravity CLI usage** (`agy`) was not counted under Gemini. New usage is; hours already archived keep their totals (thanks zzy-swimming, #72)
- **Claude directories**: a renamed or symlinked directory is no longer counted a second time, and one that could not be read is picked up once it can be. Hours already counted twice are not corrected (#74)
- **Remote devices in Agents**: token totals and shares now include them (#75)
- **When clocks go back**, usage archived in the repeated hour no longer moves to the current time (thanks zzy-swimming, #76)
- The source link of Codex Reset Watch did not open (#79)

### 中文

#### 新增
- **每个 Claude 账号各自的限额**：配置了多个 Claude 目录时（设置 → 集成 → Claude 目录，或 `CLAUDE_CONFIG_DIR`），5 小时视图会在主账号下方显示其他账号各自的限额和重置时间。登录同一账号的多个目录只显示一次。托盘、悬浮球和预算仍以主账号为准（#80，由 zzy-swimming 在 #48 提出）
- **重置公告**：设置 → 集成 中新增开关，默认关闭。开启后，Claude 和 Gemini 限额上方会显示厂商最近一次公布的提前重置，以及 7 天内再次重置的估计概率；需要领取的重置会显示截止时间。数据来自 claude-reset.com 和 gemini-resets.com，不上传任何用量或账号数据（#79、#83，由 legitimate-apps 在 #77 建议）
- **新的重置撒花通告一次**：重置后第一次打开弹窗时，会有一张卡片说明哪家的限额已重置，并撒一次纸花。Claude 和 Gemini 需开启 重置公告，Codex 需开启 Codex 重置预测；系统开启减弱动态效果时不撒花（#79、#82）
- **Codex 重置的托盘圆点**：Codex 重置预测 下新增 托盘圆点 开关，默认关闭。托盘图标上的红点表示 48 小时内很可能重置；打开弹窗看过后变灰，重置后消失（#78，由 XFSeven7 在 #73 建议）
- **明细可切换费用或 token**：图表上的 `$` / `T` 开关现在也作用于代理、项目、账号和设备（感谢 zzy-swimming，#71）

#### 性能
- **日志很大且持续写入时，CPU 和内存占用大幅降低**：正在写入的日志改为从上次读到的位置继续，不再每次从头读；不再变化的日志统计完后不再占用内存。在一台有 3.3 GB 活跃日志、每 30 秒刷新的机器上，每分钟 CPU 时间从 8.5 秒降到 0.45 秒，空闲内存从 923 MB 降到 257 MB。启动时首次读取日志仍会有短暂的内存高峰（#81）

#### 变更
- Codex 重置预测的概率改用小徽章显示，不再是一行灰字（#79）

#### 修复
- **Antigravity CLI 用量**（`agy`）此前没有计入 Gemini，现在新的用量会计入；已归档的小时保持原有数值（感谢 zzy-swimming，#72）
- **Claude 目录**：目录改名或通过符号链接访问时不再重复计入；曾经无法读取的目录，恢复后会补入。此前已重复计入的小时不会更正（#74）
- **代理中的远程设备**：token 总数和占比现在包含远程设备（#75）
- **时钟回拨时**，重复的那一小时的归档用量不再被算到当前时间（感谢 zzy-swimming，#76）
- Codex 重置预测的来源链接此前点不开，现已修复（#79）

## v0.25.0 — Native-feeling macOS popover, Claude profiles and directories / 原生质感的 macOS 弹窗、Claude 多账号与目录

### English

#### Added
- **Native macOS popover**: the popover now has the system window shadow and a hairline rim with a soft highlight, so it reads as a menu-bar panel rather than a page. Clickable controls keep the arrow cursor, it fades in instead of scaling, buttons darken on press instead of moving, and keyboard focus uses the system focus ring. Windows and Linux are unchanged (#69)
- **Glass uses the system menu material on macOS**: with Glass Effect on, the popover draws the same material as the Battery and Wi-Fi menus, with no extra tint, and content fades softly under the tab bar and footer instead of being cut off. Glass stays off by default (#69)
- **Claude profiles**: when Claude logs come from more than one directory, the Claude breakdown gets a Profiles section with sessions, cost and share per directory; headless runs get their own row (thanks zzy-swimming, #65)
- **Claude directories in Settings**: Settings → Integrations → Claude directories adds a Claude Code config directory (for example a second account) without setting `CLAUDE_CONFIG_DIR`. Its past usage is folded into history once; removing it keeps what was folded (thanks zzy-swimming, #67)

#### Fixed
- **Codex limits frozen for days**: a Codex meter at 100% stopped all Codex limit checks until its window reset, up to a week, so meters and resets showed a stale reading. A full meter no longer pauses checks, and resets that have expired are no longer counted as available (#70)
- **Skipping an update**: Skip now asks for confirmation, and Settings always offers the available version, with Unskip for a skipped one (#66)
- **Tabs, segmented choices and switches** have their v0.23 look back: square-ish corners, faint tracks and the glass treatment, instead of the opaque capsules from v0.24.0 (#64)

### 中文

#### 新增
- **原生质感的 macOS 弹窗**：弹窗加上了系统窗口阴影和带柔和高光的细边，看起来是菜单栏面板而不是网页。可点击的控件保持箭头光标；弹窗淡入显示，不再缩放；按钮按下时变暗而不是位移；键盘焦点使用系统焦点环。Windows 和 Linux 不变（#69）
- **macOS 上的玻璃效果改用系统菜单材质**：开启 玻璃效果 后，弹窗使用与电池、Wi-Fi 菜单相同的材质，不再额外叠色；内容滚到标签栏和底栏下方时柔和淡出，不再被生硬截断。玻璃效果仍默认关闭（#69）
- **Claude 账号**：Claude 日志来自多个目录时，Claude 明细中新增 账号 一栏，按目录显示会话数、费用和占比；无日志的 claude -p 运行单独一行（感谢 zzy-swimming，#65）
- **在设置中添加 Claude 目录**：设置 → 集成 → Claude 目录 可添加 Claude Code 配置目录（例如第二个账号的），无需设置 `CLAUDE_CONFIG_DIR`。添加后会一次性补入它过去的用量；移除目录时，已补入的用量会保留（感谢 zzy-swimming，#67）

#### 修复
- **Codex 限额数天不更新**：Codex 某项限额用满 100% 后，应用会停止检查 Codex 限额，直到该窗口重置（最长一周），期间限额和重置次数都停留在旧数据。现在限额用满不再暂停检查，已过期的重置也不再计入可用次数（#70）
- **跳过更新**：点击跳过时会先确认；设置中始终显示可用的新版本，已跳过的版本可点 取消跳过（#66）
- **标签、分段选项和开关** 恢复 v0.23 的样式：较方的圆角、淡淡的底槽和玻璃效果，不再是 v0.24.0 那种不透明的胶囊形（#64）

## v0.24.0 — Steadier Claude meters, much faster launches, multi-monitor float ball / 更稳的 Claude 限额、更快的启动、多显示器悬浮球

### English

#### Added
- **Shrink Instantly (Windows)**: new switch in Settings → Appearance, off by default. The Windows popover sits on the taskbar and used to keep its height while the pointer was over it, leaving an empty area under short tabs. With this on, it shrinks as soon as the content does (thanks TzJ2006, #58)
- **Float ball across monitors**: the ball now lays itself out on the monitor under it, so it can be dragged between displays. It docks fully inside an edge shared with another monitor and only hangs half off an outer edge. Plugging, unplugging, rearranging or rescaling monitors moves it back into place; on Windows, drags stay smooth across monitors with different DPI (thanks TzJ2006, #58)
- **Project chart for past hours**: completed hours used to show as "No project" because their archive rows carry no session. Where the hour's log rows are still on disk, they are now charted by project, and only the share whose logs are gone stays under "No project" (on one machine: 99.4% → 0.7% of the year). The project chart's total matches the model chart (thanks zzy-swimming, #60)
- Settings, Calendar and Devices now keep the popover's size instead of jumping to a fixed 460 px

#### Performance
- **Parsed logs are kept between launches**: quiet Claude and Codex logs are stored in `parse-store.sqlite` once parsed, so a launch reads only logs written since. The first Year view after launch drops from ~2.1 s (up to ~8 s from a cold disk) to about 0.2 s (#56)
- **View recompute 4.5–7× faster**: Year 192 → 27 ms, Week 17 → 2.6 ms, Month 11 → 1.7 ms; after a log append only the new Claude rows are merged (80 → 7.5 ms), and plan budgets recompute in a third of the time (#55)
- **Fewer Claude CLI probes**: while the usage API was cooling down, every refresh spawned two `claude -p /usage` processes (about 2.2% of a core). The held reading now waits for the normal interval, and a signed-out CLI is probed once every 10 minutes with one spawn instead of two. Retry and Sign in still probe at once (thanks TzJ2006, #61)

#### Fixed
- **Claude meter jumping between values**: Claude Code re-renders the statusline of an idle session about once an hour with that session's last meters, which can be days old. Those re-renders counted as fresh readings, so the weekly meter jumped between the real value and each idle session's old one (e.g. 53% → 15% → 7%). A statusline reading is now dated by the session's last API call; stale ones fall back to Claude Code's cache or the CLI probe (#63)
- **Security hardening**: imported archive rows with an invalid date can no longer write outside the archive folder; an export from another machine with the same name is no longer treated as this machine's; SSH host aliases and statusline paths are checked and escaped; the Cursor fallback secret file is created `0600` (thanks TzJ2006, #59)
- **Updater fork channels**: a fork channel is used only after you confirm the SHA-256 fingerprint of its `updater-pubkey.txt`. If you already follow a fork, Settings asks once; update checks report an error until then. Confirmed keys can be forgotten from Settings (#59)
- **Single instance**: now uses Tauri's single-instance plugin. A second launch shows the running popover and exits; the "replace the old instance" dialog and `TM_LOCK_PORT` are gone (#59)
- **Gemini / Antigravity**: `-tiered-<effort>` model ids merge into the public model; hours are archived two hours late so late Antigravity rows are counted; `gemini-3.8-flash-n` and `gemini-pro-default` are now priced as `gemini-3.8-flash` and `gemini-pro-latest` instead of $0, including archived hours (#59 #62)
- **Chinese UI**: the remaining English strings are translated (`21% used`, device status, refresh errors, chart times, `No project`), wording is consistent, and 16 switches are announced to screen readers by their setting name instead of "Toggle" (thanks zzy-swimming, #54)

### 中文

#### 新增
- **立即缩小窗口（Windows）**：设置 → 外观 新增开关，默认关闭。Windows 上弹窗贴着任务栏，指针停在上面时会保持高度，短的标签页下方因此留出一块空白；开启后内容变短时窗口立即收缩（感谢 TzJ2006，#58）
- **悬浮球支持多显示器**：悬浮球按它所在的显示器布局，可以在显示器之间拖动；在两块显示器相接的边上完全收进屏幕内，只在外侧边缘露出一半。插拔、重新排列或改变缩放后自动回到正确位置；Windows 上跨不同 DPI 的显示器拖动也保持流畅（感谢 TzJ2006，#58）
- **项目图表覆盖已归档的小时**：已结束的小时此前都显示为「无项目」，因为归档记录没有会话信息。现在只要当时的日志还在，就按项目绘制，只有日志已删除的部分仍归入「无项目」（一台机器上全年占比从 99.4% 降到 0.7%），项目图表合计与模型图表一致（感谢 zzy-swimming，#60）
- 设置、日历与设备页保持弹窗当前大小，不再跳到固定的 460 px

#### 性能
- **解析结果跨启动保留**：不再写入的 Claude 与 Codex 日志解析后存入 `parse-store.sqlite`，下次启动只读之后写过的日志。启动后第一次打开年视图从约 2.1 秒（磁盘冷启动时可达约 8 秒）降到约 0.2 秒（#56）
- **视图重算快 4.5–7 倍**：年 192 → 27 ms、周 17 → 2.6 ms、月 11 → 1.7 ms；日志追加后只合并新增的 Claude 记录（80 → 7.5 ms），套餐预算重算耗时降到原来的三分之一（#55）
- **更少的 Claude CLI 探测**：用量 API 冷却期间，此前每次刷新都会启动两个 `claude -p /usage` 进程（约占 2.2% 的单核）。现在沿用的读数会等到正常间隔再探测；已退出登录的 CLI 每 10 分钟只探测一次、只启动一个进程。弹窗中的重试与 Sign in 仍立即探测（感谢 TzJ2006，#61）

#### 修复
- **Claude 限额数字来回跳**：Claude Code 大约每小时会重绘一次闲置会话的状态栏，带着该会话最后一次的限额读数，可能已是几天前的。这些重绘被当成最新读数，导致每周限额在真实值与各闲置会话的旧值之间跳动（例如 53% → 15% → 7%）。现在状态栏读数按会话最后一次调用 API 的时间判断新旧，过期的改用 Claude Code 缓存或 CLI 探测（#63）
- **安全加固**：日期无效的导入归档记录不再能写到归档目录之外；其他机器上同名设备的导出不再被当作本机数据；SSH 主机别名与状态栏路径会校验并转义；Cursor 备用密钥文件以 `0600` 权限创建（感谢 TzJ2006，#59）
- **更新器的 Fork 渠道**：需要先确认该 Fork 的 `updater-pubkey.txt` 的 SHA-256 指纹才会使用。已在使用 Fork 渠道的用户打开设置时会被询问一次，确认前检查更新会报错；已确认的密钥可在设置中移除（#59）
- **单实例**：改用 Tauri 的单实例插件。再次启动会显示正在运行的弹窗并退出；「替换旧实例」对话框与 `TM_LOCK_PORT` 已移除（#59）
- **Gemini / Antigravity**：`-tiered-<effort>` 模型 ID 合并到公开模型名下；按小时归档推迟两小时，晚写入的 Antigravity 记录也会被计入；`gemini-3.8-flash-n` 与 `gemini-pro-default` 改按 `gemini-3.8-flash` 与 `gemini-pro-latest` 计价，不再显示 $0，已归档的小时同样修正（#59 #62）
- **中文界面**：剩余的英文文字已翻译（「21% used」、设备状态、刷新失败提示、图表时间、「No project」），用词统一；16 个开关在读屏软件中读出各自的设置名，不再只是「Toggle」（感谢 zzy-swimming，#54）

## v0.23.0 — 完整中文界面、更简洁的用量卡片、Antigravity 5 小时与总额度

### 新增
- **中文界面**：设置 → Appearance 新增 Language（Auto / 中文 / EN），默认跟随系统语言。整个弹窗均已翻译：设置页（含 Privacy & Permissions 面板、导入 / 导出结果与内联错误）、时段标签、日期栏、页脚、空状态与提示横幅，以及费用 / Token 卡片、限额条、重置时间条、图表、明细、日历、设备、更新横幅、引导向导与时长（「3天4小时后重置」）。Rust 发送的限额窗口名在前端转写，每周窗口显示为「总额度」，按模型的窗口显示为「Fable 额度」。日期栏文字由前端按语言生成（Rust 额外发送 `period_range`），托盘菜单与悬浮球也随界面语言切换；Rust 写出的错误与横幅正文仍为英文（感谢 zzy-swimming，#44 #47 #49 #53）
- **更简洁的费用 / Token 卡片**：卡片下方的六列小标签与数字改为一行：`+128K −40.9K  1,311 files` 与 `↓128M ↑34.2M  2.7B cache`。数字最多四个字符（行数从 10,000 起缩写），Token 达到数十亿也不会被截断；悬停显示精确值。没有编辑行数的提供方显示模型数与每百万 Token 费用，5 小时窗口进行中时显示消耗速度与预计费用
- **设置 → Appearance → Card Details**：默认开启；关闭后卡片只显示金额 / Token 总数与标签，并隐藏「文件编辑」行
- **Antigravity 5 小时与总额度**：读取 Antigravity 的分组配额汇总（`RetrieveUserQuotaSummary`），Gemini 与 Claude & GPT 两组各显示 5 小时与每周两条限额，最忙的组在前；旧版 Antigravity 仍使用按模型的状态接口。与 Gemini CLI 配额同时存在时每组保持相邻；记录读数历史后，每周限额条可显示当天的建议用量
- **原生绘制的菜单栏头像**：菜单栏头像与限额条改为同一个矢量场景。macOS 上由 AppKit 直接绘制，标签颜色跟随菜单栏外观；Windows / Linux 上由内置的抗锯齿光栅化器绘制，不新增依赖。图标未变化时发布从约 7.5 µs 降到约 0.5 µs，变化时主线程工作从 63–88 µs 降到约 2 µs。打开弹窗或首次出现更新标记时头像眨眼，开启「减弱动态效果」时保持静止
- 启动画面与 README 头像：一只眼睛变形为闭眼笑的弧线，加入睁眼、张望、眨眼与歪头；开启「减弱动态效果」时循环动画停止

### 性能
- **弹窗隐藏时更省**：托盘仍按计划刷新，但隐藏的弹窗不再在每次刷新时重建滚动窗口；实时圆点脉冲两次后停止，页脚的「x 分钟前」计时器只在文字需要变化时唤醒。合成负载下，100 次隐藏刷新（含 10 次读取弹窗数据）从 314 ms 降到 29 ms
- **增长中的会话日志只读新增部分**：六个提供方的解析器都会续读追加的内容，不再重读整个文件；Codex 的最新配额读取先读日志末尾

### 修复
- **每周限额条的「Recommended」压住重置时间**：今日计划改为显示在百分比旁（「today 6 of 17%」，超出时数字变为琥珀色），位置与 5 小时限额条的节奏提示相同；限额条下方一行与其他限额条一致，显示重置时间与预算（此前预算被隐藏）
- **显示大小只缩放文字**：Display Size 改为缩放文字与窗口宽度，不再整体缩放 WebView；统一字号与字体栈，次要文字更清晰，去掉装饰性的居中圆点
- **Codex Usage 视图显示 $0**：Codex 把每周限额作为主限额上报时，Usage 视图把它的重置时间当作 5 小时窗口，在未来的时间里找会话，显示 0 花费与 0 token。现在按上报的时长（300 分钟）选出 5 小时限额；没有 5 小时限额时显示最近五小时的用量。每周限额条不变
- 月份测试数据不再依赖当天的时刻

## v0.22.0 — 没有实时读数时估算 Claude 限额，弹窗内一键登录

### 新增
- **估算的 Claude 限额**：只在 Claude 桌面应用中使用 Claude Code（其登录只存在于应用进程的环境变量中），或命令行 Claude Code 已退出登录时，此前 Claude 限额条只显示错误与「xx 分钟后重试」。现在每个限额按其上一次真实读数加上此后的花费估算，花费按 TokenMonitor 为每个模型学到的预算折算；5 小时窗口在重置后的第一次请求所在的整点重新开始，每周窗口按整周顺延。估算的限额条显示为 `~27%`，上方提示「Estimated: …」，且不会记录为读数。每个限额最近学到的预算保存在 `claude-estimate-budgets.json`，读数中断时沿用；没有学到预算的限额不显示，不做猜测（`plan_budget::estimate_claude`）
- **弹窗内登录 Claude Code**：命令行 Claude Code 退出登录时，错误改为「Claude Code is signed out」，弹窗提供 **Sign in** 按钮，运行 Claude Code 自己的 `claude auth login`（在浏览器中登录）。未安装命令行版本时使用 Claude 桌面应用自带的 Claude Code（取最新版本，桌面应用更新后重新查找）
- 登录完成后直接通过用量 API 取第一次读数（一次往返，失败时再用 CLI），保存后才返回，弹窗只读取缓存：登录后的等待从约 4.5 秒降到约 0.3 秒

### 修复
- 服务器冷却期间，若弹窗显示的窗口都已重置或为估算值，弹窗仍会读取后端缓存，不再停留在旧读数上（冷却仍只限制后端自己的 API 请求）

## v0.21.0 — Gemini CLI 与 Antigravity、更快的启动与弹窗

### 新增
- **Gemini 来源（Gemini CLI + Antigravity）**：新增 Gemini 标签页。Gemini CLI 用量取自 `~/.gemini/tmp/*/chats/session-*.json(l)`；Antigravity 用量取自每个对话的 SQLite 文件（`~/.gemini/antigravity/conversations/*.db`，只读打开）。两者共用一个 Google 账号，因此合并为一个来源：日志共用标签页与归档，两边的配额读数合并为一个列表（每个模型一个窗口，最忙的在前，托盘显示第一个）。Gemini CLI 配额来自 Code Assist API，使用 CLI 自己的 OAuth 文件，续期只在内存中进行；Antigravity 配额来自正在运行的应用的本地服务。此前保存的「antigravity」标签、范围与托盘条自动归入 Gemini，归档中的 `local:antigravity` 记录在启动时迁移到 `local:gemini`
- **Gemini 4 Neon 定价**：静态价格表新增 $3 输入 / $15 输出 / $0.15 缓存读取（每百万 token）；LiteLLM 价格缓存恢复为文档所述的 24 小时（此前实际为 7 天）
- **Cursor IDE 加密令牌**：新版 Cursor 以 Chromium os_crypt 加密保存 IDE 访问令牌，现在可自动解密（macOS 读取钥匙串「Cursor Safe Storage」，仅在已授权时静默读取，绝不弹出密码框；Windows 使用 DPAPI；Linux 仅支持默认密钥，否则沿用手动粘贴的令牌）
- **隐藏未使用的来源**：从未在本机留下数据（无日志目录、无归档、Cursor 也无已保存的密钥）的来源不再显示在页眉标签与 设置 → Visibility → Header Tabs 中，留下数据后自动出现；保存的设置不会被修改
- **设置新增**：Period Mode（To date / Rolling，取代 Week Starts，周固定从周一开始）、Projects（项目分类开关）、Daily Plan 与 Daily Cap（每周限额按当天计划份额而非已过时间计速）、Codex Reset Watch（默认关闭，开启后从 codex-reset.com 获取 Codex 重置概率预测）

### 性能
- **启动**：启动画面最短时间从约 3.4 秒降到约 0.7 秒；启动时先显示上次保存的默认视图，计算完成后再替换；第一个视图载入后即显示主界面，限额与托盘同步在旁并行；预热按最便宜的视图优先
- **弹窗与刷新**：弹窗隐藏时不再重算或重新获取周 / 月 / 年视图；限额探测中只走 HTTP 的提供方与 Claude、Codex 的 CLI 探测并行；`has_earlier_data` 改由文件修改时间判断；Claude 解析不再深拷贝工具结果（三个 50–98 MB 日志的解析从 0.8–1.4 秒降到约 0.2 秒）
- **日历、设备、设置**：已看过的月份与设备视图立即显示并在后台刷新，并丢弃过期的乱序响应；日历的每月合计不再计算本地统计；设置中的模型列表在首次展开时才载入，SSH 主机页跳过本地扫描
- **开发构建**：dev profile 对本 crate 使用 opt-level 1、依赖使用 opt-level 3

### 修复
- 当前的日 / 周 / 月 / 年视图截止到此刻（To date），不再包含今天之后的时间
- Antigravity 的 Orchestrator 模型定价；图标标签页；弹窗收缩

## v0.20.1 — 笔记本屏幕不再放大弹窗

### 修复

- **笔记本上弹窗过大**：v0.20.0 的自动缩放以 14 英寸 MacBook Pro（1512×982）为 100%，16 英寸 MacBook Pro 默认分辨率（1728×1117）因此被放大到 115%，显得过大。现在以 1920×1080 为 100%：所有笔记本在默认缩放下都保持 100%，1440p 显示器为 135%，100% 缩放的 4K 仍为 150%。需要更大可在 设置 → 外观 → 显示大小 中手动选择（`window/sizing.ts`）

## v0.20.0 — 弹窗随显示器尺寸自动缩放

### 新增
- **弹窗随显示器自动缩放**：此前弹窗固定 340 px 宽，在逻辑分辨率较大的显示器（如 27 英寸 1440p、100% 缩放的 4K）上显得很小。现在默认按当前显示器的逻辑尺寸等比放大整个弹窗与文字：缩放比例为 min(宽 ÷ 1512, 高 ÷ 982)，按 5% 取整，限定在 100%–150%（以 14 英寸 MacBook Pro 默认分辨率为 100%）。笔记本屏幕保持 100%，1920×1080 为 110%，1440p 为 145%，100% 缩放的 4K 为 150%。每次打开弹窗都会重新判断，在不同显示器间切换时自动跟随（`window/sizing.ts`）
- **设置 → Appearance → Display Size**：可选 Auto / 100% / 115% / 130% / 150%，修改后立即生效，无需重启；默认 Auto
- 实现上使用系统 WebView 的原生缩放（`webview.setZoom`），页面内部布局仍是 340 CSS px，图表悬停与高度测量不受影响；窗口尺寸只在调用 `set_window_size_and_align` 时乘以缩放比例。FloatBall 悬浮球不变

### 修复
- **缩放改变宽度时弹窗偏离托盘图标**：macOS 与 Windows 上，窗口宽度变化时改为保持水平中心（再限制在屏幕工作区内），不再固定左边缘向右扩展；只改高度的调整与之前完全相同（`platform::centered_resize_x`）

## v0.19.2 — 设置页两处排版修复

### 修复
- **托盘「Format」选项折行**：「verbose」选项的预览会列出全部提供方（如「Claude Code 72% Codex 35% Cursor IDE 58% Kimi Code 24%」），远宽于这一行，选项被挤到第二行；「compact」却只显示两个数字，两者对不上。现在两个预览都只取前两个提供方（「72 · 35」/「Claude Code 72% Codex 35%」），并排显示在同一行
- **「Headless Claude Code」名称折行**：状态文字过长，把名称挤成两行。状态改为「On · just now」「On · 3m ago」，名称不再换行

## v0.19.1 — 修复未入账用量提示误报

### 修复
- **未入账用量提示在窗口中途重置后误报**：此前只要重置时间不变，就把所有读数视为同一个窗口，并累加每两次读数之间的每一次上涨。Claude 的每周限额在窗口中途被重置（如使用 usage limit reset，读数从 100% 回到 0%，重置时间不变）后，重置前的上涨仍被计入，加上读数抖动（如 60 → 31 → 61、7 → 0 → 8）把每次回升都重复计算，一个从未超过 100% 的读数被算出 195 个点，提示在开启无头 Claude Code 记录后依然显示。现在只计入创新高的部分，回落后又回升的读数不再重复计算；回落 20 个点以上且下一次读数没有回升时视为窗口内重置，从该读数重新计数，花费也只从那一刻起对应（`plan_budget::meter_rise`）

## v0.19.0 — 记录无头 Claude Code 用量与未入账用量提示

### 新增
- **无头 Claude Code 用量**：`claude -p --no-session-persistence`（以及关闭持久化的 SDK 运行）不写会话日志，此前完全看不到，却照样消耗套餐限额。应用现在在 `127.0.0.1:53218` 接收 Claude Code 的 OpenTelemetry（OTLP/HTTP JSON）导出，只保留每个 `api_request` 事件的用量字段（模型、token 数含 5m/1h 缓存写入、请求 ID、会话 ID、时间，不含提示词、账号或邮箱），写入应用数据目录的 `claude-otel/`，作为额外的 Claude 日志目录参与定价、归档与套餐预算。同一请求若也出现在会话日志中只计一次，以会话日志为准。带 `Origin` 头或 `Host` 不是本机回环地址的请求一律拒绝，网页无法借 DNS rebinding 写入虚假花费（`usage/claude_otel.rs`）
- **一键开启**：Settings → Integrations → Headless Claude Code 新增开关与状态（On · 最近一次请求 X 分钟前 / Off / Conflict / Port busy）。开启时向 Claude Code 的 `settings.json`（或第一个 `$CLAUDE_CONFIG_DIR`）的 `env` 写入四个变量，首次写入前备份为 `settings.json.tokenmonitor.bak`；某个变量已被设为其他值（你自己的收集器）时不做任何修改并提示是哪一个；关闭时只删除由本应用添加、且值仍未被改动的变量。使用 `--setting-sources ""` 的脚本会忽略 `settings.json`，折叠的「Scripts that isolate settings」说明给出需要传给子进程的四个变量。隐私说明列表新增对应条目（`usage/claude_otel_setup.rs`）
- **未入账用量提示**：限额条下方新增琥珀色提示，如「~41% of this window isn't in local logs」。在当前窗口内，限额上涨的点数超出已记录花费按各模型最便宜的每点价格所能解释的点数至少 10 个点、且占上涨的 30% 以上时显示；按模型的每周窗口只计该模型的花费，没有学到预算的模型占花费超过 10% 时不提示。悬停说明可能的来源（不写日志的运行、其他电脑、云端会话），Claude 在未开启上述开关时会指向该设置（`plan_budget::untracked`）

### 修复
- **Fable / Mythos 5.2 后备价格**：改为官方价格，输入 $8 / 输出 $40 / 缓存读取 $0.20 每百万 token（缓存写入 1.25x/2x，fast 模式翻倍）；此前在 LiteLLM 没有该模型时按 $10/$50、缓存读取 $1.00 计价，偏高

## v0.18.0 — 折线图总量线、玻璃边缘与更顺滑的滚动

### 新增
- **折线图「Total」总量线与开关**：折线图保持每个模型一条、互不叠加，另加一条中性色的总量线描出每个时间段的合计；图表标题旁新增「Total」图例按钮，可随时显示或隐藏。切换时纵轴平滑缩放到新的刻度，刻度数字随折线同步计数，总量线只淡入淡出、不再重新描绘；按钮的小图标会依次画出线段、填满圆点。系统开启「减弱动态效果」时全部即时切换

### 修复
- **折线图纵轴刻度偏小**：此前折线图的纵轴按单个模型的最大值定刻度，一天的花费分散在多个模型时（如某天合计约 $900、单个模型都不到 $500），纵轴只到 $500。现在纵轴按图上实际画出的内容定刻度：显示总量线时取每段合计的最大值，隐藏时取单个模型的最大值
- **token 视图的纵轴标签**：100M–999M 的标签（如「200.0M」）超出标签栏宽度会折成两行、偏离刻度线。纵轴改用专门的紧凑格式（「200M」「2.5K」，不再出现多余的「.0」，半刻度也不会被四舍五入成「3K」），标签不再换行
- **玻璃效果下页眉、页脚的边缘**：主页改为「页眉 | 滚动区 | 页脚」三段结构，只有中间的滚动区滚动。内容不再从页眉、页脚下方滑过，两者无需再叠一层半透明底色和模糊，玻璃模式下不再出现颜色更深、边缘生硬的色块，内容在两条栏处干净截断；非玻璃模式下，内容仍在页眉下方、页脚上方渐隐（渐隐条改由滚动时间轴驱动，在合成线程完成）

### 性能
- **滚动更顺滑**：页眉、页脚不再需要每帧重算的背景模糊；滚动区恢复系统原生的惯性与边缘回弹（此前为避免置顶页眉跟着回弹而关闭）。在同一组滚动手势的追踪中，玻璃模式的掉帧由 6 帧降到 0，滚动期间无重绘；非玻璃模式与之前持平。窗口高度测量会把滚动区中未显示的部分一并计入，窗口仍按完整内容调整高度

## v0.17.0 — 套餐预算、统一刷新与能耗优化

### 新增
- **套餐预算估算**：限额条（5h、每周以及 Cursor 月度池）在重置时间后显示这个窗口按 API 价格大约值多少钱，如 `· $120–180 / 5h`（按显示货币换算，两位有效数字），悬停列出每个模型各自的预算。每次探测限额时，读数有变化的窗口会追加到应用数据目录的 `limit-samples.jsonl`；两次读数之间若某个模型占花费（本机加上计入总额的远程设备）≥90%，这段花费 ÷ 限额上涨的百分点就是该模型每个点的价格，过去两周累计满 10 个点后给出该模型的整窗预算，各模型从便宜到贵构成显示的区间（整数百分比的取整误差计入上下限）。读数不够时退回粗略区间：窗口内花费 ÷ 已用百分比，再留 ±20% 的模型组合余量（已用 ≥5% 才显示；花费包括本机与计入总额的远程设备，没有同步进来的机器上的用量会让它偏低）。Codex 的读数直接取自会话日志里每条 `token_count` 事件，两周历史自动回填，第一次打开就有按模型的区间；Cursor API 池按官方给出的美元额度显示。窗口长度改用厂商上报的 `window_minutes`（Codex、Kimi），长度未知的窗口不再猜测节奏与耗尽时间（`plan_budget.rs`、`views/planBudget.ts`）
- **Codex 可用的 usage limit reset 次数**：Codex app-server 的 `account/rateLimits/read` 会一并返回 `rateLimitResetCredits`（OpenAI 发放的、可一次性清空当前用量限制的 reset），此前被丢弃。现在解析可用数量与每个 reset 的到期 / 发放时间，挂在 Codex 的 credits 上，5h 页 Credits 下方新增「Resets」行：右侧显示可用数量，下方是一条从今天到最后到期日（按整周向上取整、至少四周）的迷你时间轴，每个 reset 一个圆点（相邻过近时略微错开、不再重叠），每个圆点正下方有一枚小标签，同时写出到期日与倒计时（"Oct 5 · 11d"），相邻两个 reset 靠得太近时标签分置于时间轴上下两侧、各自仍对准自己的圆点，再多才向旁边推开，均以细线连回各自的圆点（标签仍覆盖圆点所在位置时连线保持竖直，包括贴边被卡住的标签），三天内到期的用警示色；标题行给出最近一次到期的倒计时（"3 available · next in 11d"），悬停圆点或标签可见完整到期与发放时间。Codex 的 credits 余额改为与套餐一样以标签形式放在提供方标题行，不再单独占一行。reset 只有 app-server 探测会给出，所以即使 Codex 限额取自会话日志，启动时和之后每 15 分钟（`CODEX_RESETS_REFRESH_SECS`）仍探测一次，其间沿用上次探测到的 reset
- **Claude 的 Usage credits 余额**：与 Claude Code 自己的做法相同，从 `~/.claude.json` 取组织 ID，请求 `/api/oauth/organizations/{org}/prepaid/credits`（`amount` 以美分计），每小时一次（`CLAUDE_CREDITS_REFRESH_SECS`），失败或两次之间沿用上次的值；All 页 Claude 标题行与 Codex 一样显示「$X credits」标签。claude.ai 设置页的 Claude「Resets」只由网页接口（浏览器登录态）提供，Claude Code 与 OAuth usage 接口都没有，暂不显示
- **图表可显示 token 用量**：主页图表标题行新增「$ / T」切换，选 T 时柱状、折线、饼图、纵轴和悬停详情都改按 token 数显示（数据本来就在每个分段里，无需后端改动）

### 刷新
- **一次只算一件事，算完一起显示**：新模块 `refresh.rs` 接管全部周期性工作，取代原来的后台循环、2s statusline 轮询（连同其 `statusline-poll` `[PROFILE]` 日志）、启动探测和预算 worker。每次刷新先做网络请求（Cursor 当日数据；限额按 Claude → Codex → Cursor → Kimi 逐个探测，最多 min(20s, 间隔/2)，来不及的提供方沿用缓存值），再做一次日志扫描（唯一的缓存失效点），之后在 FIFO 计算闸门下依次算托盘费用和当前页面，最后一次发布：托盘、FloatBall 与面板在同一次刷新里一起变化，两次刷新之间数值不动。同一时刻最多只有一个重 CPU 任务，解析线程池限制为一半核心；切换标签等操作仍立即计算，不等刷新
- **独立任务均匀分摊到整个间隔**：归档 / 自动导出、套餐预算重算和每小时一次的价格表检查在发布后按等间距时段依次执行（离下次刷新不足 1s 时不再开始），结果在下一次刷新时显示；SSH 每 10 次刷新在后台同步一次，拉到的数据同样等下次刷新。限额每次刷新都探测（各提供方原有的最小间隔不变），Claude statusline 仍是第一来源，Claude Code 活跃时只每 15 分钟跑一次 CLI 取按模型的每周窗口，但 Claude 的 5h/7d 条不再在每次提示后约 2s 更新，而是随刷新更新。你自己的操作（清除缓存、Cursor 登录变更、导入、Sync All、手动 SSH 同步、增删或开关 SSH 主机、改动顶部标签、开启用量访问或限额）会立即触发一次刷新。自动导出对同步文件夹（可能是网络盘或云盘）的读写不再占用计算闸门，在后台线程执行、30s 无响应即不再等待；归档只写入扫描时刻所在小时之前的完整小时
- **刷新间隔 Off = 看的时候才刷新**：只在启动、每天 00:00:01、上述操作以及打开面板且数据已超过 30s 时刷新，后台不再暗中每 30s 扫描；这些刷新之后的归档 / 导出在 60s 内跑完
- **启动不再自动预热**：删除启动时对全部缓存键的自动预热（数分钟的后台解析，大多用不上）；启动时先显示上次会话保存的数值（标注 `cached ·`），几秒后由第一次刷新替换，并清掉旧的磁盘缓存。Settings 的缓存预热按钮保留，逐个排在你的请求之后执行；面板对相邻标签的预取也改为一个接一个
- **超时**：Claude / Cursor / Kimi 限额请求加 15s 超时，LiteLLM / OpenRouter / 汇率请求加 30s 超时（此前可能无限挂起）；只返回错误的提供方 120s 内不再重探；每台 SSH 主机同步最多 60s，超时即结束 ssh 子进程

### 性能与能耗
- **面板隐藏时不再空转**：WebView2 隐藏后仍在绘制，现在隐藏期间暂停 CSS 动画、底栏与限额条的计时器和限额重试（`lib/visibility.ts`、`emit_popover_visibility`）；发布后最多每 5 分钟重取一次当前视图，其余等打开面板时补上。限额缓存文件只在内容变化时重写，套餐预算只在有新读数或窗口变化时重新请求
- **日志扫描只看变化的部分**：平时只 stat 所有目录和一周内写过的文件，目录时间戳变了才重读该目录；每小时、跨天、你的操作之后和打开面板之后才 stat 全部文件，因此恢复的旧会话最迟在下一次刷新后计入。只追加了行时只清掉受影响提供方、覆盖到那几天的视图；暂时读不到（网络盘抖动、文件被锁）的路径保持原样，下次再试
- **少解析、少计算**：最早日期按文件增量计算；每个集成的加载缓存一次，All 与单个提供方共用；模型名归一化与价格查询有缓存；每小时归档只读前沿之后的日志；一个多月未写、一小时没被读到的文件移出文件缓存；SSH 记录按时间建一次索引；归档状态常驻内存
- **套餐预算**：每个提供方一个任务、一次加载，日志、读数、价格都没变时最多一小时重算一次；Codex 会话日志按文件缓存；超过一小时没显示过的限额条再次出现时当场重算
- **更少的子进程与请求**：Claude 探测改为 `claude -p /usage --no-session-persistence --safe-mode`，不再往固定会话写记录（旧版 CLI 自动回退）；Codex 285s 内记在日志里的限额直接采用，Windows 下直接启动 npm 包内的 `codex.exe`；Cursor IDE token 按 `state.vscdb` 时间戳缓存，数据与额度不变时拉取间隔逐次翻倍到 30 分钟，打开面板、你的操作或 IDE 活动时复位；statusline 事件只读文件末尾 64KB；托盘图标、标题、提示不变时不再重设
- **SSH 后台同步**：去掉每次同步前的 `echo ok` 预测试；主机密钥校验失败的主机暂停后台同步 1 小时，逐次翻倍到一天，手动同步、测试通过或修改 SSH 设置后解除；断网、VPN 未连或 agent 未解锁照常重试
- **启动更快**：初始化不再等托盘首次计算和悬浮球创建；同步文件夹里未变化的对端文件不再重复合并（`.merged-peers.json`），启动时也不再因此多跑一轮刷新；相邻标签预取在第一次发布后才开始、跳过 year、切换标签时丢弃排队中的预取；Cursor 扩大拉取范围后只清掉受影响的 Cursor 视图
- **日志与字体**：INFO 只剩每次刷新一行、每次计算一行，其余降为 debug；日志保留 7 天并在滚动时清理；未登录 Kimi 不再报 WARN。去掉 Google Fonts 的 Inter，界面统一用系统字体（`system-ui`）

### 修复
- **Claude 的 Weekly Fable / Weekly Opus 窗口消失**：Claude Code statusline 事件只带 `five_hour` 与 `seven_day` 两个全局窗口，而按模型划分的每周窗口只有 `claude -p "/usage"` 与 OAuth 接口会给出；此前只要 statusline 事件新鲜（活跃会话中一直如此）就直接采用它，模型窗口便消失。现在 statusline 只覆盖它报告的窗口，其余窗口从更完整的来源叠加保留，且每 15 分钟（`CLAUDE_MODEL_WINDOWS_REFRESH_SECS`）通过 CLI / OAuth 刷新一次，已过重置时间的旧窗口不再沿用
- **OAuth 接口改版后丢失 Weekly Fable 与 extra usage**：`/api/oauth/usage` 不再返回 `seven_day_fable` 等键，按模型的每周额度改放在新的 `limits` 列表里（`kind: weekly_scoped`，`scope.model.display_name`），现在从该列表读取并沿用 `seven_day_<模型>` 的 id（旧键仍在时以旧键为准）；`extra_usage` 在未开启时金额字段为 `null`，此前整块解析失败被丢弃，现在按可空读取，并按接口给出的 `decimal_places` 换算（缺省按美分）
- **Claude 限额优先读 Claude Code 自己的缓存**：Claude Code 会把最近一次 `/api/oauth/usage` 的完整返回存在 `~/.claude.json` 的 `cachedUsageUtilization`（带 `fetchedAtMs` 和账号 ID）。现在这份缓存比上一次读数新且不超过 285s 时直接采用、不再启动 `claude` CLI；statusline 活跃时，15 分钟内的缓存直接作为按模型每周窗口的来源，同样不启动 CLI。无需网络请求、不占 OAuth 限流，Weekly Fable 与 extra usage 也随之出现；缓存属于其他账号或已过期时仍走 CLI → OAuth。文件按修改时间与大小判断是否重读
- **文件编辑统计按文件归属**：多文件补丁按各自的文件头计算增删行数，不再把行数平摊到各个文件，无法归属的行保持未知；新版 Codex CLI 通过 `exec` 调用 `tools.apply_patch` 所做的编辑只记录在 `FileChange` 项里，现在也计入（同一次编辑的 `apply_patch` 副本只算一次）；文件类型除扩展名外也按文件名识别清单、构建与工具配置、测试数据和文档（如 `requirements.txt`、`vite.config.ts`、`fixtures/`、`README`）。会话级统计改读带会话信息的实时日志行（包括已由归档代替的小时），已完成的小时不再被并成一个既没有编辑、也没有跑子代理的会话

### UI
- **弹窗最大高度 500 → 560**：5h 页同时展示两个提供方的窗口、credits 与 Codex reset 时间轴后内容超过 500px，末尾被固定在底部的页脚遮住；固定高度与滚动阈值的上限一并提高到 560（仍受屏幕尺寸比例约束）
- **页脚**：去掉 5h 页左下角时间戳上方的「N% used」/ 5h 费用一行（与上方限额条重复）；置底页脚补上与面板和顶栏相同的提供方底色（`--provider-bg`），不再比上方内容颜色偏淡
- **「Composition」卡片改为「File edits」**：注明比例是新增 + 删除行数的占比，不足 1% 显示 `<1%`；当期有会话没有编辑文件（调研、聊天）时，标出统计覆盖了几个会话、这些会话占多少费用（如 `from 3 of 8 sessions · 42% of cost`），不再让以调研为主的一天看起来全是写代码
- **滚动渐隐不再盖住页脚**：内容滚动时的渐隐改为画在置底页脚上方的一条带（取页脚自身的底色），滚到底时收起；支持滚动时间轴的系统上，顶栏下方也有一条随滚动出现的渐隐
- **远程设备设置重做**：更大的字号与间距，每个分区一句说明，主机显示为 `user@host`，测试失败时在行内给出原因，每个开关都有可读的无障碍标签；折叠时的 Sync All 改为真正的按钮；Test All 与 Sync All 并排，测试与同步进行时互相禁用

## v0.16.0 — macOS 27 兼容、饼图交互与性能修复

### 修复
- **macOS 27 左键点击菜单栏图标弹出菜单而不是面板**：tray-icon ≤ 0.24 在启动时把 NSMenu 挂在 NSStatusItem 上，而 macOS 27 在挂有菜单时不再把鼠标事件转发给托盘视图，导致 `show_menu_on_left_click(false)` 失效、`TrayIconEvent::Click` 不再触发。现在启动后把菜单从 status item 上摘下，仅在右键时临时挂回并弹出（与 tray-icon 0.25 的修复一致），左键恢复为直接显示 / 隐藏面板
- **饼图在类别之间切换时闪回 Total**：扇区之间的缝隙、圆环中央的空洞以及明细行之间的 4px 间距都不属于任何类别，鼠标从一个类别滑向相邻类别时会先经过这些无人接管的区域，悬停被立即清空，中心标签与高亮先闪回总计再切到新类别。现在圆环上叠加一层从圆心扇开、无缝覆盖整个圆盘的透明命中扇区（`pieHitAreas.ts`）承接鼠标事件，明细行改为以透明边框相接，指针在图内始终落在且仅落在一个类别上；离开扇区 / 行后仍保留 150ms 宽限（`Chart.svelte` 的 `PIE_LEAVE_DELAY_MS`，由 `utils/stickyHover.ts` 驱动）以覆盖圆环与列表之间的间隔，离开整个饼图区域仍立即回到总计
- **点击面板外 / 失焦后弹窗有时不再自动隐藏**：`set_dock_icon_visible`、`create_float_ball`、`suppress_next_auto_hide` 会在自己即将造成失焦前置一个「忽略下一次失焦」标记，但启动时应用 Dock 图标设置（以及恢复悬浮球）发生在弹窗尚未显示时，这次失焦永远不会到来，标记一直留到用户第一次点开弹窗再点到别处，把那次真正的关闭吞掉。现在该标记改为 `auto_hide::AutoHideGate`：弹窗未显示时拒绝置位，置位后 5s 未等到失焦即自动失效；失焦处理和托盘点击各记一条 info 日志，便于从 `backend.log` 追踪隐藏决策
- **Claude Code 工作时周期性 CPU 尖峰**：statusline 每次写入事件（活跃会话中每 1–8s 一次），2s 轮询都会对全部四个提供方刷新 rate limits，其中 Cursor 没有任何新鲜度门槛，每次都要 spawn `sqlite3` 读 IDE token 再请求 Cursor API（实测每个事件约 110–170ms），Kimi 每 5 分钟对已过期登录发一次注定失败的网络请求——即使这两个标签已在设置里关闭。现在后台刷新与 `get_rate_limits("all")` 只探测已启用的集成（`RateLimitSelection::enabled`，`+` 连接的作用域也按其列出的提供方解析），Cursor 与其他提供方一样有 300s 的最小重取间隔；`statusline-poll` 与 `rate-limits` 各多一条 `[PROFILE]` 日志，便于从 `backend.log` 看到每个事件的耗时拆分

### UI
- **图表悬停明细面板改为卷起**：鼠标离开柱状图后明细面板不再瞬间消失，而是保持行内容挂载、由 `disclosureMotion` 驱动高度卷起（展开 / 收起各 200ms，离开宽限 300→150ms）；`chart-hover` 事件附带 `durationMs`，窗口尺寸循环在动画期间按节流跟随内容高度并在结束时对齐到实测高度，不再追着 ResizeObserver 逐次重绘。手感可通过 `Chart.svelte` 的 `DETAIL_CONFIG` 调节
- **饼图明细列表隐藏滚动条**：列表在每次切换标签时重建，WebKit 每次都会在费用右侧短暂显示再隐藏滚动条，看起来像闪烁。现在与面板其余部分一样隐藏滚动条（仍可滚动），模型数超出 108px 列表高度时改为在底部淡出，滚动到底后淡出消失（`utils/scrollFade.ts` 设置 `data-more-below`）

## v0.15.0 — Kimi Code 集成

### 新增
- **Kimi Code 提供方**：新增 Kimi Code CLI 使用量追踪，递归解析 `~/.kimi-code/sessions/**/wire.jsonl`（及旧版 `~/.kimi/sessions`），支持 `$KIMI_DATA_DIR`（逗号分隔）覆盖
- **仅统计 turn-scoped 记录**：`usage.record` 中跳过 session-scoped 的累计记录，避免重复计数；同时兼容 camelCase 与 snake_case 字段
- **真实模型名**：从 Kimi `config.toml` 的 `display_name` 读取真实模型名（如 "K2.7 Coding"、"K3"），保持 model key 为 `kimi-for-coding` 以复用定价与图表配色；模型切换后无需重启即可刷新
- **Rate limits**：通过 `~/.kimi-code/credentials/kimi-code.json` 调用 `api.kimi.com/coding/v1/usages`，展示 weekly 与 5h 窗口，并接入托盘 / FloatBall 利用率条
- **Token 自动刷新**：Kimi access token 仅 15 分钟有效，过期或 API 返回 401 时自动用 `refresh_token` 向 `auth.kimi.com` 换新并原子写回 `kimi-code.json`（与 CLI 共用同一 token 链），不再持续报 401；refresh token 失效时提示重新登录并冷却 5 分钟
- **定价**：`pricing_fallback.json` 新增 `kimi-for-coding`（K2.7 Code）、`kimi-for-coding-highspeed` 与 `k3` 费率，cache 写入按 input 价计（Kimi 不单独收取 cache 写费）
- **UI**：新增 Kimi 标签页、官方 Kimi logo（LobeHub icons）与 violet 品牌配色（复用 `--kimi` 色板，含 dark/light/glass 变体）
- **All 视图跟随标签设置**：在 Settings → Header Tabs 关闭某个提供方后，All 面板（汇总、图表、模型列表、日历）与菜单栏费用立即排除该提供方，重新开启即恢复；后端以 `claude+kimi` 这类作用域字符串按启用集合聚合并缓存

### 修复
- **macOS 托盘弹窗高度变化**：改变高度时弹窗不再上下跳动——AppKit `setContentSize:` 固定的是左下角，改为在主线程用一次原子 `setFrame:` 固定顶边；切换到内容更少的标签时立即收缩，不再等鼠标离开；鼠标离开时一次性收缩，取消逐帧缩放动画，失焦时不再出现卡顿的折叠动画

### UI
- **Settings 折叠分组**：新增 `SettingsDisclosure`，按实测高度动画展开/收起（尊重 reduced-motion），Header Tabs / Models / Remote Devices / Tray 面板统一改用；Header Tabs 的 chip 改为带勾选标记的网格
- **Footer 固定**：主界面底部操作栏改为 sticky，滚动时保持可见

## v0.14.x — TzJ2006 fork releases (merged into main 2026-09)

Releases cut on [TzJ2006/TokenMonitor](https://github.com/TzJ2006/TokenMonitor) between v0.13.1 and this merge. Kimi support, the sticky footer and the Settings disclosure animation from main are retained; the fork's Claude rate-limit design replaces the OAuth Keychain pipeline.

### v0.14.2

- Claude rate limits now come from `claude -p "/usage"`, so they no longer disappear for an hour after Anthropic's abuse guard trips.
- Fixed the refresh loop ignoring its own cooldown, which kept re-arming that hour-long ban.
- Removed the macOS Keychain permission flow for Claude — the credentials file is read directly, with no prompt.

### v0.14.1

- Reorganized frontend window utilities, cross-layer tests, and native test resources.
- Removed the obsolete standalone profiler, retired no-op commands and settings, and removed the unused notification integration.
- Refreshed repository documentation and ignore rules to match the current project.

### v0.14.0

- Added JSON usage import and export, including Cursor usage and synchronized SSH devices.
- Added optional automatic export to a user-selected folder.
- Improved remote-device synchronization progress, caching, and settings controls.
- Reduced repeated log scanning with refresh-aware throttling and incremental cache invalidation.
- Added payload disk caching for faster cold starts and cache warm-up controls.
- Added selectable updater channels for the official project and compatible forks.
- Improved onboarding, autostart feedback, FloatBall rate-limit controls, and Windows tray behavior.

### v0.13.2 – v0.13.7

- Repaired Cursor usage display and range-aware remote caching; added a capped window-height mode.
- Fixed updater signing-key handling and allowed macOS updater artifacts without an Apple certificate.
- Kept `Cargo.lock` in sync during releases; improved Windows popover positioning and resize behavior.
- Added usage cache import and export, independent provider bars for FloatBall, and retired the Windows taskbar panel that could freeze the system tray.
- Included Cursor and freshly synchronized SSH data in exports; throttled expensive usage-log scans to the refresh interval.

## v0.13.1 — Settings 重构 + SSH 搜索扩展 + FloatBall 修复

### UI
- **Settings → Visibility 卡片**：Header Tabs / Models / Remote Devices 合并为单张 `.card`，每项显示 "x of y" 计数，折叠展开
- **Status Displays** 改用单 `.card`（移除 `.group`），预览图移至最顶端
- **FloatBall 预览修复**：移除 `.fb-ball` 的渐变圆圈背景，改为透明（与真实 FloatBall 一致）
- **Settings header** 添加 `box-shadow` 分隔头部与滚动内容
- **SSH hosts** 全部使用 toggle 滑块（移除 Add 按钮），未注册 host 首次开启时自动注册
- **Cost Alert / Model Change Stats** 放回 Display card

### SSH
- **远程搜索扩展**：Codex 搜索从固定 `~/.codex/sessions` 改为 glob `~/.codex*`，匹配所有 codex 变体目录
- **Sync 进度反馈**：逐 host 显示 "x of y servers connected"，完成后显示 "Finished syncing in Xs"

### 修复
- `fix(floatball)`: 速率利用率回退逻辑——当主窗口过期时，回退到任意未过期窗口（与主窗口行为统一）

## v0.12.3 — Visibility 合并 + 窗口尺寸记忆

### UI
- **Settings → Visibility 合并为单卡片**：`Provider` / `Model Visibility` / `SSH Hosts` 三个面板现在共享一张 card，视觉上与 `Display` 分组一致，行间用 `border-top` 分隔
- 修复折叠面板（Cursor / Permissions）收起时会漏出内部内容的问题——`grid-template-rows: 0fr/1fr` 方案在嵌套子组件根节点时 `:global(*)` 作用域不稳，回退到显式 `max-height` + `overflow: hidden`

### 启动体验
- **窗口尺寸记忆**：新增 `window_state.height` 字段持久化到 `settings.json`，启动时在 `loadInitialData()` 之前立刻把窗口恢复到上次关闭时的高度，消除"先小后大"的跳变
- **首帧 shrink 门控**：`resizeOrchestrator` 新增 `initialContentReady` 闸门，首次数据就绪前屏蔽所有 shrink 方向的 resize 请求；首帧渲染后再放闸并做一次同步修正
- `resizeOrchestrator` 新增 `onHeightApplied` 回调，每次 `set_window_size_and_align` 成功后节流 400ms 写回磁盘

## v0.12.2 — 模型家族过滤 + 图表排序

- `fix(usage)`: 按 model family 过滤跨集成聚合行，避免 Claude/Codex/Cursor 计费交叉污染
- `feat(ui)`: 统一模型名格式化并扩展品牌调色板
- `feat(chart)`: 按使用成本对图例模型排序
- `fix(ci)`: 移除 `config.rs` 中未用的 `AtomicBool/Ordering` 引用

## v0.12.1 — 签名与 CI 修复

- `fix(macos)`: 修复 Windows-only 代码路径中的 `SetWindowRgn` 导入路径
- `fix(ci)`: 使用平台相关的 SHA256SUMS 文件名，避免 release 资产冲突
- `fix(ci)`: 默认将 release 发布为非草稿
- `fix(ci)`: `cargo fmt` 应用到 `window.rs`
- `fix(ci)`: 移除 clippy 报出的多余 `return`

## v0.12.0 — Codex 速率限制 + View Transitions + SSH 加固

### 新功能
- 新增 Codex CLI 速率限制面板（`rate_limits/codex.rs`）
- 新增 View Transitions（`view-enter-right` / `view-enter-left` / `view-enter-fade`），在 settings / calendar / devices / single-device 之间切换时做滑入动画
- 新增 Skeleton loading 骨架屏（`HiddenModelsSettings` 等）
- 新增 `usage_access_enabled` 原子开关，首次启动通过 welcome card 显式授权后才开始解析本地日志

### 安全与正确性
- SSH alias 验证加固、缓存失效修正
- Windows 空白时区 / SHA256 / 磁盘 I/O 错误路径强化
- 应用内告警添加一键关闭按钮
- SSH 缓存改为流式读取，降低 Windows 上的内存峰值

## v0.11.1 — Cursor Rate Limits & Updater Signing Fixes

- 新增 Cursor IDE 速率限制支持（`rate_limits/cursor.rs`），通过 Cursor API 获取计划用量和支出限额
- 新增 `secrets/cursor.rs` 管理 Cursor access token（OS keyring 优先，文件回退）
- 修复 Windows/Linux 上 updater 签名密钥缺失时跳过签名的问题
- 修复 workflow 条件表达式中无效的 secrets 引用
- 修复通过 `GITHUB_ENV` 设置 updater 签名密钥

## v0.11.0 — Major Module Refactor & Dynamic Exchange Rates

- 大模块拆分重构（`float_ball` → `float_ball/mod.rs` + `layout.rs`）
- 新增动态汇率（`usage/exchange_rates.rs`，Frankfurter API，24h TTL 缓存）
- 新增 `usage/device_aggregation.rs` 远程设备数据聚合
- 新增 `usage/claude_parser.rs` Claude Code 专用深度解析器（含 change-event 分类和 subagent scope 检测）
- 新增 `usage/archive.rs` 持久化每小时聚合存储，防止日志删除导致数据丢失
- 新增 `usage/openrouter.rs` OpenRouter 动态定价

## v0.10.x — Permissions, Keychain Hardening, SSH Fixes

- 新增权限系统（`permissions/surfaces.ts`、`permissions/keychain.ts`、`PermissionDisclosure.svelte`）
- 新增首次启动欢迎卡片（`WelcomeCard.svelte`），含速率限制和自启动的 opt-in 开关
- macOS Keychain 读取切换到 Security.framework，避免旧版 Keychain 弹窗
- 一次性交互式 Keychain 提示（`feat(macos): one-time interactive Keychain prompt`）
- 硬化权限披露和 TCC 作用域修复
- SSH 远程设备去重修复、jq 依赖移除
- Claude 会话刷新和速率限制窗口修复

## v0.9.0 — Pie Chart & Capitalization Cleanup

- 新增饼图模式（`feat: add pie chart mode with model-share breakdown`）
- 标准化 section label 大小写

## v0.8.0 — Auto-Updater

- 完整的应用内自动更新系统
- 新增 `updater/` Rust 模块（state、persistence、scheduler）
- 新增 `stores/updater.ts` 前端 store
- 新增 `UpdateBanner.svelte` 应用内更新横幅
- 托盘图标红色 badge dot（更新可用时显示）
- OS 通知（每版本去重，6h 检查间隔，指数退避）
- Skip / Later / Update Now 操作
- CI/CD 更新：生成 `latest.json` manifest，构建 AppImage、NSIS updater 产物
- 新增 `docs/testing/auto-update.md` 手动测试矩阵

## v0.7.x — Cache Tiers, Fast Mode, SSH Archive

- Claude fast mode 作为独立模型支持（单独定价）
- 缓存层级数据管道暴露，统一缓存定价
- Web search 追踪
- SSH archive 更新
- 速率限制百分比系统统一

## v0.6.0 — Cross-Platform Architecture Overhaul

> 基准对比：[Michael-OvO/TokenMonitor](https://github.com/Michael-OvO/TokenMonitor) main 分支 (v0.5.0)
>
> 差异规模：158 files changed, +22,583 / -10,787

---

### 一、Rust 后端模块化重构

上游将所有 IPC 命令、速率限制、解析逻辑集中在少数大文件中。本 fork 按领域拆分为独立子模块，每个文件职责单一。

| 上游（monolithic） | 本 fork（modular） | 说明 |
|---|---|---|
| `commands.rs` (2189 行) | `commands/usage_query.rs` (1356 行) | 用量数据查询 |
| | `commands/calendar.rs` (488 行) | 日历热力图 |
| | `commands/config.rs` (177 行) | 设置持久化 |
| | `commands/tray.rs` (440 行) | 托盘标题/利用率 |
| | `commands/ssh.rs` (1058 行) | SSH 远程设备管理 |
| | `commands/float_ball.rs` (977 行) | 浮球悬浮窗状态 |
| | `commands/period.rs` (98 行) | 时间范围选择 |
| | `commands/logging.rs` (24 行) | 日志级别控制 |
| `rate_limits.rs` (1124 行) | `rate_limits/claude.rs` (303 行) | Claude OAuth + API |
| | `rate_limits/claude_cli.rs` (526 行) | CLI 探测（全平台） |
| | `rate_limits/codex.rs` (140 行) | Codex 会话解析 |
| | `rate_limits/http.rs` (257 行) | 共享 HTTP 客户端 |
| | `rate_limits/mod.rs` (125 行) | 模块入口 |
| `change_stats.rs` | `stats/change.rs` | 重命名 + 微调 |
| `subagent_stats.rs` | `stats/subagent.rs` | 重命名 + 接口优化 |
| `tray_render.rs` | `tray/render.rs` (含 126 行改动) | 托盘渲染升级 |
| `parser.rs` (根级) | `usage/parser.rs` | 移入 usage/ 模块 |
| `pricing.rs` (根级) | `usage/pricing.rs` (+85 行) | 移入 + 扩展定价 |
| `integrations.rs` (根级) | `usage/integrations.rs` | 移入 usage/ 模块 |
| _(不存在)_ | `usage/ccusage.rs` (986 行) | **新增**：Claude Code 专用解析器 |
| _(不存在)_ | `usage/litellm.rs` (331 行) | **新增**：LiteLLM 动态定价（24h TTL） |
| _(不存在)_ | `usage/ssh_remote.rs` (469 行) | **新增**：SSH 远程同步 + 缓存 |
| _(不存在)_ | `usage/ssh_config.rs` (485 行) | **新增**：SSH config 自动发现 |
| _(不存在)_ | `logging.rs` (108 行) | **新增**：tracing + rolling file appender |

**净新增 Rust 代码：~10,287 行（含重构迁移）**

---

### 二、跨平台支持（Windows + Linux）

上游仅支持 macOS。本 fork 实现了完整的 Windows 和 Linux 支持。

#### 新增平台模块 `platform/`

| 文件 | 行数 | 功能 |
|---|---|---|
| `platform/mod.rs` | 78 | 跨平台工具函数（`clamp_window_to_work_area` 等） |
| `platform/windows/taskbar.rs` | 585 | **Windows 任务栏面板**：GDI 嵌入式面板，位于应用列表和系统托盘之间 |
| `platform/windows/window.rs` | 263 | Windows 窗口定位，对齐任务栏 |
| `platform/macos/mod.rs` | 13 | macOS 特定代码 |
| `platform/linux/mod.rs` | 2 | Linux 入口（预留） |

#### 平台差异矩阵

| 功能 | macOS | Windows | Linux |
|---|---|---|---|
| 系统托盘 | 菜单栏 | 系统托盘 | 系统托盘 |
| 费用显示 | `set_title()` 文字 | Tooltip 悬浮 | Tooltip 悬浮 |
| 速率限制(Claude) | OAuth Keychain + API | CLI 探测 | CLI 探测 |
| 毛玻璃效果 | 可切换 | 不可用（不透明） | 不可用（不透明） |
| Dock 图标 | 可切换 | N/A | N/A |
| 自启动 | LaunchAgent | 注册表 | XDG autostart |
| 安装包 | DMG (签名+公证) | NSIS .exe | .deb |

#### 前端平台检测

- 新增 `src/lib/utils/platform.ts`：从 User Agent 检测 macOS/Windows/Linux，结果缓存
- UI 组件通过 `isMacOS()` 条件渲染 macOS 专属设置（毛玻璃、Dock 图标）
- `set_glass_effect`、`set_window_surface`、`set_dock_icon_visible` 在非 macOS 平台作为 noop 保留

---

### 三、FloatBall 浮球悬浮窗（全新功能）

一个独立的 always-on-top 可拖拽悬浮球，显示实时费用概览。

| 文件 | 类型 | 行数 |
|---|---|---|
| `float-ball.html` | HTML 入口 | 新增 |
| `src/float-ball.ts` | TS 入口 | 新增 |
| `src/lib/components/FloatBall.svelte` | Svelte 组件 | 473 |
| `src-tauri/src/commands/float_ball.rs` | Rust 后端 | 977 |
| `vite.config.ts` | 多入口配置 | +9 |

- 独立的 Vite 入口点（`rollupOptions.input` 多入口）
- 独立挂载目标 `#float-ball`，与主 `App.svelte` 窗口完全隔离
- 支持拖拽定位、展开/收起状态持久化

---

### 四、SSH 远程设备管理（全新功能）

通过 SSH 从远程机器抓取使用日志，统一合并到本地视图。

**后端：**

| 文件 | 行数 | 功能 |
|---|---|---|
| `usage/ssh_remote.rs` | 469 | 每主机同步状态跟踪 + 文件缓存 |
| `usage/ssh_config.rs` | 485 | 自动从 `~/.ssh/config` 发现主机 |
| `commands/ssh.rs` | 1058 | SSH 主机 CRUD + 同步操作 IPC |

**前端：**

| 文件 | 行数 | 功能 |
|---|---|---|
| `DevicesView.svelte` | 419 | 设备列表 + 统计概览 |
| `SingleDeviceView.svelte` | 205 | 单设备用量详情 |
| `SshHostsSettings.svelte` | 285 | SSH 设备管理设置 UI |
| `views/deviceStats.ts` + 测试 | 113 | 设备数据聚合 |

---

### 五、定价引擎增强

| 改进 | 说明 |
|---|---|
| LiteLLM 动态定价 | 新增 `usage/litellm.rs` (331 行)，从 LiteLLM API 获取实时价格，24h TTL 缓存 |
| Claude Code 专用解析 | 新增 `usage/ccusage.rs` (986 行)，独立于通用 parser 的 Claude Code 深度解析 |
| 定价表扩展 | `pricing.rs` +85 行，覆盖更多模型 |

---

### 六、前端架构重组

#### 目录结构变化

```
# 上游（扁平结构）
src/lib/
  traySync.ts, trayTitle.ts, footerView.ts, rateLimitsView.ts,
  windowAppearance.ts, calendar-utils.ts, rateLimitMonitor.ts

# 本 fork（按领域分目录）
src/lib/
  tray/sync.ts, tray/title.ts
  views/footer.ts, views/rateLimits.ts, views/rateLimitMonitor.ts, views/deviceStats.ts
  window/appearance.ts, window/sizing.ts
  utils/calendar.ts, utils/format.ts, utils/logger.ts, utils/platform.ts
  types/index.ts
```

#### 新增 / 重构组件

| 组件 | 行数 | 说明 |
|---|---|---|
| `HeaderTabsSettings.svelte` | 162 | Tab 头部设置（从 Settings 拆出） |
| `HiddenModelsSettings.svelte` | 200 | 模型过滤设置（从 Settings 拆出） |
| `ThemeSettings.svelte` | 163 | 主题设置（从 Settings 拆出） |
| `TrayConfigSettings.svelte` | 381 | 托盘配置（全新） |
| `SshHostsSettings.svelte` | 285 | SSH 主机管理（全新） |
| `DevicesView.svelte` | 419 | 设备视图（全新） |
| `SingleDeviceView.svelte` | 205 | 单设备视图（全新） |
| `FloatBall.svelte` | 473 | 浮球组件（全新） |
| `Settings.svelte` | 大幅瘦身 | 拆分为上述子组件 |

#### 删除

| 文件 | 说明 |
|---|---|
| `ResizeDebugOverlay.svelte` (190 行) | 移除调试组件 |
| `resizeDebug.ts` (211 行) + 测试 (145 行) | 移除调试工具 |

#### 新增工具

| 文件 | 行数 | 说明 |
|---|---|---|
| `resizeOrchestrator.ts` | 606 | 窗口大小调整编排器（替代 resizeDebug） |
| `uiStability.ts` | 54 | UI 稳定性工具 |
| `utils/logger.ts` | 54 | 前端日志通过 IPC 路由到 Rust 文件写入器 |
| `utils/platform.ts` | 38 | 平台检测 + 缓存 |
| `bootstrap.test.ts` | 49 | 启动流程测试 |

#### Store 增强

- `usage.ts`：+229 行，SSH 设备数据合并、payload 缓存优化
- `rateLimits.ts`：+17 行，per-provider 可配置刷新间隔
- `settings.ts`：+69 行，新增 SSH 主机配置、浮球状态等持久化字段
- `types/index.ts`：+91 行，SSH、FloatBall、设备统计等新类型定义

---

### 七、日志系统（全新）

| 文件 | 说明 |
|---|---|
| `src-tauri/src/logging.rs` (108 行) | `tracing` + rolling file appender，后端日志 |
| `src-tauri/src/commands/logging.rs` (24 行) | 运行时日志级别控制 IPC |
| `src/lib/utils/logger.ts` (54 行) | 前端日志通过 IPC 路由到同一 Rust 文件写入器 |

前后端日志统一写入平台 app-data 目录下的滚动日志文件，支持运行时动态调整日志级别。

---

### 八、构建系统 & CI/CD

#### 新增模块化构建系统 `build/`

| 文件 | 说明 |
|---|---|
| `build/index.mjs` | 构建入口 |
| `build/lib/cli.mjs` | CLI 参数解析 |
| `build/lib/platform.mjs` | 平台特定构建逻辑 |
| `build/lib/platform.test.mjs` | 构建脚本测试 |
| `build/lib/workflow.mjs` (297 行) | 构建工作流编排 |
| `build/config/tauri.{linux,macos,windows}.json` | 平台特定 Tauri 配置 |

#### CI 更新

- `.github/workflows/ci.yml`：适配跨平台构建矩阵
- `.github/workflows/release.yml`：新增 Windows NSIS / Linux .deb 构建流程

#### package.json 新增脚本

```json
"build:installers": "node build/index.mjs"
```

---

### 九、文档变更

| 变更 | 说明 |
|---|---|
| 新增 `docs/tutorial.md` (338 行) | 用户教程 |
| 新增 `docs/ecl/code-optimization.yaml` (376 行) | 工程变更记录 |
| 删除 6 个设计文档 (~4,480 行) | `change-stats-plan`、`subagent-stats-plan` 等设计文档移除（已完成实施） |

---

### 变更统计

| 类别 | 新增文件 | 新增行数 | 删除行数 |
|---|---|---|---|
| Rust 后端 | 23 | ~10,287 | ~3,548 |
| 前端组件/工具 | 15 | ~4,822 | ~1,623 |
| 构建系统 | 7 | ~536 | — |
| CI/CD | 2 (改) | ~102 | — |
| 文档 | 2 | ~714 | ~4,480 |
| **合计** | **~47 新文件** | **+22,583** | **-10,787** |
