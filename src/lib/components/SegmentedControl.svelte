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
  /* Look comes from the --seg-* tokens in app.css. */
  .seg {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    max-width: 100%;
    min-width: 0;
    background: var(--seg-track);
    border-radius: var(--seg-radius);
    overflow: hidden;
    gap: 1px;
    backdrop-filter: var(--control-blur);
    -webkit-backdrop-filter: var(--control-blur);
    box-shadow: var(--control-edge);
  }
  .seg-btn {
    padding: var(--seg-pad);
    font: 500 var(--fs-fine)/1 var(--font-ui);
    color: var(--t3);
    background: transparent;
    border: none;
    cursor: var(--cursor-action);
    transition: color var(--t-fast) ease, background var(--t-fast) ease;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .seg-btn:hover:not(.active) {
    color: var(--t2);
    background: var(--seg-hover);
    border-radius: var(--seg-btn-radius);
  }
  .seg-btn.active {
    background: var(--seg-selected);
    color: var(--t1);
    border-radius: var(--seg-btn-radius);
  }
</style>
