<script lang="ts">
  interface Props {
    checked: boolean;
    /** On colour; omitted means --control-on. */
    color?: string;
    /** Accessible name: the setting this switch controls. */
    label: string;
    onChange: (checked: boolean) => void;
  }

  let { checked, color, label, onChange }: Props = $props();
</script>

<button
  class="toggle"
  class:on={checked}
  style:--control-on={color}
  onclick={() => onChange(!checked)}
  role="switch"
  aria-checked={checked}
  aria-label={label}
>
  <div class="knob"></div>
</button>

<style>
  /* Look comes from the --control-* tokens in app.css. */
  .toggle {
    --knob: calc(var(--control-h) - 2 * var(--control-inset));
    --travel: calc(var(--control-h) * 0.6);
    width: calc(var(--control-h) * 1.6);
    height: var(--control-h);
    border-radius: var(--control-radius);
    background: var(--control-track);
    border: none;
    cursor: pointer;
    position: relative;
    transition: background var(--t-normal) ease, box-shadow var(--t-normal) ease;
    flex-shrink: 0;
  }
  .toggle.on {
    background: var(--control-on);
  }
  .toggle:hover {
    box-shadow: 0 0 0 2px var(--control-hover);
  }
  .toggle.on:hover {
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--control-on) 25%, transparent);
  }
  .knob {
    width: var(--knob);
    height: var(--knob);
    border-radius: 50%;
    background: var(--control-knob);
    position: absolute;
    top: var(--control-inset);
    left: var(--control-inset);
    transition: transform var(--t-normal) var(--ease-out);
    box-shadow: var(--control-shadow);
  }
  .toggle.on .knob {
    transform: translateX(var(--travel));
  }
</style>
