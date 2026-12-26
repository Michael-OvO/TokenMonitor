<script lang="ts">
  import { onMount } from "svelte";
  import { burst, CONFETTI_SECONDS, FADE_SECONDS, flight, type Piece } from "../views/confetti.js";

  // One burst of confetti over the whole popover. It takes no clicks, removes
  // itself, and does not play with reduced motion. Only transforms and one
  // opacity animate, so the compositor plays it without the page's help.
  const PIECES = 90;

  let layer = $state<HTMLDivElement>();
  let pieces = $state.raw<Piece[]>(
    window.matchMedia?.("(prefers-reduced-motion: reduce)").matches
      ? []
      : burst(window.innerWidth, window.innerHeight, PIECES),
  );

  onMount(() => {
    if (!layer) return;
    const height = window.innerHeight;
    [...layer.children].forEach((el, i) => {
      const { keyframes, ...timing } = flight(pieces[i], height);
      el.animate(keyframes, { ...timing, fill: "both" });
    });
    const fade = layer.animate([{ opacity: 1 }, { opacity: 0 }], {
      delay: (CONFETTI_SECONDS - FADE_SECONDS) * 1000,
      duration: FADE_SECONDS * 1000,
      fill: "both",
    });
    fade.onfinish = () => { pieces = []; };
    return () => fade.cancel();
  });
</script>

{#if pieces.length > 0}
  <div class="confetti" aria-hidden="true" bind:this={layer}>
    {#each pieces as p, i (i)}
      <div
        class="piece {p.shape}"
        style:width="{p.width}px"
        style:height="{p.height}px"
        style:margin="{-p.height / 2}px 0 0 {-p.width / 2}px"
        style:--front={p.colors[0]}
        style:--back={p.colors[1]}
      >
        {#if p.shape === "ribbon"}
          <svg viewBox="0 0 10 30" fill="none" stroke-width="2.6" stroke-linecap="round">
            <path stroke={p.colors[i % 2]} d="M5 2 C11 6 11 8 5 11 S-1 16 5 20 S11 25 5 28" />
          </svg>
        {/if}
      </div>
    {/each}
  </div>
{/if}

<style>
  .confetti {
    position: fixed;
    inset: 0;
    z-index: 50;
    overflow: hidden;
    pointer-events: none;
  }
  .piece {
    position: absolute;
    top: 0;
    left: 0;
    will-change: transform;
  }
  /* Two sides: the darker back lies just behind the front, so whichever faces
     the viewer covers the other as the paper turns. */
  .paper,
  .dot {
    transform-style: preserve-3d;
    background: linear-gradient(135deg, color-mix(in srgb, var(--front) 72%, white), var(--front) 60%);
  }
  .paper::after,
  .dot::after {
    content: "";
    position: absolute;
    inset: 0;
    border-radius: inherit;
    background: var(--back);
    transform: translateZ(-0.5px);
  }
  .dot { border-radius: 50%; }
  svg {
    display: block;
    width: 100%;
    height: 100%;
  }
</style>
