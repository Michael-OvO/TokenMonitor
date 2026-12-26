<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { untrack } from "svelte";
  import { tr } from "../i18n/index.js";
  import { settings, updateSetting } from "../stores/settings.js";
  import { RESET_TRACKERS, resetToCelebrate, type NewReset, type ResetProvider } from "../views/resetTrackers.js";
  import { popoverVisible } from "../visibility.js";
  import type { AnnouncedReset } from "../types/index.js";
  import Confetti from "./Confetti.svelte";
  import ProviderLogo from "./ProviderLogo.svelte";

  // A new limit reset, announced once: a card with confetti the first time the
  // popover opens after it, gone when closed or when the popover next hides.
  interface Props {
    /** The providers whose limits the popover has. */
    providers: ResetProvider[];
  }
  let { providers }: Props = $props();

  // A string, so other settings and new readings do not ask again.
  let asked = $derived(
    providers
      .filter((p) => (p === "codex" ? $settings.codexResetWatch : $settings.announcedResets))
      .join(),
  );
  let shown = $state<NewReset | null>(null);

  $effect(() => {
    const from = asked ? (asked.split(",") as ResetProvider[]) : [];
    if (!$popoverVisible || from.length === 0) {
      shown = null;
      return;
    }
    let cancelled = false;
    void Promise.all(
      from.map((provider) =>
        invoke<AnnouncedReset | null>("get_announced_reset", { provider })
          .then((reset) => (reset ? [{ ...reset, provider }] : []))
          .catch(() => []),
      ),
    ).then((found) => {
      if (cancelled) return;
      const celebrated = untrack(() => $settings.celebratedResets);
      const reset = resetToCelebrate(found.flat(), celebrated, Date.now());
      if (!reset) return;
      shown = reset;
      void updateSetting("celebratedResets", { ...celebrated, [reset.provider]: reset.announcedAt })
        .catch(() => {});
    });
    return () => { cancelled = true; };
  });

  function when(iso: string): string {
    return new Date(iso).toLocaleString($tr.time.intlLocale, {
      month: "short", day: "numeric", hour: "numeric", minute: "2-digit",
    });
  }
</script>

{#if shown}
  {@const tracker = RESET_TRACKERS[shown.provider]}
  {@const name = $settings.headerTabs[shown.provider].label}
  <div class="card" role="status" data-provider={shown.provider}>
    <span class="logo"><ProviderLogo kind={shown.provider} size={16} /></span>
    <div class="text">
      <div class="title">
        {shown.claimBy ? $tr.rateLimits.newResetToClaim(name) : $tr.rateLimits.newReset(name)}
      </div>
      <div class="detail">
        {shown.claimBy ? $tr.rateLimits.newResetClaimBy(when(shown.claimBy)) : when(shown.announcedAt)}
        <a
          href={tracker.url}
          title={$tr.rateLimits.announcedResetTitle(tracker.name)}
          onclick={(event) => { event.preventDefault(); void openUrl(tracker.url).catch(() => {}); }}
        >{tracker.name}</a>
      </div>
    </div>
    <button class="close" onclick={() => { shown = null; }} aria-label={$tr.rateLimits.newResetDismiss}>×</button>
  </div>
  {#key shown.announcedAt}<Confetti />{/key}
{/if}

<style>
  .card {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 10px 12px 2px;
    padding: 10px 8px 10px 12px;
    border-radius: 8px;
    background: color-mix(in srgb, var(--accent) 16%, var(--surface-2));
    animation: arrive var(--t-slow) var(--ease-out);
  }
  @keyframes arrive {
    from { opacity: 0; transform: translateY(-6px) scale(0.98); }
  }
  .logo {
    display: flex;
    flex-shrink: 0;
    color: var(--accent);
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .title {
    font: 600 var(--fs-body)/1.25 var(--font-ui);
    color: var(--t1);
  }
  .detail {
    font: 400 var(--fs-small)/1.3 var(--font-ui);
    font-variant-numeric: tabular-nums;
    color: var(--t2);
  }
  a {
    margin-left: 4px;
    color: var(--t3);
    text-decoration: none;
    cursor: var(--cursor-action);
  }
  a:hover { color: var(--t2); }
  .close {
    align-self: flex-start;
    flex-shrink: 0;
    width: 20px;
    height: 20px;
    padding: 0;
    border: 0;
    border-radius: 4px;
    background: none;
    font: 400 14px/1 var(--font-ui);
    color: var(--t3);
    cursor: var(--cursor-action);
  }
  .close:hover { color: var(--t1); }
  @media (prefers-reduced-motion: reduce) {
    .card { animation: none; }
  }
</style>
