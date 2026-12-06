<script lang="ts">
  import {
    getUsageProviderLabel,
    getUsageProviderLogoKind,
  } from "../providerMetadata.js";
  import type { UsageProvider } from "../types/index.js";
  import ProviderLogo from "./ProviderLogo.svelte";

  type ToggleOption = {
    value: UsageProvider;
    label: string;
  };

  interface Props {
    active: UsageProvider;
    onChange: (provider: UsageProvider) => void;
    brandTheming?: boolean;
    options: ToggleOption[];
  }
  let { active, onChange, brandTheming = true, options }: Props = $props();

  let activeIdx = $derived(Math.max(options.findIndex((o) => o.value === active), 0));
  let activeOption = $derived(options[activeIdx] ?? options[0]);
  let showLogo = $derived(brandTheming);
  let activeLogoKind = $derived(getUsageProviderLogoKind(active));
  let activeLabel = $derived(activeOption?.label ?? getUsageProviderLabel(active));
  // Past this many tabs the names no longer fit, so each tab shows its logo.
  const MAX_NAMED_TABS = 5;
  let iconTabs = $derived(options.length > MAX_NAMED_TABS);
</script>

<div class="tog-wrap">
  {#if showLogo}
    <div class={`provider-logo ${activeLogoKind}`}>
      <ProviderLogo kind={activeLogoKind} size={14} />
      <span>{activeLabel}</span>
    </div>
  {/if}
  <div class="tabbar">
    <div class="tabbar-thumb" style="width: calc((100% - 2 * var(--control-inset)) / {options.length}); transform: translateX({activeIdx * 100}%)"></div>
    {#each options as opt}
      <button
        class:on={active === opt.value}
        class:icon={iconTabs}
        onclick={() => onChange(opt.value)}
        title={opt.label}
        aria-label={opt.label}
      >
        {#if iconTabs}
          <ProviderLogo kind={getUsageProviderLogoKind(opt.value)} size={13} />
        {:else}
          {opt.label}
        {/if}
      </button>
    {/each}
  </div>
</div>

<style>
  .tog-wrap { padding: 10px 12px 0; animation: fadeUp var(--t-slow) var(--ease-out) both .03s; }
  /* Tabs look: .tabbar in app.css. */
  button.icon { padding: 4px 0; display: flex; justify-content: center; }
  button.icon.on { color: var(--accent, var(--t1)); }

  .provider-logo {
    display: flex;
    align-items: center;
    gap: 5px;
    padding: 0 2px 6px;
    animation: fadeUp .2s ease both;
  }
  .provider-logo span {
    font: 600 var(--fs-body)/1 var(--font-ui);
    letter-spacing: .2px;
  }
  .provider-logo.all {
    color: var(--t2);
  }
  .provider-logo.claude {
    color: var(--accent);
  }
  .provider-logo.codex {
    color: var(--accent);
  }
  .provider-logo.cursor {
    color: var(--accent);
  }
  .provider-logo.kimi {
    color: var(--accent);
  }
  .provider-logo.gemini {
    color: var(--accent);
  }
  .provider-logo.generic {
    color: var(--t2);
  }
</style>
