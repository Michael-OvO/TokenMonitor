<script lang="ts">
  interface Option {
    value: string;
    label: string;
  }

  interface Props {
    options: Option[];
    value: string;
    onChange: (value: string) => void;
  }

  let { options, value, onChange }: Props = $props();
</script>

<div class="seg">
  {#each options as opt}
    <button
      class="seg-btn"
      class:active={value === opt.value}
      onclick={() => onChange(opt.value)}
    >
      {opt.label}
    </button>
  {/each}
</div>

<style>
  /* Look comes from the --control-* tokens in app.css. */
  .seg {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    max-width: 100%;
    min-width: 0;
    padding: var(--control-inset);
    background: var(--control-track);
    border-radius: var(--control-radius);
    gap: 1px;
  }
  .seg-btn {
    height: calc(var(--control-h) - 2 * var(--control-inset));
    padding: 0 var(--control-pad-x);
    font: 500 var(--fs-fine)/1 var(--font-ui);
    color: var(--t3);
    background: transparent;
    border: none;
    border-radius: calc(var(--control-radius) - var(--control-inset));
    cursor: pointer;
    transition: color var(--t-fast) ease, background var(--t-fast) ease;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .seg-btn:hover:not(.active) {
    color: var(--t2);
    background: var(--control-hover);
  }
  .seg-btn.active {
    background: var(--control-selected);
    color: var(--t1);
    box-shadow: var(--control-shadow), inset 0 0 0 100vmax var(--control-tint);
  }
</style>
