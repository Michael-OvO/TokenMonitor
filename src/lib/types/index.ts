export const ALL_USAGE_PROVIDER_ID = "all";

export type UsageProvider = string;
export type RateLimitProviderId = string;
export type UsagePeriod = "5h" | "day" | "week" | "month" | "year";
export type DefaultPeriod = Exclude<UsagePeriod, "year">;
export type UsageSource = "parser" | "mixed";

export interface HeaderTabConfig {
  label: string;
  enabled: boolean;
}

export type HeaderTabs = Record<string, HeaderTabConfig>;

export interface UsagePayload {
  total_cost: number;
  total_tokens: number;
  session_count: number;
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cache_write_5m_tokens: number;
  cache_write_1h_tokens: number;
  web_search_requests: number;
  chart_buckets: ChartBucket[];
  model_breakdown: ModelSummary[];
  active_block: ActiveBlock | null;
  five_hour_cost: number;
  last_updated: string;
  from_cache: boolean;
  usage_source: UsageSource;
  usage_warning: string | null;
  /** English date bar text; `period_range` carries the dates for other languages. */
  period_label: string;
  /** Absent for the 5h view and for payloads cached by older builds. */
  period_range?: PeriodRange | null;
  has_earlier_data: boolean;
  change_stats: ChangeStats | null;
  subagent_stats: SubagentStats | null;
  project_stats?: ProjectUsage[] | null;
  /** chart_buckets split by project (`project:<root>`, `project:none`, `project:other`). */
  project_chart_buckets?: ChartBucket[] | null;
  /** Claude cost by log root; only when two or more profiles have usage. */
  profile_stats?: ProfileUsage[] | null;
  device_breakdown: DeviceSummary[] | null;
  device_chart_buckets: ChartBucket[] | null;
  provider_detected: boolean | null;
  cursor_loading?: boolean;
}

/** How a period's dates are written; mirrors `PeriodRangeKind` in `models.rs`. */
export type PeriodRangeKind = "day" | "span" | "month" | "year" | "range";

/** Inclusive local dates (`YYYY-MM-DD`) behind `UsagePayload.period_label`. */
export interface PeriodRange {
  kind: PeriodRangeKind;
  start: string;
  end: string;
}

export interface ChartBucket {
  label: string;
  sort_key?: string;
  total: number;
  segments: ChartSegment[];
}

export interface ChartSegment {
  model: string;
  model_key: string;
  cost: number;
  tokens: number;
  pricing_available?: boolean;
}

export interface ModelSummary {
  display_name: string;
  model_key: string;
  cost: number;
  tokens: number;
  pricing_available?: boolean;
  change_stats: ModelChangeSummary | null;
}

export interface KnownModel {
  display_name: string;
  model_key: string;
}

export interface ActiveBlock {
  cost: number;
  burn_rate_per_hour: number;
  projected_cost: number;
  is_active: boolean;
}

export interface ChangeStats {
  added_lines: number;
  removed_lines: number;
  net_lines: number;  // Can be negative — only signed integer field
  files_touched: number;
  change_events: number;
  write_events: number;
  code_lines_changed: number;
  docs_lines_changed: number;
  config_lines_changed: number;
  other_lines_changed: number;
  avg_lines_per_event: number | null;
  cost_per_100_net_lines: number | null;
  tokens_per_net_line: number | null;
  rewrite_ratio: number | null;
  churn_ratio: number | null;
  dominant_extension: string | null;
  // Conversations that edited files, out of all with usage in the period.
  edit_sessions: number;
  total_sessions: number;
  // Share (0..1) of the period's cost spent in those conversations; the
  // efficiency figures above are scoped to it. Null when edits can't be
  // tied to sessions.
  edit_cost_share: number | null;
}

export interface ModelChangeSummary {
  added_lines: number;
  removed_lines: number;
  net_lines: number;
  files_touched: number;
  change_events: number;
}

export interface ScopeModelUsage {
  display_name: string;
  model_key: string;
  cost: number;
  pricing_available?: boolean;
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cache_write_5m_tokens: number;
  cache_write_1h_tokens: number;
}

export interface ScopeUsageSummary {
  cost: number;
  tokens: number;
  input_tokens: number;
  output_tokens: number;
  cache_write_5m_tokens: number;
  cache_write_1h_tokens: number;
  cache_read_tokens: number;
  session_count: number;
  pct_of_total_cost: number | null;
  top_models: ScopeModelUsage[];
  added_lines: number;
  removed_lines: number;
}

export interface SubagentStats {
  main: ScopeUsageSummary;
  subagents: ScopeUsageSummary;
}

/** One conversation; subagent work is folded in (`subagent_cost`). */
export interface SessionUsage {
  key: string;
  title: string | null;
  cost: number;
  tokens: number;
  subagent_cost: number;
  last_active: string;
}

/** Claude/Codex cost by git repository; `path` null = no working directory. */
export interface ProjectUsage {
  path: string | null;
  name: string;
  cost: number;
  tokens: number;
  session_count: number;
  /** Costliest sessions only (up to 20). */
  sessions: SessionUsage[];
}

/** Where a Claude log root came from: listed in `CLAUDE_CONFIG_DIR`, the
 * default directories (one profile), or the headless OTel ledger. */
export type ProfileKind = "root" | "default" | "headless";

/** Claude cost by log root. `name` is set for `root` only. */
export interface ProfileUsage {
  kind: ProfileKind;
  name: string | null;
  /** Config directories behind the row (one per root). */
  paths: string[];
  cost: number;
  tokens: number;
  session_count: number;
}

export type AccordionToggleDetail = {
  durationMs: number;
  expanding: boolean;
  scope: "main" | "subagents" | "devices" | "projects";
};

/** Payload of the window-level `chart-hover` event the Chart dispatches when
 * its hover detail panel opens or closes. `durationMs` is how long the panel
 * animates its height; 0 means it changed at once (e.g. reduced motion). */
export type ChartHoverDetail = {
  active: boolean;
  durationMs: number;
};

export interface CalendarDay {
  day: number;
  cost: number;
}

export interface MonthlyUsagePayload {
  year: number;
  month: number;
  days: CalendarDay[];
  total_cost: number;
  usage_source: UsageSource;
  usage_warning: string | null;
}

// ── Rate limits ──

export interface RateLimitWindow {
  windowId: string;
  label: string;
  utilization: number;
  resetsAt: string | null;
  /** Window length when the vendor reports it (Codex, Kimi, Antigravity). */
  windowMinutes?: number;
  /** Dollar size of the pool when the vendor states it (Cursor API pool). */
  budgetUsd?: number;
  /** Worked out from tracked spend and the learned plan budget, not read
   * from the vendor (`plan_budget::estimate_claude`). */
  estimated?: boolean;
}

/** Mirrors `rate_limits::ClaudeSignIn`. */
export interface ClaudeSignIn {
  cliFound: boolean;
  /** The CLI found is the copy bundled with the Claude desktop app. */
  desktopBundled: boolean;
  /** null when that cannot be told (no CLI, or one without `auth status`). */
  signedIn: boolean | null;
}

/** Mirrors `plan_budget::PlanBudget`. */
export interface PlanBudget {
  /** Local spend since the window started. */
  spend: number;
  /** Per-model budget for a full window, learned from single-model stretches. */
  models: { model: string; usd: number; lowUsd: number; highUsd: number }[];
  /** Meter rise this window that tracked spend does not explain. */
  untracked?: { points: number; share: number } | null;
}

export interface ExtraUsageInfo {
  isEnabled: boolean;
  monthlyLimit: number;
  usedCredits: number;
  utilization: number | null;
}

export interface CreditsInfo {
  balance: number | null;
  hasCredits: boolean;
  unlimited: boolean;
  /** Usage-limit resets still redeemable (Codex); null when not reported. */
  usageLimitResets: UsageLimitResets | null;
}

export interface UsageLimitResets {
  /** Count reported by the provider; the list may be shorter. */
  available: number;
  /** Still-available resets, soonest expiry first. */
  resets: UsageLimitReset[];
}

export interface UsageLimitReset {
  title: string | null;
  grantedAt: string | null;
  expiresAt: string | null;
}

export interface ProviderRateLimits {
  provider: string;
  planTier: string | null;
  windows: RateLimitWindow[];
  extraUsage: ExtraUsageInfo | null;
  credits: CreditsInfo | null;
  stale: boolean;
  error: string | null;
  retryAfterSeconds: number | null;
  cooldownUntil: string | null;
  fetchedAt: string;
}

/** The last early reset a vendor announced (`announced_resets.rs`). */
export interface AnnouncedReset {
  announcedAt: string;
  /** Set for a reset each user has to claim: the last moment to do so. */
  claimBy: string | null;
}

/** A provider's last announced reset, while worth showing, and the tracker's
 * odds of another within `days`. */
export interface ResetStatus {
  reset: AnnouncedReset | null;
  odds: { percent: number; days: number } | null;
}

export interface ResetWatch {
  resetChance24hPercent: number;
  resetChance48hPercent: number;
  confidence: string;
  observedAt: string;
  expiresAt: string;
}

/** The limits of a Claude account besides the main one (`claude_profiles.rs`). */
export interface ClaudeProfileLimits {
  name: string;
  path: string;
  rateLimits: ProviderRateLimits;
}

export type RateLimitsPayload =Record<RateLimitProviderId, ProviderRateLimits | null>;

export type BarDisplay = 'off' | 'single' | 'both' | 'custom';
export type PercentageFormat = 'compact' | 'verbose';
export type CostPrecision = 'whole' | 'full';

export interface TrayConfig {
  barDisplay: BarDisplay;
  barProvider: RateLimitProviderId;
  /** Providers shown as bars on the menu-bar / tray icon. */
  barProviders: RateLimitProviderId[];
  /** Providers shown as bars on the floating ball. Kept separate from
   * `barProviders` so the tray and the floating ball can be configured
   * independently. */
  floatBallBarProviders: RateLimitProviderId[];
  showPercentages: boolean;
  percentageFormat: PercentageFormat;
  showCost: boolean;
  costPrecision: CostPrecision;
  /** The face in the tray icon; off leaves the bars, or on macOS the title, alone. */
  showIcon: boolean;
}

export interface StatusWidgetSummary {
  config: TrayConfig;
  totalCost: number;
  claudeUtil: number | null;
  codexUtil: number | null;
  cursorUtil: number | null;
  kimiUtil: number | null;
  geminiUtil: number | null;
  title: string;
  /**
   * `totalCost` already rendered in the user's currency by the backend. The
   * float ball is a separate webview with no settings store of its own, so it
   * cannot convert this itself — see `src-tauri/src/usage/money.rs`.
   */
  costText: string;
}

// ── SSH / Device usage ──

export interface SshHostInfo {
  alias: string;
  hostname: string;
  user: string | null;
  port: number;
}

export interface SshHostConfig {
  alias: string;
  enabled: boolean;
  include_in_stats?: boolean;
}

export interface RemoteDeviceIncludeConfig {
  alias: string;
  include_in_stats: boolean;
}

export interface SshHostStatus {
  alias: string;
  enabled: boolean;
  lastSync: string | null;
  lastError: string | null;
  entryCount: number;
  remoteTz: string | null;
}

export interface SshTestResult {
  success: boolean;
  message: string;
  durationMs: number;
}

export interface SshSyncResult {
  testSuccess: boolean;
  testMessage: string;
  testDurationMs: number;
  recordsSynced: number;
  diagnostic: string | null;
}

export interface DeviceModelSummary {
  display_name: string;
  model_key: string;
  cost: number;
  tokens: number;
  pricing_available?: boolean;
}

export interface DeviceSummary {
  device: string;
  total_cost: number;
  total_tokens: number;
  model_breakdown: DeviceModelSummary[];
  is_local: boolean;
  status: "online" | "offline" | "syncing" | "error";
  last_synced: string | null;
  error_message: string | null;
  cost_percentage: number;
  include_in_stats: boolean;
  remote_tz: string | null;
}

export interface DeviceUsagePayload {
  devices: DeviceSummary[];
  total_cost: number;
  chart_buckets: ChartBucket[];
  last_updated: string;
  period_label: string;
}

export type ChartSegmentMode = "model" | "device";

export type FloatBallExpandDirection = "left" | "right";

export interface RateLimitRequestState {
  loading: boolean;
  loaded: boolean;
  error: string | null;
  deferredUntil: string | null;
}

export interface RateLimitProviderMonitorState extends RateLimitRequestState {
  failureStreak: number;
  lastAttemptAt: string | null;
  lastSuccessAt: string | null;
}

export type RateLimitsMonitorState = Record<RateLimitProviderId, RateLimitProviderMonitorState>;

/** Mirrors `usage::claude_otel_setup::OtelSetupState`. */
export type ClaudeOtelSetupState =
  | { state: "on" }
  | { state: "off" }
  | { state: "conflict"; key: string; value: string };

/** Mirrors `usage::claude_otel::ClaudeOtelStatus` (Rust). */
export interface ClaudeOtelStatus {
  port: number;
  listening: boolean;
  bindError: string | null;
  eventsReceived: number;
  lastEventAt: string | null;
  ledgerDir: string | null;
}
