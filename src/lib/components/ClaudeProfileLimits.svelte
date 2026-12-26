<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { untrack } from "svelte";
  import { tr } from "../i18n/index.js";
  import { formatRateLimitUtilizationLabel } from "../providerMetadata.js";
  import { settings } from "../stores/settings.js";
  import { currentRateLimitWindows, rateLimitWindowResetLabel } from "../views/rateLimits.js";
  import { popoverVisible } from "../visibility.js";
  import type { ClaudeProfileLimits } from "../types/index.js";

  // The other Claude accounts' meters, under the main one's: utilization and
  // reset only. Budgets, pace and estimates are learned for the main account.
  interface Props {
    /** When the main account's reading was taken: a new one asks again. */
    fetchedAt: string;
  }
  let { fetchedAt }: Props = $props();

  let profiles = $state<ClaudeProfileLimits[]>([]);
  let tick = $state(0);

  $effect(() => {
    if (!$popoverVisible) return;
    tick = untrack(() => tick) + 1;
    const interval = setInterval(() => { tick += 1; }, 30_000);
    return () => clearInterval(interval);
  });

  // The backend spaces the probes; the settings key asks again when a
  // directory is added, removed or renamed.
  let dirsKey = $derived(JSON.stringify($settings.claudeExtraDirs));
  $effect(() => {
    void fetchedAt;
    void tick;
    void dirsKey;
    if (!$popoverVisible) return;
    let cancelled = false;
    invoke<ClaudeProfileLimits[]>("get_claude_profile_limits")
      .then((next) => { if (!cancelled) profiles = next ?? []; })
      .catch(() => {});
    return () => { cancelled = true; };
  });

  let shown = $derived.by(() => {
    void tick;
    const now = Date.now();
    return profiles.map(({ name, path, rateLimits }) => ({
      name,
      path,
      stale: rateLimits.stale,
      error: rateLimits.error,
      windows: currentRateLimitWindows(rateLimits, now).map((w) => ({
        ...w,
        resets: rateLimitWindowResetLabel(rateLimits, w.resetsAt, now, $tr),
      })),
    }));
  });
</script>

{#each shown as profile (profile.path)}
  <div class="profile">
    <span class="name" title={profile.path}>{profile.name}</span>
    {#each profile.windows as w (w.windowId)}
      <div class="row">
        <div class="head">
          <span class="label">{$tr.rateLimits.windowLabel(w.label)}</span>
          <span class="val" class:stale={profile.stale}>{formatRateLimitUtilizationLabel("claude", w.utilization, $tr)}</span>
        </div>
        <div class="track">
          <div
            class="fill"
            class:high={w.utilization >= 90}
            style="width: {Math.min(w.utilization, 100)}%"
          ></div>
        </div>
        {#if w.resets}<div class="sub">{w.resets}</div>{/if}
      </div>
    {:else}
      <div class="sub" title={profile.error}>{$tr.rateLimits.unavailable}</div>
    {/each}
  </div>
{/each}

<style>
  .profile {
    padding: 4px 14px 6px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .name {
    font: 600 var(--fs-label)/1.2 var(--font-ui);
    color: var(--t2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .row {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 10px;
  }
  .label,
  .val {
    font: 500 var(--fs-body)/1 var(--font-ui);
    color: var(--t1);
  }
  .val { font-variant-numeric: tabular-nums; }
  .val.stale { opacity: 0.55; }
  .track {
    height: 6px;
    background: var(--surface-2);
    border-radius: 3px;
    overflow: hidden;
  }
  .fill {
    height: 100%;
    border-radius: 3px;
    background: var(--accent);
    opacity: 0.8;
    transition: width var(--t-slow) var(--ease-out);
  }
  .fill.high {
    background: var(--alert, #B05A52);
    opacity: 0.95;
  }
  .sub {
    font: 400 var(--fs-small)/1.2 var(--font-ui);
    color: var(--t3);
  }
</style>
