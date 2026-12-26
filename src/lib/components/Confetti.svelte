<script lang="ts">
  import { onMount } from "svelte";
  import { advance, burst, CONFETTI_SECONDS, draw, inPlay } from "../views/confetti.js";

  // One burst of confetti over the whole popover. It takes no clicks, removes
  // itself, and does not play with reduced motion.
  const PIECES = 90;

  let playing = $state(!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
  let canvas = $state<HTMLCanvasElement>();

  onMount(() => {
    const ctx = canvas?.getContext("2d");
    if (!canvas || !ctx) {
      playing = false;
      return;
    }
    const target = canvas;
    const pieces = burst(target.clientWidth, target.clientHeight, PIECES);
    let started: number | null = null;
    let last = 0;
    let frame = requestAnimationFrame(function paint(now) {
      started ??= last = now;
      const elapsed = (now - started) / 1000;
      // The popover resizes as the card arrives: follow it, or pieces stretch.
      const { clientWidth: width, clientHeight: height } = target;
      const scale = window.devicePixelRatio || 1;
      const [w, h] = [Math.round(width * scale), Math.round(height * scale)];
      if (target.width !== w || target.height !== h) {
        target.width = w;
        target.height = h;
      }
      advance(pieces, (now - last) / 1000);
      last = now;
      ctx.setTransform(scale, 0, 0, scale, 0, 0);
      ctx.clearRect(0, 0, width, height);
      draw(ctx, pieces, elapsed);
      if (elapsed < CONFETTI_SECONDS && inPlay(pieces, height)) frame = requestAnimationFrame(paint);
      else playing = false;
    });
    return () => cancelAnimationFrame(frame);
  });
</script>

{#if playing}
  <canvas bind:this={canvas} aria-hidden="true"></canvas>
{/if}

<style>
  canvas {
    position: fixed;
    inset: 0;
    z-index: 50;
    width: 100%;
    height: 100%;
    pointer-events: none;
  }
</style>
