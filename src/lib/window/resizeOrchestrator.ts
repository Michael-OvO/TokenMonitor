import type { AccordionToggleDetail } from "../types/index.js";
import {
  DEFAULT_MAX_WINDOW_HEIGHT,
  FIXED_HEIGHT_CAP,
  SCROLL_THRESHOLD_CAP,
  SCROLL_THRESHOLD_RATIO,
  MIN_WINDOW_HEIGHT,
  RESIZE_HYSTERESIS_PX,
  RESIZE_SETTLE_DELAY_MS,
  windowWidthForScale,
  clampWindowHeight,
  classifyResize,
  isWindowScrollLocked,
  measureTargetWindowHeight,
  resolveEffectiveWindowMaxHeight,
  resolveMonitorMaxWindowHeight,
  resolveFixedWindowHeight,
  resolveScrollThresholdHeight,
  resolveDisplayScale,
  type DisplayScaleSetting,
} from "./sizing.js";

/** Which edge of the native window stays put when its height changes. */
export type WindowAnchorEdge = "top" | "bottom";

export interface ResizeOrchestratorDeps {
  getPopEl: () => HTMLDivElement | null;
  /** Optional fixed chrome below the scroll body (e.g. main-view footer). */
  getFooterEl?: () => HTMLElement | null;
  /** Optional scroll pane inside the popover (the main view's, between its
   * header and footer). Once capped it reports only its visible height to the
   * popover, so its hidden overflow is added back to measure the content. */
  getScrollPaneEl?: () => HTMLElement | null;
  invoke: (cmd: string, args: Record<string, unknown>) => Promise<void>;
  onScrollLockChange: (locked: boolean) => void;
  currentMonitor: () => Promise<{
    size: { width: number; height: number };
    workArea: { size: { height: number } };
    scaleFactor: number;
  } | null>;
  /** Current display-scale setting; omitted means "auto". Returning null
   * means the setting is not known yet (saved settings still loading): the
   * current scale is kept. */
  getDisplayScaleSetting?: () => DisplayScaleSetting | null;
  /** Apply a text scale (the --text-scale CSS variable). Omitted means the
   * popover always renders at 100%. */
  setTextScale?: (scale: number) => void | Promise<void>;
  logDebug: (event: string, data: Record<string, unknown>) => void;
  formatDebugError: (error: unknown) => { message: string };
  /** Reported whenever a setSize request succeeds; lets callers persist the last applied height. */
  onHeightApplied?: (height: number) => void;
}

export interface ResizeOrchestrator {
  syncSizeAndVerify: (source?: string) => void;
  reconcileWindowGeometry: (source?: string) => void;
  animateWindowHeight: (
    targetHeight: number,
    durationMs: number,
    source?: string,
  ) => void;
  followContentDuringTransition: (durationMs: number, source: string) => void;
  resizeToContent: (source?: string) => void;
  handleBreakdownAccordionToggle: (detail: AccordionToggleDetail) => void;
  refreshWindowMetrics: () => Promise<void>;
  /** Mirror the chart's hover detail panel. `transitionMs` > 0 means the panel
   * animates its height for that long: the window follows the content
   * (throttled) and snaps to the exact height once the motion ends. Zero means
   * the panel changed at once, so one measured resize is enough. */
  setChartHoverActive: (active: boolean, transitionMs?: number) => void;
  /** Keep the window's height while the chart's detail panel is open. On a
   * window anchored at its bottom edge a taller window moves the top edge,
   * and the bar under the pointer with it; there the panel opens into the
   * scrolling content instead. */
  setChartHoverPinned: (pinned: boolean) => void;
  /** Track whether the pointer is over the popover. While true, shrink
   * requests are deferred and the latest desired height is flushed in a
   * single resize when the pointer leaves. */
  setMouseOverWindow: (active: boolean) => void;
  /** Tell the orchestrator which edge the native window is anchored to. Only a
   * bottom-anchored window (Windows taskbar) needs shrinks held back while the
   * pointer is over it, because there a shrink moves the top edge and the
   * content under the cursor. */
  setAnchorEdge: (edge: WindowAnchorEdge) => void;
  /** Release the "no shrink before first data" gate; shrink requests were buffered until now. */
  markInitialContentReady: () => void;
  destroy: () => void;
  getMaxWindowH: () => number;
  getScrollThresholdH: () => number;
  getIsScrollLocked: () => boolean;
  getFixedWindowH: () => number;
  getDisplayScale: () => number;
}

export function createResizeOrchestrator(
  deps: ResizeOrchestratorDeps,
): ResizeOrchestrator {
  type WindowHeightRequest = {
    height: number;
    source: string;
  };

  // ── Internal state (local to this closure) ──
  let resizeRaf = 0;
  let resizeTimer: ReturnType<typeof setTimeout> | null = null;
  let lastWindowH = typeof window === "undefined" ? 0 : window.innerHeight;
  let windowAnimationRaf = 0;
  let windowAnimationToken = 0;
  let isWindowHeightAnimating = false;
  let observerResizeRaf = 0;
  let pendingObserverSource = "observer";
  let chartHoverActive = false;
  let chartHoverPinned = false;
  // On a bottom-anchored window (Windows, flush to the taskbar) a shrink moves
  // the TOP edge, so the tabs the user just clicked would slide down under the
  // cursor. There, shrink requests are held back while the pointer is over the
  // popover; the latest desired (smaller) height is queued and flushed as one
  // resize once the pointer leaves. A top-anchored window (macOS tray popover,
  // Linux top-right) shrinks from the bottom, so nothing moves under the cursor
  // and holding the shrink only makes a tab switch look unresponsive: there,
  // shrinks apply immediately. Grows always apply immediately.
  let mouseOverWindow = false;
  let deferShrinkWhilePointerOver = true;
  let deferredShrinkHeight: number | null = null;

  // Resize throttle: max 3 operations per 500ms window
  const ANIMATED_RESIZE_FRAME_INTERVAL_MS = 32;
  let pendingWindowHeightRequest: WindowHeightRequest | null = null;
  let isWindowHeightRequestInFlight = false;

  let maxWindowH = DEFAULT_MAX_WINDOW_HEIGHT;
  let scrollThresholdH = DEFAULT_MAX_WINDOW_HEIGHT;
  let isScrollLocked = false;
  // Until the first data payload lands, the DOM is smaller than it will be
  // once the bar chart renders. Suppress shrink requests during that window
  // to avoid a visible pop-out after content arrives.
  let initialContentReady = false;
  let fixedWindowH = 0;
  // Text scale currently applied. It changes the window width and the text
  // size; heights stay in CSS px, which equal window px (no webview zoom).
  let displayScale = 1;
  // ── Internal helpers ──

  function clearPendingResize(): void {
    deps.logDebug("resize:clear-pending", {
      hadTimer: Boolean(resizeTimer),
      hadRaf: resizeRaf !== 0,
      hadObserverRaf: observerResizeRaf !== 0,
    });
    if (resizeTimer) {
      clearTimeout(resizeTimer);
      resizeTimer = null;
    }
    cancelAnimationFrame(resizeRaf);
    resizeRaf = 0;
    cancelAnimationFrame(observerResizeRaf);
    observerResizeRaf = 0;
  }

  function clearWindowHeightAnimation(): void {
    if (windowAnimationRaf !== 0) {
      cancelAnimationFrame(windowAnimationRaf);
      windowAnimationRaf = 0;
    }
    windowAnimationToken += 1;
    isWindowHeightAnimating = false;
  }

  async function applyDisplayScale(nextScale: number): Promise<boolean> {
    if (nextScale === displayScale || !deps.setTextScale) return false;
    try {
      await deps.setTextScale(nextScale);
      deps.logDebug("resize:display-scale", { from: displayScale, to: nextScale });
      displayScale = nextScale;
      return true;
    } catch (error) {
      deps.logDebug("resize:set-text-scale-failed", {
        nextScale,
        error: deps.formatDebugError(error),
      });
      return false;
    }
  }

  // A new scale changes the window width even when the content height
  // lands inside the hysteresis band; push the new native size once.
  function forceApplyDisplayScaleHeight(): void {
    const measurement = measureWindowHeight("display-scale");
    if (measurement) forceApplyWindowHeight(measurement.nextHeight, "display-scale");
  }

  async function refreshWindowMetrics(): Promise<void> {
    try {
      const monitor = await deps.currentMonitor();
      const setting = deps.getDisplayScaleSetting ? deps.getDisplayScaleSetting() : "auto";
      // A fixed override needs no monitor, so apply it even when
      // currentMonitor() comes back null (intermittent on Windows). Auto
      // without a monitor, or a setting not loaded yet, keeps the current scale.
      const scaleChanged = setting === null || (setting === "auto" && !monitor)
        ? false
        : await applyDisplayScale(resolveDisplayScale(setting, monitor));
      if (!monitor) {
        if (scaleChanged) forceApplyDisplayScaleHeight();
        return;
      }

      // Monitor sizes are physical px; dividing by scaleFactor yields CSS px.
      const cssScaleFactor = monitor.scaleFactor;

      // Larger text makes taller content, so the height caps grow with it.
      fixedWindowH = resolveFixedWindowHeight(
        monitor.size.width,
        cssScaleFactor,
        Math.round(FIXED_HEIGHT_CAP * displayScale),
      );
      maxWindowH = resolveMonitorMaxWindowHeight(monitor.workArea.size.height, cssScaleFactor);
      scrollThresholdH = resolveScrollThresholdHeight(
        monitor.workArea.size.height,
        cssScaleFactor,
        SCROLL_THRESHOLD_RATIO,
        Math.round(SCROLL_THRESHOLD_CAP * displayScale),
      );
      deps.logDebug("resize:monitor-metrics", {
        workAreaHeight: monitor.workArea.size.height,
        scaleFactor: monitor.scaleFactor,
        displayScale,
        maxWindowH,
        scrollThresholdH,
        fixedWindowH,
      });

      if (scaleChanged) forceApplyDisplayScaleHeight();
    } catch {
      maxWindowH = DEFAULT_MAX_WINDOW_HEIGHT;
      scrollThresholdH = DEFAULT_MAX_WINDOW_HEIGHT;
      deps.logDebug("resize:monitor-metrics-fallback", { maxWindowH });
    }
  }

  function getEffectiveWindowMaxHeight(): number {
    const base = resolveEffectiveWindowMaxHeight(
      maxWindowH,
      scrollThresholdH,
      MIN_WINDOW_HEIGHT,
    );
    if (fixedWindowH > 0 && fixedWindowH < base) return fixedWindowH;
    return base;
  }

  function updateScrollLockState(
    nextLocked: boolean,
    source: string,
    rawMeasuredHeight: number | null = null,
    nextHeight: number | null = null,
  ): void {
    if (nextLocked === isScrollLocked) return;
    isScrollLocked = nextLocked;
    deps.onScrollLockChange(nextLocked);
    deps.logDebug(
      nextLocked ? "resize:scroll-lock-enter" : "resize:scroll-lock-exit",
      {
        source,
        rawMeasuredHeight,
        nextHeight,
        scrollThresholdH,
        effectiveMaxWindowH: getEffectiveWindowMaxHeight(),
      },
    );
  }

  function measureWindowHeight(
    source = "measure",
  ): {
    rawMeasuredHeight: number;
    nextHeight: number;
    scrollLocked: boolean;
    effectiveMaxWindowH: number;
  } | null {
    const popEl = deps.getPopEl();
    if (!popEl) return null;
    const footerHeight = deps.getFooterEl?.()?.offsetHeight ?? 0;
    const pane = deps.getScrollPaneEl?.();
    const paneOverflow = pane ? Math.max(0, pane.scrollHeight - pane.clientHeight) : 0;
    const rawMeasuredHeight = measureTargetWindowHeight(
      popEl.scrollHeight + footerHeight + paneOverflow,
    );
    const effectiveMaxWindowH = getEffectiveWindowMaxHeight();
    const scrollLocked = isWindowScrollLocked(
      rawMeasuredHeight,
      effectiveMaxWindowH,
    );
    const nextHeight = clampWindowHeight(
      rawMeasuredHeight,
      effectiveMaxWindowH,
      MIN_WINDOW_HEIGHT,
    );
    updateScrollLockState(scrollLocked, source, rawMeasuredHeight, nextHeight);
    return {
      rawMeasuredHeight,
      nextHeight,
      scrollLocked,
      effectiveMaxWindowH,
    };
  }

  function flushWindowHeightRequest(): void {
    if (isWindowHeightRequestInFlight || !pendingWindowHeightRequest) return;

    const request = pendingWindowHeightRequest;
    pendingWindowHeightRequest = null;
    isWindowHeightRequestInFlight = true;

    deps
      .invoke("set_window_size_and_align", {
        width: windowWidthForScale(displayScale),
        height: Math.round(request.height),
      })
      .then(() => {
        // When the OS clamps below the request, re-align hysteresis to the
        // applied height. Ignore stale innerHeight that still matches the
        // pre-resize window (common briefly after invoke resolves).
        if (typeof window !== "undefined") {
          const applied = window.innerHeight;
          if (
            Number.isFinite(applied)
            && applied > 0
            && applied < request.height - RESIZE_HYSTERESIS_PX
          ) {
            lastWindowH = applied;
          }
        }
        deps.logDebug("resize:set-size-resolved", {
          source: request.source,
          nextHeight: request.height,
          appliedHeight: lastWindowH,
        });
        deps.onHeightApplied?.(lastWindowH > 0 ? lastWindowH : request.height);
      })
      .catch((error) => {
        deps.logDebug("resize:set-size-rejected", {
          source: request.source,
          nextHeight: request.height,
          error: deps.formatDebugError(error),
        });
        if (!pendingWindowHeightRequest && typeof window !== "undefined") {
          lastWindowH = window.innerHeight;
        }
      })
      .finally(() => {
        isWindowHeightRequestInFlight = false;
        flushWindowHeightRequest();
      });
  }

  function applyMeasuredHeight(
    measurement: {
      rawMeasuredHeight: number;
      nextHeight: number;
      scrollLocked: boolean;
      effectiveMaxWindowH: number;
    },
    source: string,
  ): void {
    if (measurement.scrollLocked) {
      deps.logDebug("resize:apply-scroll-locked", {
        source,
        rawMeasuredHeight: measurement.rawMeasuredHeight,
        nextHeight: measurement.nextHeight,
        effectiveMaxWindowH: measurement.effectiveMaxWindowH,
      });
    }
    applyWindowHeight(measurement.nextHeight, source);
  }

  function forceApplyWindowHeight(targetHeight: number, source = "unknown"): void {
    const effectiveMaxWindowH = getEffectiveWindowMaxHeight();
    const nextHeight = clampWindowHeight(
      targetHeight,
      effectiveMaxWindowH,
      MIN_WINDOW_HEIGHT,
    );
    deps.logDebug("resize:force-apply-request", {
      source,
      targetHeight,
      nextHeight,
      effectiveMaxWindowH,
      scrollLocked: isScrollLocked,
      deltaFromLast: nextHeight - lastWindowH,
    });

    deferredShrinkHeight = null;
    lastWindowH = nextHeight;
    pendingWindowHeightRequest = {
      height: nextHeight,
      source,
    };
    flushWindowHeightRequest();
  }

  function applyWindowHeight(targetHeight: number, source = "unknown"): void {
    const effectiveMaxWindowH = getEffectiveWindowMaxHeight();
    const nextHeight = clampWindowHeight(
      targetHeight,
      effectiveMaxWindowH,
      MIN_WINDOW_HEIGHT,
    );
    const disposition = classifyResize(
      nextHeight,
      lastWindowH,
      MIN_WINDOW_HEIGHT,
    );
    deps.logDebug("resize:apply-request", {
      source,
      targetHeight,
      nextHeight,
      effectiveMaxWindowH,
      scrollLocked: isScrollLocked,
      disposition,
      deltaFromLast: nextHeight - lastWindowH,
      deltaAbs: Math.abs(nextHeight - lastWindowH),
      hysteresisPx: RESIZE_HYSTERESIS_PX,
    });
    if (disposition === "skip") {
      // The content is back at the window's height, so a shrink queued while
      // it was briefly shorter (a loading placeholder, a tab switch) is stale.
      // Left queued, it cut the window short when the pointer left.
      deferredShrinkHeight = null;
      return;
    }
    if (!initialContentReady && disposition === "shrink") {
      deps.logDebug("resize:shrink-blocked-initial", {
        source,
        nextHeight,
        lastWindowH,
      });
      return;
    }
    if (chartHoverActive && chartHoverPinned && nextHeight > lastWindowH) {
      deps.logDebug("resize:grow-blocked-chart-hover", {
        source,
        nextHeight,
        lastWindowH,
      });
      return;
    }
    if (chartHoverActive && nextHeight < lastWindowH) {
      deps.logDebug("resize:shrink-blocked-chart-hover", {
        source,
        nextHeight,
        lastWindowH,
      });
      return;
    }
    // Defer shrink while the pointer is over the popover; remember the latest
    // target and collapse on mouse-leave. Only engage after the first paint so
    // the cold-launch settle (handled by the initialContentReady gate above)
    // is never deferred.
    if (
      initialContentReady &&
      deferShrinkWhilePointerOver &&
      mouseOverWindow &&
      nextHeight < lastWindowH
    ) {
      deferredShrinkHeight = nextHeight;
      deps.logDebug("resize:shrink-deferred-mouse-over", {
        source,
        nextHeight,
        lastWindowH,
      });
      return;
    }
    // Any height we actually apply supersedes a queued shrink (e.g. a grow
    // arrived while a shrink was pending) — keep the queue holding only the
    // latest still-pending desired height.
    deferredShrinkHeight = null;
    lastWindowH = nextHeight;
    pendingWindowHeightRequest = {
      height: nextHeight,
      source,
    };
    flushWindowHeightRequest();
  }

  function syncSize(
    source = "unknown",
  ): {
    rawMeasuredHeight: number;
    nextHeight: number;
    scrollLocked: boolean;
    effectiveMaxWindowH: number;
  } | null {
    const measurement = measureWindowHeight(`sync-${source}`);
    deps.logDebug("resize:sync-size", {
      source,
      rawMeasuredHeight: measurement?.rawMeasuredHeight ?? null,
      measuredHeight: measurement?.nextHeight ?? null,
      effectiveMaxWindowH:
        measurement?.effectiveMaxWindowH ?? getEffectiveWindowMaxHeight(),
      scrollLocked: measurement?.scrollLocked ?? isScrollLocked,
    });
    if (!measurement) return null;
    applyWindowHeight(measurement.nextHeight, source);
    return measurement;
  }

  function easeWindowHeight(progress: number): number {
    const t = Math.max(0, Math.min(progress, 1));
    const inverse = 1 - t;
    return 1 - inverse * inverse * inverse;
  }

  function shouldApplyAnimatedResizeFrame(
    now: number,
    lastAppliedAt: number,
    isFinalFrame: boolean,
  ): boolean {
    if (isFinalFrame) return true;
    return now - lastAppliedAt >= ANIMATED_RESIZE_FRAME_INTERVAL_MS;
  }

  function scheduleSettledResize(
    delay = RESIZE_SETTLE_DELAY_MS,
    source = "unknown",
  ): void {
    deps.logDebug("resize:schedule-settled", {
      source,
      delay,
    });
    clearPendingResize();
    resizeTimer = setTimeout(() => {
      resizeTimer = null;
      resizeRaf = requestAnimationFrame(() => {
        resizeRaf = requestAnimationFrame(() => {
          resizeRaf = 0;
          deps.logDebug("resize:settled-fire", {
            source,
          });
          syncSizeAndVerify(`${source}:settled`);
        });
      });
    }, delay);
  }

  // ── Public API ──

  function syncSizeAndVerify(source = "unknown"): void {
    deps.logDebug("resize:sync-and-verify", { source });
    const measurement = measureWindowHeight(`sync-${source}`);
    if (!measurement) return;
    applyMeasuredHeight(measurement, `${source}:sync`);
  }

  function reconcileWindowGeometry(source = "unknown"): void {
    deps.logDebug("resize:reconcile-window-geometry", { source });
    const measurement = measureWindowHeight(`reconcile-${source}`);
    if (!measurement) return;
    forceApplyWindowHeight(measurement.nextHeight, `${source}:reconcile`);
  }

  function animateWindowHeight(
    targetHeight: number,
    durationMs: number,
    source = "unknown",
  ): void {
    const startHeight =
      typeof window === "undefined" ? lastWindowH : window.innerHeight;
    const effectiveMaxWindowH = getEffectiveWindowMaxHeight();
    const nextHeight = clampWindowHeight(
      targetHeight,
      effectiveMaxWindowH,
      MIN_WINDOW_HEIGHT,
    );
    const disposition = classifyResize(
      nextHeight,
      startHeight,
      MIN_WINDOW_HEIGHT,
    );
    deps.logDebug("resize:animate-request", {
      source,
      durationMs,
      startHeight,
      targetHeight,
      nextHeight,
      effectiveMaxWindowH,
      scrollLocked: isScrollLocked,
      disposition,
    });

    if (disposition === "skip" || durationMs <= 0) {
      clearWindowHeightAnimation();
      applyWindowHeight(nextHeight, `${source}:immediate`);
      syncSizeAndVerify(`${source}:verify`);
      return;
    }

    clearPendingResize();
    clearWindowHeightAnimation();

    const animationToken = windowAnimationToken;
    const startedAt = performance.now();
    let lastFrameAppliedAt = Number.NEGATIVE_INFINITY;
    isWindowHeightAnimating = true;
    lastWindowH = startHeight;

    const step = (now: number) => {
      if (animationToken !== windowAnimationToken) return;

      const progress = Math.min((now - startedAt) / durationMs, 1);
      const eased = easeWindowHeight(progress);
      const interpolatedHeight = Math.round(
        startHeight + (nextHeight - startHeight) * eased,
      );
      if (
        shouldApplyAnimatedResizeFrame(
          now,
          lastFrameAppliedAt,
          progress >= 1,
        )
      ) {
        lastFrameAppliedAt = now;
        applyWindowHeight(interpolatedHeight, `${source}:frame`);
      }

      if (progress >= 1) {
        windowAnimationRaf = 0;
        isWindowHeightAnimating = false;
        // Final snap: measure and apply directly — no re-animation chain
        const finalMeasurement = measureWindowHeight(`${source}:complete`);
        if (finalMeasurement) {
          applyWindowHeight(
            finalMeasurement.nextHeight,
            `${source}:final`,
          );
        }
        return;
      }

      windowAnimationRaf = requestAnimationFrame(step);
    };

    windowAnimationRaf = requestAnimationFrame(step);
  }

  function followContentDuringTransition(
    durationMs: number,
    source: string,
  ): void {
    clearPendingResize();
    clearWindowHeightAnimation();

    const token = ++windowAnimationToken;
    isWindowHeightAnimating = true;
    const startedAt = performance.now();
    let lastFrameAppliedAt = Number.NEGATIVE_INFINITY;
    deps.logDebug("resize:follow-start", { source, durationMs });

    const step = (now: number) => {
      if (token !== windowAnimationToken) return;

      const elapsed = now - startedAt;
      const isFinalFrame = elapsed >= durationMs + 50;
      if (
        shouldApplyAnimatedResizeFrame(
          now,
          lastFrameAppliedAt,
          isFinalFrame,
        )
      ) {
        lastFrameAppliedAt = now;
        const measurement = measureWindowHeight(`${source}:follow`);
        if (measurement) {
          applyWindowHeight(measurement.nextHeight, `${source}:follow`);
        }
      }

      if (!isFinalFrame) {
        windowAnimationRaf = requestAnimationFrame(step);
      } else {
        windowAnimationRaf = 0;
        isWindowHeightAnimating = false;
        deps.logDebug("resize:follow-end", {
          source,
          elapsed: Math.round(elapsed),
        });
        const finalMeasurement = measureWindowHeight(`${source}:complete`);
        if (finalMeasurement) {
          applyWindowHeight(
            finalMeasurement.nextHeight,
            `${source}:final`,
          );
        }
      }
    };

    windowAnimationRaf = requestAnimationFrame(step);
  }

  function resizeToContent(source = "observer"): void {
    if (isWindowHeightAnimating) {
      deps.logDebug("resize:observer-skipped-animation", {
        source,
      });
      return;
    }
    pendingObserverSource = source;
    if (observerResizeRaf !== 0) return;

    observerResizeRaf = requestAnimationFrame(() => {
      observerResizeRaf = 0;
      const scheduledSource = pendingObserverSource;
      const measurement = measureWindowHeight(
        `resize-to-content-${scheduledSource}`,
      );
      const rawMeasuredHeight = measurement?.rawMeasuredHeight ?? null;
      const nextHeight = measurement?.nextHeight ?? null;
      const deltaFromLast =
        nextHeight == null ? null : nextHeight - lastWindowH;
      deps.logDebug("resize:observer-measure", {
        source: scheduledSource,
        rawMeasuredHeight,
        measuredHeight: nextHeight,
        effectiveMaxWindowH:
          measurement?.effectiveMaxWindowH ?? getEffectiveWindowMaxHeight(),
        scrollLocked: measurement?.scrollLocked ?? isScrollLocked,
        nextHeight,
        lastWindowH,
        deltaFromLast,
        deltaAbs: deltaFromLast == null ? null : Math.abs(deltaFromLast),
        hysteresisPx: RESIZE_HYSTERESIS_PX,
      });
      if (!measurement) return;
      applyMeasuredHeight(measurement, `${scheduledSource}:observer`);
    });
  }

  function handleBreakdownAccordionToggle(
    detail: AccordionToggleDetail,
  ): void {
    const direction = detail.expanding ? "expand" : "collapse";
    const source = `breakdown-${detail.scope}-${direction}`;
    const measurement = measureWindowHeight(`${source}:target`);
    if (!measurement) return;

    clearPendingResize();
    clearWindowHeightAnimation();
    applyWindowHeight(measurement.nextHeight, `${source}:target`);
  }

  function setChartHoverActive(active: boolean, transitionMs = 0): void {
    chartHoverActive = active;
    deps.logDebug("resize:chart-hover-active", { active, transitionMs });
    // Pinned, the open panel leaves the window alone; closing still ends on
    // a measured resize below.
    if (active && chartHoverPinned) return;
    if (transitionMs > 0) {
      // The detail panel unrolls / rolls up over `transitionMs`. Letting the
      // ResizeObserver chase it issues a native resize per notification, and
      // measuring once at the start sees the panel at height 0. The follow
      // loop instead resizes at most once per interval, ignores the observer
      // meanwhile, and ends on a measured snap. Shrinks stay blocked while
      // hover is active (see applyWindowHeight), so an opening follow only
      // ever grows.
      followContentDuringTransition(
        transitionMs,
        active ? "chart-hover-open" : "chart-hover-close",
      );
      return;
    }
    if (active) {
      // Apply one deterministic resize when detail panel appears,
      // then block observer-driven feedback while hover stays active.
      syncSizeAndVerify("chart-hover-start");
    } else {
      resizeToContent("chart-hover-end");
    }
  }

  function setMouseOverWindow(active: boolean): void {
    if (active === mouseOverWindow) return;
    mouseOverWindow = active;
    deps.logDebug("resize:mouse-over-window", {
      active,
      hasDeferredShrink: deferredShrinkHeight !== null,
    });
    if (!active && deferredShrinkHeight !== null) {
      // Pointer left — collapse to the latest desired height in ONE native
      // resize. This used to ease over 280ms via animateWindowHeight, which
      // issues a set_window_size_and_align call every ~32ms. On macOS each
      // of those is several synchronous main-thread hops plus a WKWebView
      // relayout of a transparent window, and because #app paints down to
      // the window's bottom edge every step visibly "folded" the card up in
      // stutter-steps. Worse, the pointer usually leaves on its way to click
      // another window, and the focus-loss hide (150ms after blur) cut the
      // animation off mid-fold. A single snap is what native popovers do.
      // The mouse gate is already cleared above, so this applies directly.
      const target = deferredShrinkHeight;
      deferredShrinkHeight = null;
      applyWindowHeight(target, "mouse-leave-flush");
    }
  }

  function setChartHoverPinned(pinned: boolean): void {
    chartHoverPinned = pinned;
  }

  function setAnchorEdge(edge: WindowAnchorEdge): void {
    deferShrinkWhilePointerOver = edge === "bottom";
    deps.logDebug("resize:anchor-edge", {
      edge,
      deferShrinkWhilePointerOver,
      hasDeferredShrink: deferredShrinkHeight !== null,
    });
    // A shrink queued before the edge was known has no reason to wait any more.
    if (!deferShrinkWhilePointerOver && deferredShrinkHeight !== null) {
      const target = deferredShrinkHeight;
      deferredShrinkHeight = null;
      applyWindowHeight(target, "anchor-edge-flush");
    }
  }

  function destroy(): void {
    if (resizeTimer) clearTimeout(resizeTimer);
    cancelAnimationFrame(resizeRaf);
    cancelAnimationFrame(observerResizeRaf);
    clearWindowHeightAnimation();
    resizeTimer = null;
    resizeRaf = 0;
    observerResizeRaf = 0;
  }

  void syncSize;
  void scheduleSettledResize;

  function markInitialContentReady(): void {
    if (initialContentReady) return;
    initialContentReady = true;
    deps.logDebug("resize:initial-content-ready", {
      lastWindowH,
      fixedWindowH,
    });
    syncSizeAndVerify("initial-content-ready");
  }

  return {
    syncSizeAndVerify,
    reconcileWindowGeometry,
    animateWindowHeight,
    followContentDuringTransition,
    resizeToContent,
    handleBreakdownAccordionToggle,
    refreshWindowMetrics,
    setChartHoverActive,
    setChartHoverPinned,
    setMouseOverWindow,
    setAnchorEdge,
    markInitialContentReady,
    destroy,
    getMaxWindowH: () => maxWindowH,
    getScrollThresholdH: () => scrollThresholdH,
    getIsScrollLocked: () => isScrollLocked,
    getFixedWindowH: () => fixedWindowH,
    getDisplayScale: () => displayScale,
  };
}
