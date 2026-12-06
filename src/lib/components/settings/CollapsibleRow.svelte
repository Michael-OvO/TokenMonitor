<script lang="ts">
  import type { Snippet } from "svelte";
  import SettingsDisclosure from "./SettingsDisclosure.svelte";

  // One settings row that folds its details away: label on the left, a status
  // or count and a chevron on the right. Its look lives in app.css
  // (`.collapsible-*`, `.row`, `.label`).
  interface Props {
    label: string;
    open: boolean;
    onToggle: () => void;
    /** Before the label, e.g. a provider logo with class "cursor-icon". */
    icon?: Snippet;
    /** Left of the chevron: a status, a count. */
    right?: Snippet;
    /** The folded details. Omit to render the disclosure yourself. */
    children?: Snippet;
  }

  let { label, open, onToggle, icon, right, children }: Props = $props();
</script>

<button class="row collapsible-toggle" type="button" aria-expanded={open} onclick={onToggle}>
  <span class="label label-nowrap">{@render icon?.()}{label}</span>
  <span class="collapsible-right">
    {@render right?.()}
    <svg class="collapsible-chevron" class:open width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <polyline points="6 9 12 15 18 9"></polyline>
    </svg>
  </span>
</button>
{#if children}
  <SettingsDisclosure {open}>{@render children()}</SettingsDisclosure>
{/if}
