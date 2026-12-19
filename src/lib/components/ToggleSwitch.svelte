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
  /* Look comes from the --switch-* tokens in app.css. */
  .toggle {
    --knob: calc(var(--switch-h) - 2 * var(--switch-inset));
    --travel: calc(var(--switch-w) - var(--switch-h));
    width: var(--switch-w);
    height: var(--switch-h);
    border-radius: calc(var(--switch-h) / 2);
    background: var(--switch-track);
    border: none;
    cursor: var(--cursor-action);
    position: relative;
    transition: background var(--t-normal) ease, box-shadow var(--t-normal) ease;
    flex-shrink: 0;
    box-shadow: var(--switch-edge);
    backdrop-filter: var(--control-blur);
    -webkit-backdrop-filter: var(--control-blur);
  }
  .toggle.on {
    background: color-mix(in srgb, var(--control-on) var(--switch-on-mix), transparent);
  }
  .toggle:hover {
    box-shadow: var(--switch-edge), 0 0 0 2px var(--switch-hover);
  }
  .toggle.on:hover {
    box-shadow: var(--switch-edge), 0 0 0 2px color-mix(in srgb, var(--control-on) 25%, transparent);
  }
  .toggle:hover .knob {
    transform: scale(1.05);
    box-shadow: 0 1px 4px rgba(0, 0, 0, 0.25);
  }
  .toggle.on:hover .knob {
    transform: translateX(var(--travel)) scale(1.05);
  }
  .knob {
    width: var(--knob);
    height: var(--knob);
    border-radius: 50%;
    background: var(--switch-knob);
    position: absolute;
    top: var(--switch-inset);
    left: var(--switch-inset);
    transition: transform var(--t-normal) var(--ease-out),
                background var(--t-normal) ease,
                box-shadow var(--t-normal) ease;
    box-shadow: var(--switch-knob-shadow);
  }
  .toggle.on .knob {
    transform: translateX(var(--travel));
  }
</style>
