<script lang="ts">
  import { tr } from "../i18n/index.js";
  import { tick, untrack } from "svelte";
  import { Tween } from "svelte/motion";
  import { cubicOut } from "svelte/easing";
  import { fade } from "svelte/transition";
  import { modelColor, formatCost, formatModelCost, formatTokens, formatAxisTokens, currencySymbol, convertCost, deviceColor, deviceDisplayNames } from "../utils/format.js";
  import { settings } from "../stores/settings.js";
  import { activeOffset, activePeriod, chartMetric, chartMode, chartSegmentMode, chartShowTotal } from "../stores/usage.js";
  import { logger } from "../utils/logger.js";
  import type { ChartBucket, ChartHoverDetail } from "../types/index.js";
  import { filterVisibleChartBuckets, getXAxisLabels } from "./chartBuckets.js";
  import { lineChartPeak, lineSeriesValues } from "./chartLines.js";
  import { pieHitSectorPaths } from "./pieHitAreas.js";
  import { disclosureMotion } from "../utils/disclosureMotion.js";
  import { scrollFade } from "../utils/scrollFade.js";
  import { createStickyHover } from "../utils/stickyHover.js";

  import { isWindows } from "../utils/platform.js";
  import { invoke } from "@tauri-apps/api/core";

  let detailAbove = $state(false);

  if (isWindows()) {
    invoke<string>("get_window_anchor_edge").then((edge) => {
      detailAbove = edge === "bottom";
    }).catch(() => {});
  }
  const DETAIL_CONFIG = {
    HOVER_DELAY_MS: 50,
    /** Grace period after the pointer leaves the chart before the panel rolls
     * up; long enough to re-enter after an overshoot, short enough that the
     * dismissal does not read as lag. */
    LEAVE_DELAY_MS: 150,
    /** Height animation of the detail panel (see disclosureMotion). The
     * window follows the content for the same duration, so keep these in
     * step with what the resize loop can track smoothly. */
    OPEN_MS: 200,
    CLOSE_MS: 200,
  } as const;

  interface Props {
    buckets: ChartBucket[];
    dataKey: string;
    deviceBuckets?: ChartBucket[] | null;
    /** Null hides the "by project" option. */
    projectBuckets?: ChartBucket[] | null;
  }
  let { buckets, dataKey, deviceBuckets, projectBuckets }: Props = $props();

  // Project segments share the device palette; "No project" stays gray.
  // (A fixed color: SVG fill attributes do not resolve CSS variables.)
  function projectColor(key: string): string {
    return key === "project:none" ? "#9a9a9a" : deviceColor(key);
  }

  // Color function based on segment mode.
  let segmentColorFn = $derived(
    $chartSegmentMode === "device" && deviceBuckets
      ? deviceColor
      : $chartSegmentMode === "project" && projectBuckets
        ? projectColor
        : modelColor
  );

  // Auto-reset to "model" when the selected split's buckets disappear.
  $effect(() => {
    if ((!deviceBuckets && $chartSegmentMode === "device") || (!projectBuckets && $chartSegmentMode === "project")) {
      chartSegmentMode.set("model");
    }
  });

  let hiddenModels = $state<string[]>([]);
  $effect(() => {
    const unsub = settings.subscribe((s) => (hiddenModels = s.hiddenModels));
    return unsub;
  });

  let segmentNoun = $derived(
    $chartSegmentMode === "device" && deviceBuckets
      ? $tr.chart.nounDevice
      : $chartSegmentMode === "project" && projectBuckets
        ? $tr.chart.nounProject
        : $tr.chart.nounModel
  );

  // Select active buckets based on segment mode.
  let activeBuckets = $derived(
    $chartSegmentMode === "device" && deviceBuckets
      ? deviceBuckets
      : $chartSegmentMode === "project" && projectBuckets
        ? projectBuckets
        : buckets
  );

  // The chart plots either cost or tokens; everything below reads `val`.
  let byTokens = $derived($chartMetric === "tokens");
  function val(s: { cost: number; tokens: number }): number {
    return byTokens ? s.tokens : s.cost;
  }
  function fmtVal(v: number): string {
    return byTokens ? formatTokens(v) : formatCost(v);
  }

  // Filter hidden models from buckets (only applies in model mode); `total`
  // is in the chosen metric.
  let filteredBuckets = $derived(
    activeBuckets.map((b) => {
      const segs = $chartSegmentMode === "model"
        ? b.segments.filter((s) => !hiddenModels.includes(s.model_key))
        : b.segments;
      return { ...b, label: $tr.chart.bucketLabel(b.label, b.sort_key), segments: segs, total: segs.reduce((sum, s) => sum + val(s), 0) };
    })
  );
  let visibleBuckets = $derived(filterVisibleChartBuckets(filteredBuckets, $activePeriod, $activeOffset));
  let xAxisLabels = $derived(getXAxisLabels(visibleBuckets));

  const CHART_H = 108;
  const CHART_W = 280; // SVG viewbox width (y-axis labels sit outside)
  let hoveredIdx = $state(-1);

  // The detail panel has two pieces of state: `displayedIdx` says which
  // bucket's rows are in the DOM, `detailOpen` says whether the panel is
  // unrolled. They diverge only while the panel rolls up — the rows stay
  // mounted (at a shrinking height) until the motion settles, otherwise the
  // collapse has nothing to show and the panel just vanishes.
  let displayedIdx = $state(-1);
  let detailOpen = $state(false);
  let hoverTimer: ReturnType<typeof setTimeout> | null = null;
  let leaveTimer: ReturnType<typeof setTimeout> | null = null;
  let previousDataKey = $state("");
  let chartContainerEl: HTMLDivElement | null = null;

  let displayed = $derived(displayedIdx >= 0 ? visibleBuckets[displayedIdx] ?? null : null);

  function isPointerInsideChartContainer(): boolean {
    return Boolean(chartContainerEl?.matches(":hover"));
  }

  function prefersReducedMotion(): boolean {
    return Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
  }

  /** Tell the window sizing loop the panel is opening/closing and for how
   * long its height animates (0 = it changed at once). */
  function dispatchChartHover(active: boolean, durationMs?: number) {
    const animated = durationMs ?? (active ? DETAIL_CONFIG.OPEN_MS : DETAIL_CONFIG.CLOSE_MS);
    const detail: ChartHoverDetail = {
      active,
      durationMs: prefersReducedMotion() ? 0 : animated,
    };
    window.dispatchEvent(new CustomEvent<ChartHoverDetail>("chart-hover", { detail }));
  }

  async function openDetail(i: number) {
    const wasOpen = detailOpen;
    displayedIdx = i;
    // Let the rows mount before the action measures them for the unroll.
    await tick();
    detailOpen = true;
    await tick();
    // Swapping rows while open changes the height at once (no motion), so the
    // window takes one measured resize; a fresh open follows the unroll.
    dispatchChartHover(true, wasOpen ? 0 : undefined);
  }

  function closeDetail(durationMs?: number) {
    if (!detailOpen) return;
    detailOpen = false;
    dispatchChartHover(false, durationMs);
  }

  /** disclosureMotion reports the roll-up finished: now the rows can go. */
  function onDetailSettled(open: boolean) {
    if (!open && !detailOpen) displayedIdx = -1;
  }

  function onEnter(i: number) {
    if (leaveTimer) { clearTimeout(leaveTimer); leaveTimer = null; }
    hoveredIdx = i;
    if (hoverTimer) { clearTimeout(hoverTimer); hoverTimer = null; }
    const hasDetail = (visibleBuckets[i]?.total ?? 0) > 0;
    if (!hasDetail) {
      closeDetail();
      return;
    }

    if (DETAIL_CONFIG.HOVER_DELAY_MS > 0) {
      hoverTimer = setTimeout(() => {
        hoverTimer = null;
        if (hoveredIdx === i) void openDetail(i);
      }, DETAIL_CONFIG.HOVER_DELAY_MS);
    } else {
      void openDetail(i);
    }
  }

  function onLeave() {
    hoveredIdx = -1;
    if (hoverTimer) { clearTimeout(hoverTimer); hoverTimer = null; }
    if (leaveTimer) clearTimeout(leaveTimer);
    leaveTimer = setTimeout(() => {
      leaveTimer = null;
      if (hoveredIdx >= 0) return;
      if (isPointerInsideChartContainer()) return;
      closeDetail();
    }, DETAIL_CONFIG.LEAVE_DELAY_MS);
  }

  function clearHoverAndDetailState() {
    if (hoverTimer) { clearTimeout(hoverTimer); hoverTimer = null; }
    if (leaveTimer) { clearTimeout(leaveTimer); leaveTimer = null; }
    hoveredIdx = -1;
    // The buckets changed underneath the panel, so its rows are stale: drop
    // them now rather than rolling up someone else's data.
    displayedIdx = -1;
    if (detailOpen) {
      closeDetail();
    } else {
      // Keeps the sizing loop's hover flag in sync and remeasures the view.
      dispatchChartHover(false, 0);
    }
  }

  // Reset on tab / provider / offset change.
  $effect(() => {
    if (previousDataKey === "") { previousDataKey = dataKey; return; }
    if (dataKey === previousDataKey) return;
    previousDataKey = dataKey;
    clearHoverAndDetailState();
  });

  $effect(() => {
    const bucketCount = visibleBuckets.length;
    const shouldClear = hoveredIdx >= bucketCount || displayedIdx >= bucketCount;
    if (shouldClear) clearHoverAndDetailState();
  });


  $effect(() => {
    return () => {
      if (hoverTimer) clearTimeout(hoverTimer);
      if (leaveTimer) clearTimeout(leaveTimer);
      sliceHover.dispose();
      // Unmounting mid-hover must not leave the window's shrink gate closed.
      if (detailOpen) dispatchChartHover(false, 0);
    };
  });

  // In device-segment mode, map raw device keys → friendly display names
  // (collision-aware). Null in model mode so model names render unchanged.
  let deviceNameMap = $derived.by(() => {
    if ($chartSegmentMode !== "device") return null;
    const keys = new Set<string>();
    for (const b of visibleBuckets) {
      for (const s of b.segments) keys.add(s.model_key);
    }
    return deviceDisplayNames(keys);
  });
  function segDisplayName(modelKey: string, modelName: string): string {
    if (modelKey === "project:none") return $tr.breakdown.noProject;
    if (modelKey === "project:other") return $tr.chart.otherProjects;
    return deviceNameMap ? (deviceNameMap.get(modelKey) ?? modelName) : modelName;
  }

  let legendModels = $derived(() => {
    const agg = new Map<string, { key: string; name: string; cost: number }>();
    for (const b of visibleBuckets) {
      for (const s of b.segments) {
        const existing = agg.get(s.model_key);
        if (existing) {
          existing.cost += val(s);
        } else {
          agg.set(s.model_key, { key: s.model_key, name: segDisplayName(s.model_key, s.model), cost: val(s) });
        }
      }
    }
    return Array.from(agg.values())
      .sort((a, b) => b.cost - a.cost)
      .map(({ key, name }) => ({ key, name }));
  });

  // Line chart series: each model's own value per bucket (the lines overlap,
  // they don't stack), plus a neutral total line once two models share it.
  let lineValues = $derived(lineSeriesValues(visibleBuckets, legendModels().map((m) => m.key), val));
  let bucketTotals = $derived(visibleBuckets.map((b) => b.total));
  let hasTotalLine = $derived(lineValues.length > 1);
  let showTotal = $derived(hasTotalLine && $chartShowTotal);

  // Bars stack, so the busiest bucket's total sets their scale; the line chart
  // fits whatever it currently draws.
  let maxCost = $derived(Math.max(
    $chartMode === "line"
      ? lineChartPeak(lineValues, bucketTotals, showTotal)
      : Math.max(...bucketTotals),
    0.01,
  ));

  // Toggling the total line refits the axis. The plot's scale glides to the
  // new fit so the model lines ease to their heights rather than jump; data,
  // tab and metric changes still land at once.
  const SCALE_GLIDE_MS = 320;
  const TOTAL_FADE_MS = 200;
  const plotMax = new Tween(untrack(() => niceMax(maxCost)), { easing: cubicOut });
  let glideScale = false;
  $effect.pre(() => {
    const target = niceMax(maxCost);
    plotMax.set(target, { duration: glideScale && !prefersReducedMotion() ? SCALE_GLIDE_MS : 0 });
  });

  // After a toggle the total line only fades; the draw-in belongs to the
  // chart's entrance, which re-keying (tab, mode, metric) brings back.
  let totalToggled = $state(false);
  $effect(() => {
    void dataKey; void $chartMode; void $chartMetric;
    totalToggled = false;
  });

  async function toggleTotal() {
    logger.info("chart", `Total line: ${showTotal ? "off" : "on"}`);
    totalToggled = true;
    glideScale = true;
    chartShowTotal.update((on) => !on);
    await tick();
    glideScale = false;
  }

  function totalFadeMs(): number {
    return prefersReducedMotion() ? 0 : TOTAL_FADE_MS;
  }

  // Y-axis ticks (3 ticks: 0, mid, max)
  // Read from the plot's scale, so while it glides after a Total toggle the
  // labels count along with the lines; at any other time it equals the target.
  let yTicks = $derived(() => {
    const nice = plotMax.current;
    return [
      { val: nice, y: 0 },
      { val: nice / 2, y: CHART_H / 2 },
      { val: 0, y: CHART_H },
    ];
  });

  function niceMax(v: number): number {
    if (byTokens) {
      // 1 / 2 / 5 × 10^k, so the half-way tick stays a round number too.
      const p = 10 ** Math.floor(Math.log10(Math.max(v, 1)));
      return [1, 2, 5, 10].map((m) => m * p).find((s) => v <= s) ?? 10 * p;
    }
    const steps = [0.5, 1, 2, 5, 10, 15, 20, 30, 50, 75, 100, 150, 200, 300, 500, 750, 1000];
    for (const s of steps) {
      if (v <= s) return s;
    }
    return Math.ceil(v / 500) * 500;
  }

  function yLabel(v: number): string {
    if (byTokens) return formatAxisTokens(v);
    const sym = currencySymbol();
    const c = convertCost(v);
    if (c === 0) return `${sym}0`;
    if (c < 1) return `${sym}${c.toFixed(2)}`;
    return `${sym}${Math.round(c)}`;
  }

  function sortedSegments(bucket: ChartBucket | null): ChartBucket["segments"] {
    if (!bucket) return [];
    // Merge segments with the same model_key (e.g. from local + remote devices).
    const merged = new Map<string, ChartBucket["segments"][0]>();
    for (const seg of bucket.segments) {
      const existing = merged.get(seg.model_key);
      if (existing) {
        existing.cost += seg.cost;
        existing.tokens += seg.tokens;
        existing.pricing_available = existing.pricing_available !== false && seg.pricing_available !== false;
      } else {
        merged.set(seg.model_key, { ...seg });
      }
    }
    return Array.from(merged.values()).sort((a, b) => val(b) - val(a));
  }


  // Pie chart: aggregate visible buckets by model/device key.
  let pieSlices = $derived(() => {
    const merged = new Map<string, { key: string; name: string; cost: number; tokens: number }>();
    for (const b of visibleBuckets) {
      for (const s of b.segments) {
        const existing = merged.get(s.model_key);
        if (existing) {
          existing.cost += s.cost;
          existing.tokens += s.tokens;
        } else {
          merged.set(s.model_key, { key: s.model_key, name: segDisplayName(s.model_key, s.model), cost: s.cost, tokens: s.tokens });
        }
      }
    }
    return Array.from(merged.values()).filter((s) => val(s) > 0).sort((a, b) => val(b) - val(a));
  });
  let pieTotal = $derived(pieSlices().reduce((sum, s) => sum + val(s), 0));
  let hoveredSlice = $state(-1);
  /** Grace before the centre falls back to the total after the pointer leaves
   * a slice or row. Slices and rows are hit-tested without gaps (see the hit
   * sectors and the row borders), so this only covers the stretch between the
   * donut and the list and a pointer skimming past the ring's outer edge. */
  const PIE_LEAVE_DELAY_MS = 150;
  const sliceHover = createStickyHover({
    leaveDelayMs: PIE_LEAVE_DELAY_MS,
    onChange: (i) => { hoveredSlice = i; },
  });

  // Donut geometry: square viewBox, laid out as a fixed square on the left of
  // a flex row with the breakdown panel filling the rest.
  const PIE_VB = 100;
  const PIE_CX = PIE_VB / 2;
  const PIE_CY = PIE_VB / 2;
  const PIE_R_OUTER = 44;
  const PIE_R_INNER = 34;
  const PIE_GAP_RAD = 0.018;
  /** The hit sectors reach a little past the ring so a pointer skimming its
   * outer edge stays on the slice. */
  const PIE_HIT_PAD = 2;

  /** `path` draws the ring segment; `hit` is its gapless sector for hover. */
  interface PieArc { key: string; name: string; value: number; path: string; hit: string; pct: number; }

  let pieArcs = $derived((): PieArc[] => {
    const slices = pieSlices();
    const total = pieTotal;
    if (total <= 0 || slices.length === 0) return [];
    const hits = pieHitSectorPaths(slices.map((s) => val(s)), PIE_CX, PIE_CY, PIE_R_OUTER + PIE_HIT_PAD);
    if (slices.length === 1) {
      return [{
        key: slices[0].key,
        name: slices[0].name,
        value: val(slices[0]),
        path: donutFullRing(),
        hit: hits[0],
        pct: 1,
      }];
    }
    let angle = -Math.PI / 2;
    return slices.map((s, i) => {
      const span = (val(s) / total) * Math.PI * 2;
      const a0 = angle + PIE_GAP_RAD / 2;
      const a1 = angle + span - PIE_GAP_RAD / 2;
      const arc: PieArc = {
        key: s.key,
        name: s.name,
        value: val(s),
        path: donutArc(a0, a1),
        hit: hits[i],
        pct: val(s) / total,
      };
      angle += span;
      return arc;
    });
  });

  function donutArc(a0: number, a1: number): string {
    const large = a1 - a0 > Math.PI ? 1 : 0;
    const x0o = PIE_CX + PIE_R_OUTER * Math.cos(a0);
    const y0o = PIE_CY + PIE_R_OUTER * Math.sin(a0);
    const x1o = PIE_CX + PIE_R_OUTER * Math.cos(a1);
    const y1o = PIE_CY + PIE_R_OUTER * Math.sin(a1);
    const x0i = PIE_CX + PIE_R_INNER * Math.cos(a1);
    const y0i = PIE_CY + PIE_R_INNER * Math.sin(a1);
    const x1i = PIE_CX + PIE_R_INNER * Math.cos(a0);
    const y1i = PIE_CY + PIE_R_INNER * Math.sin(a0);
    return `M ${x0o} ${y0o} A ${PIE_R_OUTER} ${PIE_R_OUTER} 0 ${large} 1 ${x1o} ${y1o} L ${x0i} ${y0i} A ${PIE_R_INNER} ${PIE_R_INNER} 0 ${large} 0 ${x1i} ${y1i} Z`;
  }

  function donutFullRing(): string {
    const ro = PIE_R_OUTER;
    const ri = PIE_R_INNER;
    return `M ${PIE_CX - ro} ${PIE_CY} a ${ro} ${ro} 0 1 0 ${ro * 2} 0 a ${ro} ${ro} 0 1 0 ${-ro * 2} 0 M ${PIE_CX - ri} ${PIE_CY} a ${ri} ${ri} 0 1 1 ${ri * 2} 0 a ${ri} ${ri} 0 1 1 ${-ri * 2} 0`;
  }

  function sliceAriaLabel(arc: PieArc): string {
    return `${arc.name}: ${fmtVal(arc.value)} (${(arc.pct * 100).toFixed(1)}%)`;
  }

  // Bar chart geometry — fill full width, small gaps
  let barGap = $derived(
    visibleBuckets.length > 1
      ? Math.max(Math.min(2, CHART_W / visibleBuckets.length * 0.15), 1)
      : 1
  );
  let barWidth = $derived(
    visibleBuckets.length > 0
      ? (CHART_W - barGap * Math.max(visibleBuckets.length - 1, 0)) / visibleBuckets.length
      : CHART_W
  );

  function barX(i: number): number {
    return i * (barWidth + barGap);
  }

  // Line chart: one overlapping (unstacked) line per model, on the gliding scale.
  let lineData = $derived(() =>
    legendModels().map((m, si) => ({ key: m.key, name: m.name, points: linePoints(lineValues[si], plotMax.current) })),
  );

  // The total line always sits on the totals' own scale, which is the plot's
  // whenever it shows: it fades in place while the model lines glide around it.
  let totalPoints = $derived(
    hasTotalLine ? linePoints(bucketTotals, niceMax(Math.max(...bucketTotals, 0.01))) : [],
  );

  function linePoints(values: number[], niceM: number): Array<{x: number; y: number}> {
    const n = visibleBuckets.length;
    const stepX = n > 1 ? CHART_W / (n - 1) : CHART_W / 2;
    return values.map((v, i) => ({
      x: n > 1 ? i * stepX : CHART_W / 2,
      y: CHART_H - (v / niceM) * CHART_H,
    }));
  }

  // Smooth SVG path from points (cardinal spline approximation)
  function smoothPath(pts: Array<{x: number; y: number}>): string {
    if (pts.length === 0) return "";
    if (pts.length === 1) return `M${pts[0].x},${pts[0].y}`;
    let d = `M${pts[0].x},${pts[0].y}`;
    for (let i = 1; i < pts.length; i++) {
      const prev = pts[i - 1];
      const curr = pts[i];
      const cpx = (prev.x + curr.x) / 2;
      d += ` C${cpx},${prev.y} ${cpx},${curr.y} ${curr.x},${curr.y}`;
    }
    return d;
  }

  function areaPath(pts: Array<{x: number; y: number}>): string {
    if (pts.length === 0) return "";
    const line = smoothPath(pts);
    const last = pts[pts.length - 1];
    const first = pts[0];
    return `${line} L${last.x},${CHART_H} L${first.x},${CHART_H} Z`;
  }

  function bucketAriaLabel(bucket: ChartBucket): string {
    return `${bucket.label}: ${fmtVal(bucket.total)}`;
  }

</script>

<div
  class="ch"
  class:detail-above={detailAbove}
  bind:this={chartContainerEl}
  onmouseleave={onLeave}
  role="region"
  aria-label={$tr.chart.aria}
>
  <div class="ch-top">
    <div class="ch-left">
      <span class="ch-t">{$tr.chart.title(byTokens, segmentNoun)}</span>
      {#if $chartMode === "line" && hasTotalLine}
        <!-- Legend chip for the total line: labels it and toggles it -->
        <button
          type="button"
          class="total-chip"
          class:on={showTotal}
          aria-pressed={showTotal}
          title={showTotal ? $tr.chart.hideTotalLine : $tr.chart.showTotalLine}
          onclick={toggleTotal}
          transition:fade={{ duration: prefersReducedMotion() ? 0 : 120 }}
        >
          <svg class="total-swatch" width="14" height="6" viewBox="0 0 14 6" aria-hidden="true">
            <!-- Each side's stroke stops at the dot's edge, never inside it -->
            <path class="swatch-seg track left" d="M0.5,3 H4.8" pathLength="1"/>
            <path class="swatch-seg ink left" d="M0.5,3 H4.8" pathLength="1"/>
            <path class="swatch-seg track right" d="M9.2,3 H13.5" pathLength="1"/>
            <path class="swatch-seg ink right" d="M9.2,3 H13.5" pathLength="1"/>
            <circle class="swatch-ring" cx="7" cy="3" r="1.75"/>
            <circle class="swatch-fill" cx="7" cy="3" r="2.25"/>
          </svg>
          {$tr.chart.total}
        </button>
      {/if}
    </div>
    <div class="ch-right">
      <div class="mode-toggle seg-toggle">
        <button type="button" class:on={!byTokens} aria-pressed={!byTokens} title={$tr.chart.showCost} onclick={() => chartMetric.set("cost")}>{currencySymbol()}</button>
        <button type="button" class:on={byTokens} aria-pressed={byTokens} title={$tr.chart.showTokens} onclick={() => chartMetric.set("tokens")}>T</button>
      </div>
      {#if deviceBuckets || projectBuckets}
        <div class="mode-toggle seg-toggle">
          <button type="button" class:on={$chartSegmentMode === "model"} title={$tr.chart.byModel} onclick={() => { logger.info("chart", "Segment: model"); chartSegmentMode.set("model"); }}>M</button>
          {#if deviceBuckets}
            <button type="button" class:on={$chartSegmentMode === "device"} title={$tr.chart.byDevice} onclick={() => { logger.info("chart", "Segment: device"); chartSegmentMode.set("device"); }}>D</button>
          {/if}
          {#if projectBuckets}
            <button type="button" class:on={$chartSegmentMode === "project"} title={$tr.chart.byProject} onclick={() => { logger.info("chart", "Segment: project"); chartSegmentMode.set("project"); }}>P</button>
          {/if}
        </div>
      {/if}
      <div class="mode-toggle">
        <button
          type="button"
          class:on={$chartMode === "bar"}
          aria-label={$tr.chart.showBar}
          aria-pressed={$chartMode === "bar"}
          title={$tr.chart.showBar}
          onclick={() => { logger.info("chart", "Mode: bar"); chartMode.set("bar"); }}
        >
          <svg width="10" height="10" viewBox="0 0 10 10">
            <rect x="1" y="4" width="2" height="6" rx=".5" fill="currentColor"/>
            <rect x="4" y="1" width="2" height="9" rx=".5" fill="currentColor"/>
            <rect x="7" y="3" width="2" height="7" rx=".5" fill="currentColor"/>
          </svg>
        </button>
        <button
          type="button"
          class:on={$chartMode === "line"}
          aria-label={$tr.chart.showLine}
          aria-pressed={$chartMode === "line"}
          title={$tr.chart.showLine}
          onclick={() => { logger.info("chart", "Mode: line"); chartMode.set("line"); }}
        >
          <svg width="10" height="10" viewBox="0 0 10 10">
            <path d="M1,7 C3,3 5,5 9,2" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linecap="round"/>
          </svg>
        </button>
        <button
          type="button"
          class:on={$chartMode === "pie"}
          aria-label={$tr.chart.showPie}
          aria-pressed={$chartMode === "pie"}
          title={$tr.chart.showPie}
          onclick={() => { logger.info("chart", "Mode: pie"); chartMode.set("pie"); }}
        >
          <svg width="10" height="10" viewBox="0 0 10 10">
            <circle cx="5" cy="5" r="4" fill="none" stroke="currentColor" stroke-width="1"/>
            <path d="M5,5 L5,1 A4,4 0 0 1 8.46,7 Z" fill="currentColor"/>
          </svg>
        </button>
      </div>
    </div>
  </div>

  <div
    class="detail"
    class:open={detailOpen}
    aria-hidden={!detailOpen}
    use:disclosureMotion={{
      open: detailOpen,
      openMs: DETAIL_CONFIG.OPEN_MS,
      closeMs: DETAIL_CONFIG.CLOSE_MS,
      onSettled: onDetailSettled,
    }}
  >
    {#if displayed}
      {@const segs = sortedSegments(displayed)}
      <div class="detail-inner">
        <div class="detail-head">
          <span class="detail-label">{displayed.label}</span>
          <span class="detail-total">{fmtVal(displayed.total)}</span>
        </div>
        {#if segs.length > 0}
          <div class="detail-rows">
            {#each segs as seg}
              <div class="detail-row">
                <span class="detail-dot" style="background:{segmentColorFn(seg.model_key)}"></span>
                <span class="detail-name">{segDisplayName(seg.model_key, seg.model)}</span>
                <span class="detail-cost">{byTokens ? formatTokens(seg.tokens) : formatModelCost(seg.cost, seg.pricing_available, seg.model_key, $tr)}</span>
              </div>
            {/each}
          </div>
        {/if}
      </div>
    {/if}
  </div>

  <div class="chart-body" class:pie-mode={$chartMode === "pie"}>
    <!-- Y-axis labels (hidden in pie mode) -->
    {#if $chartMode !== "pie"}
      <div class="y-axis">
        {#each yTicks() as tick}
          <span class="y-label" style="top: {tick.y}px">{yLabel(tick.val)}</span>
        {/each}
      </div>
    {/if}

    <!-- Chart area -->
    <div class="chart-area">
      {#key `${dataKey}-${$chartMode}-${$chartMetric}`}
      <div class="chart-fade">
        {#if $chartMode === "pie"}
          <!-- PIE / DONUT CHART -->
          {@const arcs = pieArcs()}
          {@const total = pieTotal}
          <div
            class="pie-wrap"
            role="group"
            aria-label={$tr.chart.costShareAria(segmentNoun)}
            onmouseleave={() => sliceHover.clear()}
          >
            {#if arcs.length === 0}
              <div class="pie-empty-state">{$tr.chart.noData}</div>
            {:else}
              {@const focus = hoveredSlice >= 0 ? arcs[hoveredSlice] : null}
              <svg viewBox="0 0 {PIE_VB} {PIE_VB}" preserveAspectRatio="xMidYMid meet" class="pie-donut">
                <g class="pie-rings">
                  {#each arcs as arc, i}
                    <path
                      d={arc.path}
                      fill={segmentColorFn(arc.key)}
                      class="pie-slice"
                      class:dim={hoveredSlice !== -1 && hoveredSlice !== i}
                      class:active={hoveredSlice === i}
                      style="--delay: {i * 0.05}s"
                      role="img"
                      aria-label={sliceAriaLabel(arc)}
                    />
                  {/each}
                </g>
                <text x={PIE_CX} y={PIE_CY - 5} text-anchor="middle" dominant-baseline="central" class="pie-center-label">
                  {focus ? focus.name : $tr.chart.total}
                </text>
                <text x={PIE_CX} y={PIE_CY + 7} text-anchor="middle" dominant-baseline="central" class="pie-center-value">
                  {focus ? `${(focus.pct * 100).toFixed(1)}%` : fmtVal(total)}
                </text>
                <!-- Gapless hit sectors over the whole disc: inside it the
                     pointer is always on exactly one slice, so sliding between
                     two categories never crosses a spot nobody owns (the ring
                     gaps, the hole) and the centre never flashes the total on
                     the way. -->
                <g class="pie-hit" aria-hidden="true">
                  {#each arcs as arc, i}
                    <path
                      d={arc.hit}
                      class="pie-hit-sector"
                      role="presentation"
                      onmouseenter={() => sliceHover.enter(i)}
                      onmouseleave={() => sliceHover.leave()}
                    />
                  {/each}
                </g>
              </svg>

              <ul class="pie-breakdown" role="list" use:scrollFade>
                {#each arcs as arc, i}
                  <li
                    class="pie-row"
                    class:active={hoveredSlice === i}
                    style="--delay: {i * 0.04 + 0.08}s"
                    onmouseenter={() => sliceHover.enter(i)}
                    onmouseleave={() => sliceHover.leave()}
                  >
                    <span class="pie-row-dot" style="background:{segmentColorFn(arc.key)}"></span>
                    <span class="pie-row-name" title={arc.name}>{arc.name}</span>
                    <span class="pie-row-pct">{(arc.pct * 100).toFixed(0)}%</span>
                    <span class="pie-row-cost">{fmtVal(arc.value)}</span>
                  </li>
                {/each}
              </ul>
            {/if}
          </div>

        {:else if $chartMode === "bar"}
          <!-- BAR CHART -->
          <svg viewBox="0 0 {CHART_W} {CHART_H}" preserveAspectRatio="none" class="chart-svg">
            <!-- Grid lines -->
            {#each yTicks() as tick}
              <line x1="0" y1={tick.y} x2={CHART_W} y2={tick.y} style="stroke: var(--border-subtle)" stroke-width="0.5"/>
            {/each}

            {#each visibleBuckets as bucket, i}
              {@const niceM = niceMax(maxCost)}
              {@const x = barX(i)}
              {@const isActive = hoveredIdx === i}
              {@const segs = sortedSegments(bucket)}
              <g
                class="bar-group"
                role="img"
                aria-label={bucketAriaLabel(bucket)}
                onmouseenter={() => onEnter(i)}
                style="cursor:pointer; --delay: {(i / Math.max(visibleBuckets.length - 1, 1)) * 0.35 + 0.04}s;"
              >
                <!-- Invisible hit area -->
                <rect x={x - 1} y="0" width={barWidth + 2} height={CHART_H} fill="transparent"/>

                <!-- Stacked segments (bottom to top, sorted by cost desc) -->
                {#each segs as seg, si}
                  {@const segH = (val(seg) / niceM) * CHART_H}
                  {@const prevH = segs.slice(0, si).reduce((a, s) => a + (val(s) / niceM) * CHART_H, 0)}
                  {@const segY = CHART_H - prevH - segH}
                  <rect
                    x={x}
                    y={segY}
                    width={barWidth}
                    height={Math.max(segH, 1)}
                    rx="1.5"
                    fill={segmentColorFn(seg.model_key)}
                    opacity={isActive ? 1 : 0.7}
                    class="bar-seg"
                  />
                {/each}
              </g>
            {/each}
          </svg>

        {:else}
          <!-- LINE CHART -->
          <svg viewBox="0 0 {CHART_W} {CHART_H}" preserveAspectRatio="none" class="chart-svg line-svg">
            <!-- Grid lines -->
            {#each yTicks() as tick}
              <line x1="0" y1={tick.y} x2={CHART_W} y2={tick.y} style="stroke: var(--border-subtle)" stroke-width="0.5"/>
            {/each}

            <defs>
              {#each lineData() as ld}
                <linearGradient id="grad-{ld.key}" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stop-color={segmentColorFn(ld.key)} stop-opacity="0.25"/>
                  <stop offset="100%" stop-color={segmentColorFn(ld.key)} stop-opacity="0.02"/>
                </linearGradient>
              {/each}
            </defs>

            {#each lineData() as ld}
              <!-- Area fill -->
              <path d={areaPath(ld.points)} fill="url(#grad-{ld.key})" class="area-path"/>
              <!-- Line -->
              <path
                d={smoothPath(ld.points)}
                pathLength="1"
                fill="none"
                stroke={segmentColorFn(ld.key)}
                stroke-width="1.5"
                stroke-linecap="round"
                stroke-linejoin="round"
                class="line-path"
              />
              <!-- Dots -->
              {#each ld.points as pt, i}
                <circle
                  cx={pt.x} cy={pt.y} r={hoveredIdx === i ? 3 : 1.5}
                  fill={segmentColorFn(ld.key)}
                  class="dot"
                  style="transition: r var(--t-fast) ease"
                />
              {/each}
            {/each}

            <!-- Total, drawn last so it sits over the model lines -->
            {#if showTotal}
              <g transition:fade={{ duration: totalFadeMs() }}>
                <path
                  d={smoothPath(totalPoints)}
                  pathLength="1"
                  fill="none"
                  style="stroke: var(--t2)"
                  stroke-width="1.25"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                  class="line-path"
                  class:no-draw={totalToggled}
                />
                {#each totalPoints as pt, i}
                  <circle
                    cx={pt.x} cy={pt.y} r={hoveredIdx === i ? 3 : 1.5}
                    class="dot"
                    style="fill: var(--t2); transition: r var(--t-fast) ease"
                  />
                {/each}
              </g>
            {/if}

            <!-- Hover hit areas (invisible columns) -->
            {#each visibleBuckets as bucket, i}
              {@const stepX = visibleBuckets.length > 1 ? CHART_W / (visibleBuckets.length - 1) : CHART_W}
              {@const x = visibleBuckets.length > 1 ? i * stepX : CHART_W / 2}
              <g
                role="img"
                aria-label={bucketAriaLabel(bucket)}
                onmouseenter={() => onEnter(i)}
                style="cursor:pointer"
              >
                <rect
                  x={x - stepX / 2}
                  y="0"
                  width={stepX}
                  height={CHART_H}
                  fill="transparent"
                />
              </g>
            {/each}

            <!-- Hover vertical line -->
            {#if hoveredIdx >= 0}
              {@const stepX = visibleBuckets.length > 1 ? CHART_W / (visibleBuckets.length - 1) : CHART_W / 2}
              {@const hx = visibleBuckets.length > 1 ? hoveredIdx * stepX : CHART_W / 2}
              <line x1={hx} y1="0" x2={hx} y2={CHART_H} style="stroke: var(--border)" stroke-width="0.5" stroke-dasharray="2,2"/>
            {/if}
          </svg>
        {/if}
      </div>
      {/key}
    </div>
  </div>

  {#if xAxisLabels.length > 0 && $chartMode !== "pie"}
    <div class="xa">
      {#each xAxisLabels as label}
        <span>{label}</span>
      {/each}
    </div>
  {/if}

</div>

<style>
  .ch {
    padding: 14px 12px;
    animation: fadeUp var(--t-slow) var(--ease-out) both .09s;
    display: flex;
    flex-direction: column;
    position: relative;
  }
  .ch-top { order: 1; }
  .chart-body { order: 2; }
  .xa { order: 3; }
  .detail { order: 4; }
  .ch.detail-above .detail { order: 2; }
  .ch.detail-above .chart-body { order: 3; }
  .ch.detail-above .xa { order: 4; }

  .ch-top { display: flex; justify-content: space-between; align-items: center; margin-bottom: 10px; gap: 8px; }
  .ch-left { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .ch-t { font: 500 var(--fs-fine)/1 var(--font-ui); color: var(--t3); flex-shrink: 0; }

  /* Total-line legend chip. Its swatch is the line in miniature and draws in
     step by step, the way the chart's own lines draw in: the left stroke runs
     up to the dot, the dot fills out from its centre, the right stroke carries
     on. Off plays it backwards and leaves a faint track and an empty ring. */
  .total-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 16px;
    padding: 0 6px 0 5px;
    flex-shrink: 0;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--t4);
    font: 500 var(--fs-fine)/1 var(--font-ui);
    cursor: pointer;
    transition:
      color var(--t-fast) ease,
      background var(--t-fast) ease,
      transform var(--t-fast) var(--ease-out);
  }
  .total-chip:hover { color: var(--t3); background: var(--surface-2); }
  .total-chip.on { color: var(--t2); background: var(--surface-2); }
  .total-chip.on:hover { color: var(--t1); background: var(--surface-hover); }
  .total-chip:active { transform: scale(0.96); }
  .total-chip:focus-visible { outline: 1.5px solid var(--t2); outline-offset: 1px; }
  .total-swatch { flex-shrink: 0; overflow: visible; }
  /* The colour tokens are translucent, so no two swatch shapes may overlap at
     rest or the overlap reads darker. Each stroke is split between ink (the
     drawn part) and track (the rest) by complementary dash patterns that move
     together; the fill covers the ring while the ring fades out. */
  .swatch-seg {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.25;
    stroke-dashoffset: 1;
    transition: stroke-dashoffset 100ms var(--ease-out);
  }
  .swatch-seg.ink { stroke-dasharray: 1 1; }
  .swatch-seg.track { stroke-dasharray: 0 1 1 0; opacity: 0.35; }
  .swatch-ring {
    fill: none;
    stroke: currentColor;
    stroke-width: 1;
    transition: opacity 100ms ease 80ms;
  }
  .swatch-fill {
    fill: currentColor;
    transform-box: fill-box;
    transform-origin: center;
    transform: scale(0);
    transition: transform 100ms cubic-bezier(0.4, 0, 1, 1) 80ms;
  }
  /* Turning off: right stroke retracts, the dot empties, then the left. */
  .swatch-seg.left { transition-delay: 160ms; }
  /* Turning on: left stroke, the dot (with a slight overshoot), right stroke. */
  .total-chip.on .swatch-seg { stroke-dashoffset: 0; transition-duration: 120ms; }
  .total-chip.on .swatch-seg.left { transition-delay: 0ms; }
  .total-chip.on .swatch-seg.right { transition-delay: 210ms; }
  .total-chip.on .swatch-ring { opacity: 0; transition: opacity 150ms ease 100ms; }
  .total-chip.on .swatch-fill {
    transform: scale(1);
    transition: transform 150ms var(--ease-out) 100ms;
  }
  @media (prefers-reduced-motion: reduce) {
    .total-chip,
    .total-chip .swatch-seg,
    .total-chip.on .swatch-seg,
    .total-chip .swatch-ring,
    .total-chip.on .swatch-ring,
    .total-chip .swatch-fill,
    .total-chip.on .swatch-fill { transition: none; }
  }
  .ch-right { display: flex; align-items: center; gap: 6px; flex-shrink: 0; }

  /* Mode toggle */
  .mode-toggle {
    display: flex;
    flex-shrink: 0;
    background: var(--surface-2);
    border-radius: 4px;
    padding: 1.5px;
    gap: 1px;
  }
  .mode-toggle button {
    display: flex; align-items: center; justify-content: center;
    width: 20px; height: 16px;
    border: none; background: none;
    color: var(--t3); cursor: pointer;
    border-radius: 4px;
    transition: color var(--t-fast) ease, background var(--t-fast) ease;
  }
  .mode-toggle button.on {
    color: var(--t1);
    background: var(--surface-hover);
  }
  .mode-toggle button:hover:not(.on) { color: var(--t2); }
  .seg-toggle {
    margin-right: 2px;
  }
  .seg-toggle button {
    font: 600 var(--fs-fine)/1 var(--font-ui);
    width: 16px;
  }

  /* Height is driven by disclosureMotion (0 → measured px → auto), so the
     unroll and roll-up are real layout motion the window can follow. The
     margins sit outside the animated box so the chart's footprint is stable. */
  .detail {
    height: 0;
    overflow: hidden;
  }
  .ch.detail-above .detail { margin-bottom: 10px; }
  .ch:not(.detail-above) .detail { margin-top: 10px; }

  /* Chart body: y-axis + chart area side by side */
  .chart-body { display: flex; align-items: stretch; gap: 4px; }

  .y-axis {
    position: relative;
    width: 28px;
    height: 108px;
    flex-shrink: 0;
  }
  .y-label {
    position: absolute;
    right: 0;
    font: 500 var(--fs-fine)/1 var(--font-ui);
    color: var(--t2);
    font-variant-numeric: tabular-nums;
    white-space: nowrap; /* a label wider than the column must not wrap off its tick */
    transform: translateY(-50%);
  }

  .chart-area {
    flex: 1;
    height: 108px;
    min-height: 108px;
    position: relative;
  }
  .chart-fade {
    animation: chartFadeIn .2s ease both;
    /* The bar and line SVGs fill this box; without a definite height they
       fall back to their viewBox aspect and overflow the axis when wider. */
    height: 100%;
    min-height: 108px;
  }
  @keyframes chartFadeIn {
    from { opacity: 0; }
    to { opacity: 1; }
  }
  .chart-svg {
    width: 100%;
    height: 100%;
    overflow: visible;
  }

  /* Bar groups — grow whole column from chart floor */
  .bar-group {
    transform-box: fill-box;
    transform-origin: center bottom;
    animation: svgBarGrow var(--t-slow) var(--ease-out) both;
    animation-delay: var(--delay, 0s);
  }
  @keyframes svgBarGrow {
    from { transform: scaleY(0); }
    to   { transform: scaleY(1); }
  }
  .bar-seg { transition: opacity var(--t-fast) ease; will-change: opacity; }

  /* Pie / donut chart */
  .chart-body.pie-mode { align-items: center; }
  .chart-body.pie-mode .chart-area { height: auto; min-height: 108px; }
  .pie-wrap {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 108px;
    padding-left: 2px;
  }
  .pie-donut {
    flex: 0 0 96px;
    width: 96px;
    height: 96px;
    overflow: visible;
  }
  .pie-rings {
    transform-box: fill-box;
    transform-origin: center;
    animation: pieRingsIn var(--t-slow) var(--ease-out) both;
  }
  @keyframes pieRingsIn {
    from { opacity: 0; transform: rotate(-12deg) scale(0.94); }
    to   { opacity: 1; transform: rotate(0) scale(1); }
  }
  .pie-slice {
    pointer-events: none;
    opacity: 0.92;
    transition: opacity var(--t-fast) ease, filter var(--t-fast) ease;
    will-change: opacity, filter;
  }
  .pie-slice.dim { opacity: 0.28; }
  .pie-slice.active {
    opacity: 1;
    filter: brightness(1.08);
  }
  .pie-center-label {
    font: 500 var(--fs-small)/1 var(--font-ui);
    fill: var(--t3);
    pointer-events: none;
  }
  .pie-center-value {
    font: 600 var(--fs-body)/1 var(--font-ui);
    fill: var(--t1);
    font-variant-numeric: tabular-nums;
    pointer-events: none;
  }
  .pie-hit-sector {
    fill: transparent;
    pointer-events: fill;
    cursor: pointer;
  }
  .pie-breakdown {
    flex: 1 1 auto;
    min-width: 0;
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    /* Rows touch: the 4px they used to be apart is a transparent border on
       each row now, so the pointer is never between two categories. */
    gap: 0;
    max-height: 108px;
    overflow-y: auto;
    /* No scrollbar: the list is rebuilt on every tab switch and WebKit showed
       the bar for a moment each time, right beside the costs. Like the rest of
       the popover it still scrolls; a fade marks the hidden rows instead. */
    scrollbar-width: none;
  }
  .pie-breakdown::-webkit-scrollbar { display: none; }
  .pie-breakdown:global([data-more-below]) {
    -webkit-mask-image: linear-gradient(to bottom, #000 calc(100% - 16px), transparent 100%);
    mask-image: linear-gradient(to bottom, #000 calc(100% - 16px), transparent 100%);
  }
  .pie-row {
    display: grid;
    grid-template-columns: 6px minmax(0, 1fr) auto auto;
    align-items: center;
    column-gap: 8px;
    padding: 3px 6px;
    border: solid transparent;
    border-width: 2px 0;
    background-clip: padding-box;
    /* Outer radius that leaves the highlight's padding-box corners at 5px. */
    border-radius: 5px / 7px;
    cursor: default;
    opacity: 0;
    animation: pieRowIn var(--t-slow) var(--ease-out) forwards;
    animation-delay: var(--delay, 0s);
    transition: background var(--t-fast) ease;
  }
  .pie-row:hover, .pie-row.active {
    background: var(--surface-2);
  }
  @keyframes pieRowIn {
    from { opacity: 0; transform: translateY(2px); }
    to   { opacity: 1; transform: translateY(0); }
  }
  .pie-row-dot { width: 6px; height: 6px; border-radius: 2px; }
  .pie-row-name {
    font: 500 var(--fs-body)/1.2 var(--font-ui);
    color: var(--t1);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .pie-row-pct {
    font: 600 var(--fs-label)/1 var(--font-ui);
    color: var(--t2);
    font-variant-numeric: tabular-nums;
    text-align: right;
    min-width: 28px;
  }
  .pie-row-cost {
    font: 500 var(--fs-label)/1 var(--font-ui);
    color: var(--t3);
    font-variant-numeric: tabular-nums;
    text-align: right;
    white-space: nowrap;
  }
  .pie-empty-state {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 100%;
    height: 108px;
    font: 500 var(--fs-label)/1 var(--font-ui);
    color: var(--t3);
  }

  /* Line chart */
  .line-path.no-draw {
    animation: none;
    stroke-dasharray: none;
    stroke-dashoffset: 0;
  }
  .line-path {
    stroke-dasharray: 1;
    stroke-dashoffset: 1;
    animation: drawLine .6s ease both;
  }
  @media (prefers-reduced-motion: reduce) {
    .line-path {
      animation: none;
      stroke-dasharray: none;
      stroke-dashoffset: 0;
    }
  }
  .area-path {
    animation: fadeIn .8s ease both;
  }
  .dot {
    transition: all var(--t-fast) ease;
  }
  @keyframes drawLine {
    to { stroke-dashoffset: 0; }
  }
  @keyframes fadeIn {
    from { opacity: 0; }
    to { opacity: 1; }
  }

  .xa { display: flex; justify-content: space-between; margin-top: 8px; padding: 0 29px 0 32px; }
  .xa span { font: 400 var(--fs-fine)/1 var(--font-ui); color: var(--t4); font-variant-numeric: tabular-nums; }

  .detail-inner {
    padding: 8px 10px;
    min-height: 0;
    overflow: hidden;
    background: var(--surface-2);
    border-radius: 8px;
    /* Rows fade slightly faster than the box rolls up, so the collapse reads
       as the panel folding away rather than text being sliced off. */
    opacity: 0;
    transition: opacity var(--t-fast) ease;
  }
  .detail.open .detail-inner {
    opacity: 1;
    transition-duration: var(--t-normal);
  }
  @media (prefers-reduced-motion: reduce) {
    .detail-inner { transition: none; }
  }
  .detail-head {
    display: flex; justify-content: space-between; align-items: baseline;
    margin-bottom: 5px;
  }
  .detail-label { font: 600 var(--fs-label)/1 var(--font-ui); color: var(--t1); }
  .detail-total { font: 600 var(--fs-label)/1 var(--font-ui); color: var(--t1); font-variant-numeric: tabular-nums; }
  .detail-rows {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .detail-row { display: flex; align-items: center; gap: 5px; }
  .detail-dot { width: 5px; height: 5px; border-radius: 1.5px; flex-shrink: 0; }
  .detail-name { font: 400 var(--fs-label)/1 var(--font-ui); color: var(--t2); flex: 1; }
  .detail-cost { font: 500 var(--fs-label)/1 var(--font-ui); color: var(--t1); font-variant-numeric: tabular-nums; }

</style>
