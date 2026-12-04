/** Popover width at 100% Display Size; it grows with the text scale. */
export const WINDOW_WIDTH = 340;

/** Native window width for a text scale: the popover widens with its text. */
export function windowWidthForScale(scale: number): number {
  return Math.round(WINDOW_WIDTH * scale);
}
// Extra window padding created a visible native strip below the card,
// which read as a second bottom border in the popover.
export const WINDOW_HEIGHT_PADDING = 0;
export const MIN_WINDOW_HEIGHT = 100;
export const DEFAULT_MAX_WINDOW_HEIGHT = 2400;
export const WINDOW_MONITOR_MARGIN = 24;
/** When content height exceeds this ratio of screen work area, enable scrolling. */
export const SCROLL_THRESHOLD_RATIO = 0.75;
/* Height cap at 100% Display Size; it grows with the text scale. 560 rather
   than 500: the 5h view with two providers, their windows, and the Codex reset
   timeline runs past 500 and the tail hid under the sticky footer. */
export const SCROLL_THRESHOLD_CAP = 560;
export const RESIZE_SETTLE_DELAY_MS = 100;
/** Ignore sub-pixel / 1px oscillation between ResizeObserver and setSize (feedback loop). */
export const RESIZE_HYSTERESIS_PX = 3;

export type ResizeDisposition = "grow" | "shrink" | "skip";

export function measureTargetWindowHeight(contentHeight: number): number {
  return Math.ceil(contentHeight) + WINDOW_HEIGHT_PADDING;
}

export function clampWindowHeight(
  targetHeight: number,
  maxWindowHeight = DEFAULT_MAX_WINDOW_HEIGHT,
  minimumHeight = MIN_WINDOW_HEIGHT,
): number {
  const boundedMax = Math.max(maxWindowHeight, minimumHeight);
  return Math.max(minimumHeight, Math.min(targetHeight, boundedMax));
}

export function resolveEffectiveWindowMaxHeight(
  maxWindowHeight: number,
  scrollThresholdHeight: number,
  minimumHeight = MIN_WINDOW_HEIGHT,
): number {
  const finiteMax = Number.isFinite(maxWindowHeight) ? maxWindowHeight : DEFAULT_MAX_WINDOW_HEIGHT;
  const finiteScrollThreshold =
    Number.isFinite(scrollThresholdHeight) && scrollThresholdHeight > 0
      ? scrollThresholdHeight
      : finiteMax;

  return clampWindowHeight(
    Math.min(finiteMax, finiteScrollThreshold),
    finiteMax,
    minimumHeight,
  );
}

export function isWindowScrollLocked(
  contentHeight: number,
  effectiveMaxWindowHeight: number,
): boolean {
  if (!Number.isFinite(contentHeight) || contentHeight < MIN_WINDOW_HEIGHT) {
    return false;
  }

  return Number.isFinite(effectiveMaxWindowHeight) && contentHeight > effectiveMaxWindowHeight;
}

export function resolveMonitorMaxWindowHeight(
  workAreaPhysicalHeight: number,
  scaleFactor: number,
  fallbackMaxWindowHeight = DEFAULT_MAX_WINDOW_HEIGHT,
  monitorMargin = WINDOW_MONITOR_MARGIN,
): number {
  if (!Number.isFinite(workAreaPhysicalHeight) || workAreaPhysicalHeight <= 0) {
    return fallbackMaxWindowHeight;
  }

  if (!Number.isFinite(scaleFactor) || scaleFactor <= 0) {
    return fallbackMaxWindowHeight;
  }

  const logicalWorkAreaHeight = Math.floor(workAreaPhysicalHeight / scaleFactor) - monitorMargin;
  return clampWindowHeight(logicalWorkAreaHeight, fallbackMaxWindowHeight);
}

/** Returns the logical pixel height at which the window should enable scrolling. */
export function resolveScrollThresholdHeight(
  workAreaPhysicalHeight: number,
  scaleFactor: number,
  ratio = SCROLL_THRESHOLD_RATIO,
  cap = SCROLL_THRESHOLD_CAP,
): number {
  if (!Number.isFinite(workAreaPhysicalHeight) || workAreaPhysicalHeight <= 0) {
    return DEFAULT_MAX_WINDOW_HEIGHT;
  }
  if (!Number.isFinite(scaleFactor) || scaleFactor <= 0) {
    return DEFAULT_MAX_WINDOW_HEIGHT;
  }
  return Math.min(Math.floor((workAreaPhysicalHeight / scaleFactor) * ratio), cap);
}

export function classifyResize(
  targetHeight: number,
  lastWindowHeight: number,
  minimumHeight = MIN_WINDOW_HEIGHT,
  hysteresisPx = RESIZE_HYSTERESIS_PX,
): ResizeDisposition {
  if (!Number.isFinite(targetHeight) || targetHeight < minimumHeight) {
    return "skip";
  }

  const last = Number.isFinite(lastWindowHeight) ? lastWindowHeight : 0;
  const delta = targetHeight - last;
  if (last > 0 && Math.abs(delta) <= hysteresisPx) {
    return "skip";
  }
  if (delta === 0) {
    return "skip";
  }

  return delta > 0 ? "grow" : "shrink";
}


// ── Fixed window height ──

export const FIXED_HEIGHT_CAP = 560;
export const FIXED_HEIGHT_SCREEN_RATIO = 0.392;

export function resolveFixedWindowHeight(
  monitorPhysicalWidth: number,
  scaleFactor: number,
  cap = FIXED_HEIGHT_CAP,
  ratio = FIXED_HEIGHT_SCREEN_RATIO,
): number {
  if (!Number.isFinite(monitorPhysicalWidth) || monitorPhysicalWidth <= 0) {
    return cap;
  }
  if (!Number.isFinite(scaleFactor) || scaleFactor <= 0) {
    return cap;
  }
  const logicalWidth = monitorPhysicalWidth / scaleFactor;
  return Math.min(cap, Math.floor(logicalWidth * ratio));
}

// ── Display scale (text size by monitor size) ──

/**
 * Display Size scales the text (the --text-scale CSS variable) and the window
 * width. It never zooms the webview: a zoom grew borders, padding and controls
 * with the text, which made the popover look like a magnified phone widget on
 * big screens.
 *
 * Logical screen size that renders at 100%: a 1080p desktop screen. Every laptop
 * at its default scaling (MacBook Pro 16" is 1728 x 1117) stays at 100%; only
 * larger desktop monitors scale up.
 */
export const DISPLAY_SCALE_BASE_WIDTH = 1920;
export const DISPLAY_SCALE_BASE_HEIGHT = 1080;
/** Auto grows text by half of the screen's growth over the base size (1.15 on
 * a 2560 x 1440 or 3440 x 1440 screen)... */
const AUTO_TEXT_SCALE_RATE = 0.5;
/** ...and never past this; the fixed choices in Settings go higher. */
export const DISPLAY_SCALE_MAX = 1.3;
/** Auto scale is rounded to 1/20 (5%) steps so tiny monitor differences don't change it. */
const DISPLAY_SCALE_STEPS_PER_UNIT = 20;

export const SUPPORTED_DISPLAY_SCALES = ["auto", "1", "1.15", "1.3", "1.5"] as const;
export type DisplayScaleSetting = (typeof SUPPORTED_DISPLAY_SCALES)[number];
export const DEFAULT_DISPLAY_SCALE: DisplayScaleSetting = "auto";

export function resolveAutoDisplayScale(
  physicalWidth: number,
  physicalHeight: number,
  scaleFactor: number,
): number {
  if (
    !Number.isFinite(physicalWidth) || physicalWidth <= 0 ||
    !Number.isFinite(physicalHeight) || physicalHeight <= 0 ||
    !Number.isFinite(scaleFactor) || scaleFactor <= 0
  ) {
    return 1;
  }
  const ratio = Math.min(
    physicalWidth / scaleFactor / DISPLAY_SCALE_BASE_WIDTH,
    physicalHeight / scaleFactor / DISPLAY_SCALE_BASE_HEIGHT,
  );
  const scale = 1 + (ratio - 1) * AUTO_TEXT_SCALE_RATE;
  const stepped = Math.round(scale * DISPLAY_SCALE_STEPS_PER_UNIT) / DISPLAY_SCALE_STEPS_PER_UNIT;
  return Math.min(DISPLAY_SCALE_MAX, Math.max(1, stepped));
}

export function resolveDisplayScale(
  setting: DisplayScaleSetting,
  monitor: { size: { width: number; height: number }; scaleFactor: number } | null,
): number {
  if (setting !== "auto") return Number(setting);
  if (!monitor) return 1;
  return resolveAutoDisplayScale(monitor.size.width, monitor.size.height, monitor.scaleFactor);
}
