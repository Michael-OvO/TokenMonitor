<script lang="ts">
  import SettingsDisclosure from "./SettingsDisclosure.svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { settings, updateSetting, type Settings as SettingsType } from "../../stores/settings.js";
  import { setAutoExportConfig } from "../../stores/usageIo.js";
  import { modelColor } from "../../utils/format.js";
  import type { KnownModel } from "../../types/index.js";
  import { tr } from "../../i18n/index.js";
  import ToggleSwitch from "../ToggleSwitch.svelte";

  let current = $derived($settings as SettingsType);

  let availableModels = $state<KnownModel[]>([]);
  let modelsLoaded = $state(false);
  let modelsLoading = $state(false);
  let modelsFailed = $state(false);
  let modelsExpanded = $state(false);

  // The known-model list reads the whole local history on a cold backend
  // cache, so it is fetched on the first expand, not on every Settings open.
  function loadModels() {
    if (modelsLoaded || modelsLoading) return;
    modelsLoading = true;
    modelsFailed = false;
    invoke<KnownModel[]>("get_known_models", { provider: "all" })
      .then((models) => {
        availableModels = [...models].sort((a, b) =>
          a.display_name.localeCompare(b.display_name, undefined, { sensitivity: "base" })
        );
        modelsLoaded = true;
      })
      .catch((error) => {
        // Not marked loaded: the next expand retries.
        console.error("Failed to load known models:", error);
        modelsFailed = true;
      })
      .finally(() => {
        modelsLoading = false;
      });
  }

  function toggleExpanded() {
    modelsExpanded = !modelsExpanded;
    if (modelsExpanded) loadModels();
  }

  let countLabel = $derived.by(() => {
    if (modelsLoaded) return $tr.settings.ofCount(availableModels.length - current.hiddenModels.length, availableModels.length);
    if (modelsLoading) return "...";
    return current.hiddenModels.length > 0 ? $tr.settings.hiddenCount(current.hiddenModels.length) : "";
  });


  function toggleModel(key: string) {
    const hidden = current.hiddenModels.includes(key)
      ? current.hiddenModels.filter((m) => m !== key)
      : [...current.hiddenModels, key];
    updateSetting("hiddenModels", hidden);
    // Keep the background auto-export mirror aligned with model visibility: the
    // backend re-filters on the next tick (dropping now-hidden rows / restoring
    // now-visible ones). No-op when auto-export is disabled.
    if (current.autoExportEnabled) {
      void setAutoExportConfig(current.autoExportEnabled, current.autoExportFolder, hidden);
    }
  }
</script>

<div class="block">
  <button class="row collapsible-toggle" type="button" aria-expanded={modelsExpanded} onclick={toggleExpanded}>
    <span class="label">{$tr.settings.models}</span>
    <div class="collapsible-right">
      <span class="count">{countLabel}</span>
      <svg class="collapsible-chevron" class:open={modelsExpanded} width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
        <polyline points="6 9 12 15 18 9"></polyline>
      </svg>
    </div>
  </button>
  <SettingsDisclosure open={modelsExpanded}>
    {#if modelsFailed}
      <div class="model-empty">{$tr.settings.modelsLoadFailed}</div>
    {:else if !modelsLoaded}
      <div class="model-grid" aria-busy="true" aria-label={$tr.settings.loadingModelsAria}>
        {#each Array(4) as _, i (i)}
          <div class="model-cell skeleton-cell">
            <div class="dot skeleton-block"></div>
            <span class="skeleton-block skeleton-name"></span>
            <span class="skeleton-block skeleton-toggle"></span>
          </div>
        {/each}
      </div>
    {:else if availableModels.length > 0}
      <div class="model-grid">
        {#each availableModels as model}
          <div class="model-cell">
            <div class="dot" style:background={modelColor(model.model_key)}></div>
            <span class="model-name">{model.display_name}</span>
            <ToggleSwitch
              label={model.display_name}
              checked={!current.hiddenModels.includes(model.model_key)}
              color={modelColor(model.model_key)}
              onChange={() => toggleModel(model.model_key)}
            />
          </div>
        {/each}
      </div>
    {:else}
      <div class="model-empty">{$tr.settings.noModelsDiscovered}</div>
    {/if}
  </SettingsDisclosure>
</div>

<style>
  .block {
    border-top: 1px solid var(--border-subtle);
    overflow: hidden;
  }
  .row {
    padding: 7px 10px;
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  .label {
    font: 400 var(--fs-label)/1 var(--font-ui);
    color: var(--t1);
  }
  .collapsible-toggle {
    width: 100%;
    background: none;
    border: none;
    cursor: pointer;
    user-select: none;
  }
  .collapsible-toggle:hover {
    background: var(--surface-hover);
  }
  .collapsible-right {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .collapsible-chevron {
    color: var(--t3);
    transform: rotate(-90deg);
  }
  .collapsible-chevron.open {
    transform: rotate(0deg);
  }
  .count {
    font: 400 var(--fs-small)/1 var(--font-ui);
    color: var(--t3);
  }
  .model-grid {
    display: flex;
    flex-direction: column;
    padding: 2px 0;
  }
  .model-empty {
    padding: 10px;
    font: 400 var(--fs-small)/1.4 var(--font-ui);
    color: var(--t3);
  }
  .model-cell {
    display: flex;
    align-items: center;
    min-height: 24px;
    gap: 6px;
    padding: 6px 10px;
  }
  .model-name {
    flex: 1;
    min-width: 0;
    font: 400 var(--fs-label)/1.25 var(--font-ui);
    color: var(--t1);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .dot {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    flex-shrink: 0;
  }
  .skeleton-block {
    background: var(--surface-hover, rgba(128, 128, 128, 0.12));
    border-radius: 3px;
    animation: skeleton-pulse 1.4s ease-in-out infinite;
  }
  .skeleton-cell .dot.skeleton-block {
    border-radius: 50%;
  }
  .skeleton-name {
    flex: 1;
    height: 8px;
    max-width: 120px;
  }
  .skeleton-toggle {
    width: 22px;
    height: 12px;
    border-radius: 6px;
  }
  .skeleton-cell:nth-child(2) .skeleton-name { max-width: 90px; }
  .skeleton-cell:nth-child(3) .skeleton-name { max-width: 140px; }
  .skeleton-cell:nth-child(4) .skeleton-name { max-width: 100px; }
  @keyframes skeleton-pulse {
    0%, 100% { opacity: 0.5; }
    50% { opacity: 0.9; }
  }
  @media (prefers-reduced-motion: reduce) {
    .skeleton-block { animation: none; opacity: 0.6; }
  }
</style>
