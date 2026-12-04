<script lang="ts">
  import {
    formatRateLimitUtilizationLabel,
    getRateLimitIdleSummary,
    isRateLimitProvider,
  } from "../providerMetadata.js";
  import { formatCost, formatCostRange, formatCreditAmount, formatDuration, formatRetryIn } from "../utils/format.js";
  import {
    currentRateLimitWindows,
    estimateNotice,
    isClaudeSignedOut,
    providerHasActiveCooldown,
    providerRateLimitViewState,
    rateLimitWindowResetLabel,
    resetTimelineLayout,
  } from "../views/rateLimits.js";
  import type { CreditsInfo, PlanBudget, ProviderRateLimits, RateLimitWindow, ResetWatch } from "../types/index.js";
  import { settings } from "../stores/settings.js";
  import { invoke } from "@tauri-apps/api/core";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { untrack } from "svelte";
  import { budgetAsks, budgetRange, untrackedLabel, untrackedTitle, windowSpan, windowStart, type BudgetAsk } from "../views/planBudget.js";
  import { activeResetForecast, planToday, startOfLocalDay, type DailyPlan } from "../views/dailyQuota.js";
  import { popoverVisible } from "../visibility.js";
  import { fetchRateLimits } from "../stores/rateLimits.js";
  import ResetTimeline from "./ResetTimeline.svelte";

  interface Props {
    providerLabel?: string;
    rateLimits: ProviderRateLimits;
  }
  let { providerLabel, rateLimits }: Props = $props();

  // Plan budget per provider and windowId; refetched when a new reading
  // arrives, not each time the page sets the same one again. Keyed by provider
  // too: providers share window ids ("five_hour"), and this instance may be
  // handed another provider's limits.
  let budgets = $state<Record<string, PlanBudget>>({});
  const budgetKey = (provider: string, windowId: string) => `${provider}:${windowId}`;
  let asks = $derived(budgetAsks(rateLimits));
  $effect(() => {
    // Hidden bars need no IPC and must not renew their backend refresh jobs.
    // Showing the popover requests the current reading immediately.
    if (!$popoverVisible) return;
    const { provider, asks: bars } = JSON.parse(asks) as { provider: string; asks: BudgetAsk[] };
    let cancelled = false;
    for (const { windowId, since } of bars) {
      const key = budgetKey(provider, windowId);
      invoke<PlanBudget | null>("get_plan_budget", { provider, windowId, since })
        .then((b) => { if (b && !cancelled) budgets = { ...budgets, [key]: b }; })
        .catch(() => {});
    }
    return () => { cancelled = true; };
  });

  // Claude Code signed out: its own browser sign-in, run from here.
  let notice = $derived(estimateNotice(rateLimits));
  let signedOut = $derived(isClaudeSignedOut(rateLimits));
  let signingIn = $state(false);
  let signInError = $state<string | null>(null);
  async function signIn() {
    if (signingIn) return;
    signingIn = true;
    signInError = null;
    try {
      // The backend takes and stores the first reading; this only reads it.
      await invoke("sign_in_claude_code");
      await fetchRateLimits("claude");
    } catch (e) {
      signInError = String(e);
    } finally {
      signingIn = false;
    }
  }
  const signInTitle = "Opens Claude Code's sign-in in your browser. Same as running `claude auth login`; works when you use Claude Code only from the desktop app.";

  let resetWatch = $state<ResetWatch | null>(null);
  let currentResetWatch = $derived.by(() => {
    void refreshTick;
    return rateLimits.provider === "codex" && $settings.codexResetWatch
      ? activeResetForecast(resetWatch, new Date()) : null;
  });
  $effect(() => {
    const ask = rateLimits.provider === "codex" && $settings.codexResetWatch;
    void rateLimits.fetchedAt;
    void refreshTick;
    if (!ask) {
      resetWatch = null;
      return;
    }
    if (!$popoverVisible) return;
    let cancelled = false;
    invoke<ResetWatch | null>("get_codex_reset_watch")
      .then((w) => { if (!cancelled) resetWatch = w; })
      .catch(() => { if (!cancelled) resetWatch = null; });
    return () => { cancelled = true; };
  });

  function resetWatchTitle(w: ResetWatch): string {
    const observed = new Date(w.observedAt).toLocaleString();
    return `Community reset forecast: ${w.resetChance24hPercent}% within 24h, ${w.resetChance48hPercent}% within 48h of ${observed}. Confidence: ${w.confidence}. An estimate, not an announcement. Daily recommendations account for this forecast; unavailable or expired forecasts use the normal plan.`;
  }

  function budgetFor(w: RateLimitWindow): PlanBudget | undefined {
    return budgets[budgetKey(rateLimits.provider, w.windowId)];
  }

  function budgetLabel(w: RateLimitWindow): string {
    const span = windowSpan(rateLimits.provider, w);
    const range = span && budgetRange(rateLimits.provider, w, budgetFor(w), rateLimits.windows);
    return range ? `${formatCostRange(...range)} / ${span.unit}` : "";
  }

  // "Opus 4.1 $900, Sonnet 4.5 $2,500" when per-model budgets are known.
  function budgetTitle(w: RateLimitWindow): string {
    if (w.budgetUsd) return "Included in the plan";
    const models = budgetFor(w)?.models ?? [];
    if (models.length === 0) return "Plan budget at API prices (rough until more usage is recorded)";
    return models.map((m) => `${m.model} ${formatCostRange(m.usd, m.usd)}`).join(", ");
  }

  /** Credits sit in the header as a pill, like the plan, so they do not cost a row. */
  function creditsLabel(credits: CreditsInfo): string {
    if (credits.unlimited) return "Unlimited credits";
    // Claude's usage credits are a USD balance; Codex counts credits.
    if (credits.balance != null && rateLimits.provider === "claude") return `${formatCost(credits.balance)} credits`;
    if (credits.balance != null) return `${Math.round(credits.balance).toLocaleString()} credits`;
    return credits.hasCredits ? "Credits available" : "No credits";
  }

  // Refresh "Resets in", pace and the reset timeline every 30s while shown, and at once on show.
  let refreshTick = $state(0);
  let resetTimeline = $derived.by(() => {
    void refreshTick;
    return resetTimelineLayout(rateLimits.credits?.usageLimitResets);
  });
  $effect(() => {
    if (!$popoverVisible) return;
    refreshTick = untrack(() => refreshTick) + 1;
    const interval = setInterval(() => { refreshTick += 1; }, 30_000);
    return () => clearInterval(interval);
  });

  let visibleWindows = $derived.by(() => {
    void refreshTick;
    return currentRateLimitWindows(rateLimits, Date.now());
  });
  let viewState = $derived.by(() => {
    void refreshTick;
    return providerRateLimitViewState(rateLimits, Date.now());
  });
  let hasActiveCooldown = $derived.by(() => {
    void refreshTick;
    return providerHasActiveCooldown(rateLimits, Date.now());
  });

  function utilizationColor(pct: number): string {
    // Use the provider accent for everything; only signal severity through
    // opacity so the bar reads as one calm color family instead of a
    // stoplight. The very-high band shifts to a desaturated alert tone.
    if (pct >= 90) return "var(--alert, #B05A52)";
    return "var(--accent)";
  }

  function utilizationFillOpacity(pct: number): number {
    if (pct >= 90) return 0.95;
    if (pct >= 50) return 0.85;
    return 0.7;
  }

  function resetsIn(isoString: string | null): string {
    void refreshTick;
    return rateLimitWindowResetLabel(rateLimits, isoString);
  }

  // Multi-day bars (weekly, Cursor's monthly) pace against today's plan instead
  // of elapsed time. The plan starts at local midnight (or the window start, if
  // later) from the meter reading then, fetched once per bar and day.
  const DAY_MINUTES = 1440;
  let startReadings = $state<Record<string, number | null>>({});

  function planAnchor(w: RateLimitWindow): { key: string; anchor: Date; fresh: boolean } | null {
    const span = windowSpan(rateLimits.provider, w);
    if (!w.resetsAt || !span || span.minutes <= DAY_MINUTES) return null;
    const dayStart = startOfLocalDay(new Date());
    const start = windowStart(w.resetsAt, span);
    const fresh = start >= dayStart; // window began today, from zero
    const anchor = fresh ? start : dayStart;
    return { key: `${rateLimits.provider}:${w.windowId}:${w.resetsAt}:${dayStart.getTime()}`, anchor, fresh };
  }

  $effect(() => {
    void refreshTick;
    const provider = rateLimits.provider;
    if (!$popoverVisible || !$settings.showDailyPlan) return;
    for (const w of visibleWindows) {
      const a = planAnchor(w);
      if (!a || a.fresh || a.key in untrack(() => startReadings)) continue;
      startReadings = { ...untrack(() => startReadings), [a.key]: null };
      invoke<number | null>("get_meter_reading_at", { provider, windowId: w.windowId, resetsAt: w.resetsAt, at: a.anchor.toISOString() })
        .then((u) => { startReadings = { ...startReadings, [a.key]: u }; })
        .catch(() => {});
    }
  });

  function weeklyPlan(w: RateLimitWindow): DailyPlan | null {
    void refreshTick;
    const a = $settings.showDailyPlan ? planAnchor(w) : null;
    if (!a || !w.resetsAt) return null;
    const start = a.fresh ? 0 : startReadings[a.key];
    if (start == null) return null;
    return planToday({
      startUtilization: start,
      utilization: w.utilization,
      resetsAt: new Date(w.resetsAt),
      anchor: a.anchor,
      capPercent: $settings.dailyQuotaCapPercent,
      resetForecast: currentResetWatch,
    });
  }

  function planTitle(plan: DailyPlan): string {
    const pct = (v: number) => `${Math.round(v * 10) / 10}%`;
    return `Recommended today: ${pct(plan.targetPercent)} of this limit. Used today: ${pct(plan.usedTodayPercent)}.`;
  }

  function paceDelta(w: RateLimitWindow, windowHours: number): number | null {
    void refreshTick;
    if (!w.resetsAt) return null;
    const resetMs = new Date(w.resetsAt).getTime();
    const now = Date.now();
    const remainingMs = resetMs - now;
    if (remainingMs <= 0) return null;
    const totalMs = windowHours * 3_600_000;
    const elapsedMs = totalMs - remainingMs;
    if (elapsedMs <= 0) return null;
    return (elapsedMs / totalMs) * 100 - w.utilization;
  }

  function paceLabel(w: RateLimitWindow, windowHours: number): string {
    const delta = paceDelta(w, windowHours);
    if (delta === null) return "";
    const abs = Math.abs(Math.round(delta));
    if (abs < 2) return "on pace";
    if (delta > 0) return `${abs}% under`;
    return `${abs}% over`;
  }

  function etaToLimit(w: RateLimitWindow, windowHours: number): string {
    void refreshTick;
    if (w.utilization <= 0 || w.utilization >= 95) return "";
    if (!w.resetsAt) return "";
    const resetMs = new Date(w.resetsAt).getTime();
    const now = Date.now();
    const remainingMs = resetMs - now;
    if (remainingMs <= 0) return "";
    const totalMs = windowHours * 3_600_000;
    const elapsedMs = totalMs - remainingMs;
    if (elapsedMs < 60_000) return ""; // need at least 1 min of history
    const etaMs = ((100 - w.utilization) * elapsedMs) / w.utilization;
    // Only warn if you'll exhaust before the window resets
    if (etaMs >= remainingMs || etaMs < 300_000) return "";
    return `limit in ~${formatDuration(etaMs)}`;
  }

  function paceColor(w: RateLimitWindow, windowHours: number): string {
    const delta = paceDelta(w, windowHours);
    if (delta === null || Math.abs(delta) < 2) return "var(--t3)";
    // Pace badges share the same calm palette as the bars themselves —
    // no traffic-light yellow.
    return "var(--t2)";
  }

  // 0 = unknown length, which turns pace and ETA off instead of guessing.
  function windowHours(w: RateLimitWindow): number {
    return (windowSpan(rateLimits.provider, w)?.minutes ?? 0) / 60;
  }

  function utilizationLabel(pct: number): string {
    if (isRateLimitProvider(rateLimits.provider)) {
      return formatRateLimitUtilizationLabel(rateLimits.provider, pct);
    }
    return `${pct}%`;
  }

  function emptySummary(): string {
    void refreshTick;
    const retryLabel = formatRetryIn(rateLimits.cooldownUntil);
    if (viewState === "error") {
      const base = rateLimits.error ?? "Unable to load rate limits right now.";
      return retryLabel ? `${base} ${retryLabel}.` : base;
    }
    if (viewState === "idle") {
      if (isRateLimitProvider(rateLimits.provider)) {
        return getRateLimitIdleSummary(rateLimits.provider);
      }
      return "Usage is being recorded, but this integration has not emitted rate-limit metadata yet.";
    }
    return "No active rate limit windows were returned for this provider.";
  }
</script>

<div class="ub">
  {#if providerLabel}
    <div class="ub-provider">
      <span class="ub-provider-name">{providerLabel}</span>
      {#if rateLimits.planTier}
        <span class="ub-plan">{rateLimits.planTier}</span>
      {/if}
      {#if rateLimits.credits}
        <span class="ub-plan">{creditsLabel(rateLimits.credits)}</span>
      {/if}
    </div>
  {/if}

  {#if currentResetWatch}
    <div class="ub-watch" title={resetWatchTitle(currentResetWatch)}>
      <span>Reset: 24h {currentResetWatch.resetChance24hPercent}%, 48h {currentResetWatch.resetChance48hPercent}%, {currentResetWatch.confidence}</span>
      <a href="https://codex-reset.com/" onclick={(event) => { event.preventDefault(); void openUrl("https://codex-reset.com/").catch(() => {}); }}>Data: codex-reset.com</a>
    </div>
  {/if}

  {#if notice && viewState === "ready"}
    <div class="ub-estimate" title="No live limit reading. Each bar is the last real reading plus the spend since, priced at the budget TokenMonitor learned for each model.">
      <span class="ub-estimate-text">{notice}</span>
      {#if signedOut}
        <button type="button" class="ub-signin" disabled={signingIn} title={signInTitle} onclick={signIn}>
          {signingIn ? "Waiting for browser…" : "Sign in"}
        </button>
      {/if}
    </div>
    {#if signInError}<div class="ub-signin-error">{signInError}</div>{/if}
  {/if}

  {#if viewState === "ready"}
    {#each visibleWindows as w, i}
      {@const hours = windowHours(w)}
      {@const budget = budgetLabel(w)}
      {@const plan = weeklyPlan(w)}
      {@const pace = plan ? "" : paceLabel(w, hours)}
      {@const tickAt = plan ? Math.min(w.utilization - plan.usedTodayPercent + plan.targetPercent, 100) : 0}
      {@const eta = etaToLimit(w, hours)}
      {@const details = [w.estimated ? "Estimated from tracked spend" : "", budget, budget ? budgetTitle(w) : "", plan ? planTitle(plan) : "", eta, resetsIn(w.resetsAt)].filter(Boolean).join("\n")}
      <div class="ub-row" title={details}>
        <div class="ub-head">
          <span class="ub-label">{w.label}</span>
          <div class="ub-head-right">
            {#if pace}
              <span
                class="ub-pace-badge"
                style="color: {paceColor(w, hours)}"
              >{pace}</span>
            {/if}
            <span class="ub-val" class:stale={rateLimits.stale} class:estimated={w.estimated}>{w.estimated ? "~" : ""}{utilizationLabel(w.utilization)}</span>
          </div>
        </div>
        <div class="ub-track">
          <div
            class="ub-fill"
            style="width: {Math.min(w.utilization, 100)}%; background: {utilizationColor(w.utilization)}; opacity: {utilizationFillOpacity(w.utilization)}; --bar-delay: {i * 0.09 + 0.04}s;"
          ></div>
          {#if plan}
            <!-- Where today's recommended use ends: today's start reading + today's target. -->
            <div class="ub-plan-tick" style="left: {tickAt}%"></div>
          {/if}
        </div>
        {#if plan}
          <!-- One line: the label sits under the tick, and one short item takes the
               other half (under ~35%, so they never meet); the rest moves to the tooltip. -->
          <div
            class="ub-sub"
            class:ub-sub-end={tickAt < 50}
          >
            <span class="ub-plan-label" style="left: {Math.min(Math.max(tickAt, 10), 90)}%">Recommended</span>
            {#if eta}
              <span class="ub-eta" style="color: {utilizationColor(w.utilization)}">{eta}</span>
            {:else}
              {resetsIn(w.resetsAt)}
            {/if}
          </div>
        {:else}
        <div class="ub-sub ub-facts">
          {#if eta}
            <span class="ub-eta" style="color: {utilizationColor(w.utilization)}">{eta}</span>
          {/if}
          {#if resetsIn(w.resetsAt)}
            <span>{resetsIn(w.resetsAt)}</span>
          {/if}
          {#if budget}
            <span>{budget}</span>
          {/if}
        </div>
        {/if}
        {#if untrackedLabel(budgetFor(w))}
          <div class="ub-untracked" title={untrackedTitle(rateLimits.provider, budgetFor(w), $settings.claudeOtelEnabled)}>
            {untrackedLabel(budgetFor(w))}
          </div>
        {/if}
      </div>
    {/each}
  {:else}
    <div class="ub-empty" class:error={viewState === "error"}>
      <div class="ub-empty-title">
        {#if viewState === "error" && hasActiveCooldown}
          Rate-limited
        {:else if viewState === "error"}
          Rate limits unavailable
        {:else if viewState === "idle"}
          No current usage
        {:else}
          No rate limit data
        {/if}
      </div>
      <div class="ub-empty-text">{emptySummary()}</div>
      {#if signedOut}
        <div class="ub-empty-actions">
          <button type="button" class="ub-signin" disabled={signingIn} title={signInTitle} onclick={signIn}>
            {signingIn ? "Waiting for browser…" : "Sign in to Claude Code"}
          </button>
        </div>
        {#if signInError}<div class="ub-signin-error">{signInError}</div>{/if}
      {/if}
    </div>
  {/if}

  {#if rateLimits.extraUsage?.isEnabled}
    <div class="ub-row">
      <div class="ub-head">
        <span class="ub-label">{rateLimits.provider === "cursor" ? "On-demand" : "Extra Usage"}</span>
        <span class="ub-val">{formatCreditAmount(rateLimits.extraUsage.usedCredits)} / {formatCreditAmount(rateLimits.extraUsage.monthlyLimit)}</span>
      </div>
      <div class="ub-track">
        <div
          class="ub-fill"
          style="width: {Math.min((rateLimits.extraUsage.utilization ?? 0), 100)}%; background: {utilizationColor(rateLimits.extraUsage.utilization ?? 0)}; opacity: {utilizationFillOpacity(rateLimits.extraUsage.utilization ?? 0)}; --bar-delay: {rateLimits.windows.length * 0.09 + 0.04}s;"
        ></div>
      </div>
      <div class="ub-sub">{rateLimits.provider === "cursor" ? "On-demand spend limit" : "Monthly overuse budget"}</div>
    </div>
  {/if}

  {#if resetTimeline}
    <div class="ub-row">
      <div class="ub-head">
        <span class="ub-label">Resets</span>
        <span class="ub-val">
          {resetTimeline.available} available{#if resetTimeline.nextLeftLabel}<span class="ub-val-dim">next in {resetTimeline.nextLeftLabel}</span>{/if}
        </span>
      </div>
      {#if resetTimeline.markers.length > 0}
        <ResetTimeline layout={resetTimeline} />
      {/if}
    </div>
  {/if}
</div>

<style>
  .ub {
    padding: 10px 14px 6px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    animation: fadeUp var(--t-slow) var(--ease-out) both .09s;
  }
  .ub-provider {
    display: flex;
    align-items: baseline;
    gap: 6px;
  }
  .ub-provider-name {
    font: 600 10px/1 system-ui, sans-serif;
    color: var(--t2);

      }
  .ub-plan {
    font: 400 9px/1 system-ui, sans-serif;
    color: var(--t3);
    background: var(--surface-2);
    padding: 2px 5px;
    border-radius: 3px;
  }
  .ub-watch {
    display: flex;
    align-items: baseline;
    gap: 6px;
    align-self: flex-start;
    max-width: 100%;
    white-space: nowrap;
    margin-bottom: 4px;
    font: 500 8.5px/1.4 system-ui, sans-serif;
    color: var(--t2);
    background: var(--surface-2);
    padding: 3px 6px;
    border-radius: 3px;
    cursor: help;
  }
  .ub-watch span { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
  .ub-watch a { flex-shrink: 0; color: inherit; }
  .ub-row {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .ub-head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 10px;
  }
  .ub-head-right {
    flex-shrink: 0;
    display: flex;
    align-items: baseline;
    gap: 5px;
  }
  .ub-pace-badge {
    font: 500 9px/1 system-ui, sans-serif;
    font-variant-numeric: tabular-nums;
  }
  .ub-label {
    font: 500 11px/1 system-ui, sans-serif;
    color: var(--t1);
  }
  .ub-val {
    font: 500 11px/1 system-ui, sans-serif;
    color: var(--t1);
    font-variant-numeric: tabular-nums;
  }
  .ub-val.stale {
    opacity: 0.55;
  }
  .ub-val.estimated {
    color: var(--t2);
  }
  .ub-estimate {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    margin-bottom: 4px;
    font: 500 8.5px/1.4 system-ui, sans-serif;
    color: var(--t2);
    background: var(--surface-2);
    padding: 3px 6px;
    border-radius: 3px;
    cursor: help;
  }
  .ub-estimate-text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ub-signin {
    flex-shrink: 0;
    font: 500 9px/1.4 system-ui, sans-serif;
    color: var(--t1);
    background: var(--surface-hover, var(--surface-2));
    border: 1px solid var(--border, rgba(127, 127, 127, 0.3));
    border-radius: 3px;
    padding: 1px 6px;
    cursor: pointer;
  }
  .ub-signin:disabled {
    cursor: default;
    opacity: 0.6;
  }
  .ub-empty-actions {
    margin-top: 6px;
  }
  .ub-signin-error {
    margin-top: 3px;
    font: 400 9px/1.4 system-ui, sans-serif;
    color: var(--t3);
  }
  .ub-val-dim {
    margin-left: 0.4em;
    color: var(--t3);
    font-weight: 400;
  }
  .ub-track {
    position: relative;
    height: 6px;
    background: var(--surface-2);
    border-radius: 3px;
    overflow: hidden;
  }
  .ub-fill {
    position: absolute;
    top: 0; left: 0; height: 100%;
    border-radius: 3px;
    overflow: hidden;
    transform-origin: left center;
    transition: width var(--t-slow) var(--ease-out), box-shadow var(--t-fast) ease;
    animation: hBarGrow var(--t-slow) var(--ease-out) both;
    animation-delay: var(--bar-delay, 0s);
  }
  .ub-plan-tick {
    position: absolute;
    top: 0; bottom: 0;
    width: 2px;
    margin-left: -1px;
    background: var(--t2);
    border-radius: 1px;
  }
  .ub-plan-label {
    position: absolute;
    top: 0;
    transform: translateX(-50%);
    white-space: nowrap;
  }
  .ub-sub-end {
    text-align: right;
  }
  @keyframes hBarGrow {
    from { transform: scaleX(0); }
    to   { transform: scaleX(1); }
  }
  /* Shimmer overlay removed — read calmer without the white sheen flash. */
  .ub-sub {
    position: relative;
    font: 400 9px/1 system-ui, sans-serif;
    color: var(--t3);
  }
  /* Facts spread over the row, so spacing alone separates them. */
  .ub-facts {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 3px 10px;
    white-space: nowrap;
  }
  .ub-untracked {
    margin-top: 2px;
    font: 400 9px/1.3 system-ui, sans-serif;
    color: #E8A060;
  }
  .ub-eta {
    font-weight: 500;
  }
  .ub-empty {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 8px 0 2px;
  }
  .ub-empty-title {
    font: 500 11px/1 system-ui, sans-serif;
    color: var(--t1);
  }
  .ub-empty-text {
    font: 400 9px/1.35 system-ui, sans-serif;
    color: var(--t3);
  }
  .ub-empty.error .ub-empty-title {
    color: var(--red, #ef4444);
  }
</style>
