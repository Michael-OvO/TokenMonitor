<script lang="ts">
  import { onMount } from 'svelte';
  import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';

  let { ready = false, onComplete }: { ready?: boolean; onComplete: () => void } = $props();
  let minTimePassed = $state(false);
  let exiting = $state(false);
  let started = $state(false);

  // About 700 ms in all, entrance then exit: the splash no longer holds a
  // ready dashboard back for its full wink-and-morph animation. The CSS
  // entrance settles by ~350 ms, before the earliest exit; the wink and morph
  // only play while a slow load keeps the splash up.
  const MIN_VISIBLE_MS = 450;
  const EXIT_MS = 250;

  // The right eye is one path: an open oval that morphs into a closed,
  // smiling arc for the wink. Both outlines share the same commands so SMIL
  // can tween them (CSS `d` animation doesn't run in WKWebView).
  const EYE_OPEN = "M45.1,33 C45.1,29.85 47.29,27.3 50,27.3 C52.71,27.3 54.9,29.85 54.9,33 C54.9,36.15 52.71,38.7 50,38.7 C47.29,38.7 45.1,36.15 45.1,33 Z";
  const EYE_WINK = "M44.4,35.4 C44.6,32 47,29.6 50,29.6 C53,29.6 55.4,32 55.6,35.4 C54.6,33.7 52.6,32.4 50,32.4 C47.4,32.4 45.4,33.7 44.4,35.4 Z";
  const WINK_AT_S = 1.0;

  // SMIL clocks start with the document, not with this element, so the wink
  // is begun explicitly relative to the moment the face mounts.
  function beginAt(node: SVGAnimationElement, delayS: number) {
    if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    node.beginElementAt(delayS);
  }

  onMount(() => {
    let timer: ReturnType<typeof setTimeout>;
    let fallbackTimer: ReturnType<typeof setTimeout>;
    let unlisten: (() => void) | undefined;

    async function init() {
      try {
        const win = getCurrentWebviewWindow();

        // Subscribe first so we never miss a focus event
        unlisten = await win.onFocusChanged(({ payload: focused }) => {
          if (focused && !started) {
            begin();
            unlisten?.();
            unlisten = undefined;
          }
        });

        // Check if already focused (window may already be visible)
        if (await win.isFocused()) {
          if (!started) {
            begin();
            unlisten?.();
            unlisten = undefined;
          }
        }

        // Safety net: start animation even if focus event never arrives (Windows edge case)
        fallbackTimer = setTimeout(() => {
          if (!started) {
            begin();
            unlisten?.();
            unlisten = undefined;
          }
        }, 200);
      } catch {
        // Fallback for browser dev mode
        begin();
      }
    }

    function begin() {
      started = true;
      timer = setTimeout(() => { minTimePassed = true; }, MIN_VISIBLE_MS);
    }

    init();

    return () => {
      clearTimeout(timer);
      clearTimeout(fallbackTimer);
      unlisten?.();
    };
  });

  // Dismiss when animation minimum is met AND app data is loaded
  $effect(() => {
    if (ready && minTimePassed && !exiting) {
      exiting = true;
      setTimeout(() => onComplete(), EXIT_MS);
    }
  });
</script>

<div class="splash" class:exiting>
  {#if started}
  <div class="splash-inner">
    <div class="face-wrap">
      <svg viewBox="0 0 80 80" fill="none" width="76" height="76">
        <defs>
          <radialGradient id="halo">
            <stop offset="0%" stop-color="rgba(255,255,255,0.06)" />
            <stop offset="100%" stop-color="transparent" />
          </radialGradient>
        </defs>

        <!-- Soft halo -->
        <circle cx="40" cy="40" r="38" fill="url(#halo)" class="halo" />

        <g class="head">
          <circle class="disc" cx="40" cy="40" r="32" />

          <!-- Face features (grouped for morph fade-out) -->
          <g class="features">
            <g class="gaze">
              <g class="open open-l">
                <ellipse class="eye eye-l" cx="30" cy="33" rx="4.9" ry="5.7" stroke-width="1" />
              </g>
              <g class="open open-r">
                <!-- One path: open oval morphs into a closed smiling arc for the wink -->
                <path class="eye" stroke-width="1" stroke-linejoin="round" d={EYE_OPEN}>
                  <animate use:beginAt={WINK_AT_S} attributeName="d" dur="0.6s" begin="indefinite"
                    fill="freeze" calcMode="spline" keyTimes="0;0.18;0.72;1"
                    keySplines="0.5 0 0.2 1;0 0 1 1;0.4 0 0.2 1"
                    values="{EYE_OPEN};{EYE_WINK};{EYE_WINK};{EYE_OPEN}" />
                </path>
              </g>
            </g>
          </g>
        </g>
      </svg>
    </div>
    <span class="name">TokenMonitor</span>
  </div>
  {/if}
</div>

<style>
  .splash {
    display: flex;
    align-items: center;
    justify-content: center;
    min-height: 280px;
    padding: 60px 24px;
  }

  .splash-inner {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 16px;
  }

  svg g, .eye { transform-box: view-box; }

  /* ── Theme-adaptive fills (CSS overrides SVG presentation attributes) ── */
  .disc { fill: var(--splash-disc); }
  .eye { fill: var(--splash-eye); stroke: var(--splash-eye); }

  /* ── Disc entrance: overshoot pop ── */
  .face-wrap {
    opacity: 0;
    transform: scale(0.5);
    animation: wrapIn 0.3s cubic-bezier(0.34, 1.56, 0.64, 1) 0s both;
  }
  @keyframes wrapIn {
    to { opacity: 1; transform: scale(1); }
  }

  .halo {
    opacity: 0;
    animation: fadeIn 0.3s ease-out 0.05s both;
  }

  /* ── Eyes open (squash up from a closed line) ── */
  .open { animation: eyeOpen 0.26s cubic-bezier(0.34, 1.56, 0.64, 1) 0.14s both; }
  .open-l { transform-origin: 30px 33px; }
  .open-r { transform-origin: 50px 33px; animation-delay: 0.17s; }
  @keyframes eyeOpen {
    from { transform: scaleY(0.08); }
    to   { transform: scaleY(1); }
  }

  /* ── Gaze: a quick glance aside, back to the viewer for the wink ── */
  .gaze { animation: gaze 1.0s linear 0.4s both; }
  @keyframes gaze {
    0%, 10%   { transform: translate(0, 0); }
    16%, 52%  { transform: translate(2.4px, -1.1px); }
    58%, 100% { transform: translate(0, 0); }
  }

  /* ── Head: follows the glance, squashes before the wink, tilts into it ──
     Timed against WINK_AT_S = 1.0 s (keyframe % of 1.5 s from 0.35 s). */
  .head {
    transform-origin: 40px 70px;
    animation: head 1.5s cubic-bezier(0.45, 0, 0.4, 1) 0.35s both;
  }
  @keyframes head {
    0%   { transform: translate(0, 0) rotate(0) scale(1, 1); }
    25%  { transform: translate(0.5px, -1.4px) rotate(2deg) scale(1, 1); }
    40%  { transform: translate(0, 0) rotate(0) scale(1, 1); }
    43%  { transform: translate(0, 0.6px) rotate(-1deg) scale(1.04, 0.95); }
    52%  { transform: translate(0, -2px) rotate(7deg) scale(0.98, 1.03); }
    72%  { transform: translate(0, -1.2px) rotate(5.5deg) scale(1, 1); }
    88%  { transform: translate(0, 0) rotate(-1.2deg) scale(1, 1); }
    100% { transform: translate(0, 0) rotate(0) scale(1, 1); }
  }

  /* ── Left eye squints along with the wink ── */
  .eye-l {
    transform-origin: 30px 34px;
    animation: squint 0.6s ease-in-out 1.0s both;
  }
  @keyframes squint {
    0%, 100% { transform: scaleY(1); }
    18%, 72% { transform: scaleY(0.8) translateY(0.4px); }
  }

  /* ── Morph: eyes fade → clean solid circle ── */
  .features {
    animation: featuresOut 0.35s ease-in 1.70s both;
  }
  @keyframes featuresOut {
    to { opacity: 0; }
  }

  /* ── App name ── */
  .name {
    font: 500 13px/1 system-ui, -apple-system, sans-serif;
    color: var(--t2);
    letter-spacing: 0.5px;
    opacity: 0;
    animation: nameIn 0.25s ease-out 0.1s both;
  }

  /* ── Shared keyframes ── */
  @keyframes fadeIn {
    to { opacity: 1; }
  }
  @keyframes nameIn {
    from { opacity: 0; transform: translateY(6px); }
    to   { opacity: 1; transform: translateY(0); }
  }

  @media (prefers-reduced-motion: reduce) {
    .head, .gaze, .eye-l { animation: none; }
  }

  /* ── Exit ── */
  .exiting .head {
    animation-play-state: paused;
  }
  .exiting .splash-inner {
    animation: exitAnim 0.25s cubic-bezier(0.2, 0, 0.4, 1) both;
  }
  @keyframes exitAnim {
    to { opacity: 0; transform: scale(0.88); }
  }
</style>
