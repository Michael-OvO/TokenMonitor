<script lang="ts">
  import { onMount } from "svelte";

  // One shower of confetti over the whole popover. It takes no clicks, removes
  // itself, and does not play with reduced motion.
  const COLORS = ["#D97757", "#E8B06F", "#7FB285", "#6C9BD2", "#B58BC9"];
  const PIECES = 48;
  const LONGEST_MS = 3200;

  let playing = $state(!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
  const between = (min: number, max: number) => min + Math.random() * (max - min);
  const pieces = Array.from({ length: PIECES }, (_, i) => {
    const round = i % 4 === 0;
    const width = between(4, 6);
    return [
      `left: ${between(0, 100)}%`,
      `width: ${width}px`,
      `height: ${round ? width : between(7, 11)}px`,
      `border-radius: ${round ? "50%" : "1px"}`,
      `background: ${COLORS[i % COLORS.length]}`,
      `--drift: ${between(-50, 50)}px`,
      `--turn: ${between(-540, 540)}deg`,
      `--tilt: ${between(360, 1080)}deg`,
      `animation-duration: ${between(1700, 2600)}ms`,
      `animation-delay: ${between(0, 500)}ms`,
    ].join("; ");
  });

  onMount(() => {
    const timer = setTimeout(() => { playing = false; }, LONGEST_MS);
    return () => clearTimeout(timer);
  });
</script>

{#if playing}
  <div class="confetti" aria-hidden="true">
    {#each pieces as style, i (i)}<span {style}></span>{/each}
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
  span {
    position: absolute;
    top: -14px;
    opacity: 0;
    animation: fall linear both;
  }
  @keyframes fall {
    0% { opacity: 1; transform: translate(0, 0) rotate(0) rotateX(0); }
    75% { opacity: 1; }
    100% {
      opacity: 0;
      transform: translate(var(--drift), 100vh) rotate(var(--turn)) rotateX(var(--tilt));
    }
  }
</style>
