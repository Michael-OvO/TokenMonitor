<script lang="ts">
  import type { UsagePeriod } from "../types/index.js";
  import { periodTabs } from "../views/periodMode.js";
  import { settings } from "../stores/settings.js";
  import { tr } from "../i18n/index.js";

  interface Props {
    active: UsagePeriod;
    onChange: (period: UsagePeriod) => void;
  }
  let { active, onChange }: Props = $props();

  let tabs = $derived(periodTabs($settings.rollingPeriods, $tr));

  let activeIdx = $derived(Math.max(tabs.findIndex((t) => t.value === active), 0));
</script>

<div class="tabbar tabs">
  <div class="tabbar-thumb" style="width: calc((100% - 2 * var(--tabbar-inset)) / {tabs.length}); transform: translateX({activeIdx * 100}%)"></div>
  {#each tabs as tab}
    <button
      class:on={active === tab.value}
      onclick={() => onChange(tab.value)}
      title={tab.label}
    >
      {tab.label}
    </button>
  {/each}
</div>

<style>
  /* Look: .tabbar in app.css. */
  .tabs {
    margin: 6px 12px 0;
    animation: fadeUp var(--t-slow) var(--ease-out) both .05s;
  }
  .tabs > button { padding: 6px 4px; }
</style>
