<script lang="ts">
  import { openUrl } from "@tauri-apps/plugin-opener";

  // A limit reset as a row of small badges, from a third-party tracker: what
  // it is, its facts, then the tracker. The row opens the tracker's page.
  interface Props {
    /** The first badge is the kind of reset, the others its facts. */
    badges: string[];
    source: string;
    url: string;
    title: string;
    /** Something to act on (a reset to claim): a stronger first badge. */
    strong?: boolean;
  }
  let { badges, source, url, title, strong = false }: Props = $props();
</script>

<a
  class="reset-badges"
  href={url}
  {title}
  onclick={(event) => { event.preventDefault(); void openUrl(url).catch(() => {}); }}
>
  {#each badges as badge, i (i)}
    <span class="badge" class:kind={i === 0} class:strong={i === 0 && strong}>
      {#if i === 0}
        <svg width="8" height="8" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M3 12a9 9 0 1 0 3-6.7L3 8"></path>
          <path d="M3 3v5h5"></path>
        </svg>
      {/if}{badge}
    </span>
  {/each}
  <span class="source">{source}</span>
</a>

<style>
  .reset-badges {
    align-self: flex-start;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
    font: 500 var(--fs-small)/1 var(--font-ui);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    text-decoration: none;
    cursor: var(--cursor-action);
  }
  /* Same shape as the plan badge in the bars' header. */
  .badge {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 5px;
    border-radius: 3px;
    background: var(--surface-2);
    color: var(--t2);
  }
  .badge.kind {
    background: color-mix(in srgb, var(--accent) 16%, transparent);
    color: var(--t1);
  }
  .badge.strong { background: color-mix(in srgb, var(--accent) 34%, transparent); }
  svg {
    flex-shrink: 0;
    color: var(--accent);
  }
  .badge.strong svg { color: inherit; }
  .source {
    margin-left: 2px;
    font-weight: 400;
    color: var(--t3);
    transition: color var(--t-fast) ease;
  }
  .reset-badges:hover .source { color: var(--t2); }
</style>
