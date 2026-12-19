<script lang="ts">
  import { tr } from "../i18n/index.js";

  interface Props {
    periodLabel: string;
    hasEarlierData: boolean;
    isAtPresent: boolean;
    onBack: () => void;
    onForward: () => void;
    onReset: () => void;
  }
  let { periodLabel, hasEarlierData, isAtPresent, onBack, onForward, onReset }: Props = $props();
</script>

<div class="date-nav">
  <button
    class="arrow"
    class:disabled={!hasEarlierData}
    disabled={!hasEarlierData}
    onclick={onBack}
    aria-label={$tr.popover.previousPeriodAria}
  >&#8249;</button>

  <button
    class="label"
    class:clickable={!isAtPresent}
    onclick={onReset}
    disabled={isAtPresent}
    aria-label={$tr.popover.currentPeriodAria}
  >{periodLabel}</button>

  <button
    class="arrow"
    class:disabled={isAtPresent}
    disabled={isAtPresent}
    onclick={onForward}
    aria-label={$tr.popover.nextPeriodAria}
  >&#8250;</button>
</div>

<style>
  .date-nav {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 12px;
    /* Breathing room between the period tabs and the date/year label. */
    padding: 10px 12px 0;
    animation: fadeUp var(--t-slow) var(--ease-out) both .05s;
  }
  .arrow {
    background: none;
    border: none;
    font-size: var(--fs-title);
    color: var(--t2);
    cursor: var(--cursor-action);
    padding: 4px 8px;
    border-radius: 4px;
    transition: color var(--t-fast) ease, opacity var(--t-fast) ease, background var(--t-fast) ease;
    line-height: 1;
  }
  .arrow:hover:not(:disabled) {
    color: var(--t1);
    background: rgba(255,255,255,0.02);
  }
  .arrow.disabled {
    color: var(--t4, var(--t3));
    cursor: default;
    opacity: 0.4;
  }
  .label {
    background: none;
    border: none;
    font: 500 var(--fs-label)/1 var(--font-ui);
    color: var(--t1);
    letter-spacing: 0.2px;
    cursor: default;
    padding: 4px 8px;
    border-radius: 4px;
    transition: color var(--t-fast) ease;
  }
  .label.clickable {
    cursor: var(--cursor-action);
  }
  .label.clickable:hover {
    color: var(--accent);
  }
</style>
