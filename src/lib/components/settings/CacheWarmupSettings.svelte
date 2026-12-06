<script lang="ts">
  import { listen } from "@tauri-apps/api/event";
  import { invoke } from "@tauri-apps/api/core";
  import { activeProvider, activePeriod } from "../../stores/usage.js";
  import { settings } from "../../stores/settings.js";
  import { resolveUsageScope } from "../../providerMetadata.js";
  import { tr } from "../../i18n/index.js";
  import { get } from "svelte/store";

  type WarmupProgress = {
    current: number;
    total: number;
    provider: string;
    period: string;
    offset: number;
  };

  let running = $state(false);
  let progress = $state<WarmupProgress | null>(null);
  let doneCount = $state<number | null>(null);

  let unlistenProgress: (() => void) | null = null;
  let unlistenDone: (() => void) | null = null;

  function cleanup() {
    unlistenProgress?.();
    unlistenDone?.();
    unlistenProgress = null;
    unlistenDone = null;
  }

  async function startWarmup() {
    running = true;
    progress = null;
    doneCount = null;

    unlistenProgress = await listen<WarmupProgress>("cache://progress", (e) => {
      progress = e.payload;
    });
    unlistenDone = await listen<number>("cache://done", (e) => {
      running = false;
      doneCount = e.payload;
      cleanup();
    });

    try {
      await invoke("start_cache_warmup", {
        priorityProvider: resolveUsageScope(get(activeProvider), get(settings).headerTabs),
        priorityPeriod: get(activePeriod),
      });
    } catch {
      running = false;
      cleanup();
    }
  }

  async function cancelWarmup() {
    await invoke("cancel_cache_warmup").catch(() => {});
    running = false;
    progress = null;
    cleanup();
  }
</script>

<div class="warmup-block">
  {#if running && progress}
    <div class="warmup-progress">
      <div class="progress-bar">
        <div class="fill" style="width: {(progress.current / progress.total * 100).toFixed(1)}%"></div>
      </div>
      <div class="progress-text">
        {progress.current}/{progress.total}
        {#if progress.provider}
          <span class="progress-detail">{progress.provider}/{progress.period} [{progress.offset}]</span>
        {/if}
      </div>
    </div>
    <button class="btn btn-danger cancel-btn" type="button" onclick={cancelWarmup}>{$tr.common.cancel}</button>
  {:else if running}
    <button class="btn warmup-btn running" type="button" disabled>{$tr.settings.preparing}</button>
  {:else}
    <button class="btn warmup-btn" type="button" onclick={startWarmup}>
      {#if doneCount !== null}
        {$tr.settings.reloadedCount(doneCount)}
      {:else}
        {$tr.settings.reloadBtn}
      {/if}
    </button>
  {/if}
</div>

<style>
  .warmup-block {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .warmup-progress {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .progress-bar {
    height: 4px;
    background: var(--border);
    border-radius: 2px;
    overflow: hidden;
  }

  .progress-bar .fill {
    height: 100%;
    background: var(--accent);
    border-radius: 2px;
    transition: width var(--t-slow) ease;
  }

  .progress-text {
    font-size: var(--fs-label);
    color: var(--text-secondary);
    display: flex;
    gap: 4px;
  }

  .progress-detail {
    opacity: 0.7;
  }

</style>
