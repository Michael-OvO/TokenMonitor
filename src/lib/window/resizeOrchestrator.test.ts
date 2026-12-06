import { afterEach, describe, expect, it, vi } from "vitest";
import {
  createResizeOrchestrator,
  type ResizeOrchestratorDeps,
} from "./resizeOrchestrator.js";
import { WINDOW_WIDTH, windowWidthForScale } from "./sizing.js";

type Deferred<T> = {
  promise: Promise<T>;
  resolve: (value: T | PromiseLike<T>) => void;
  reject: (reason?: unknown) => void;
};

type WindowStub = {
  innerHeight: number;
};

function createDeferred<T>(): Deferred<T> {
  let resolve!: Deferred<T>["resolve"];
  let reject!: Deferred<T>["reject"];
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function flushMicrotasks(times = 3): Promise<void> {
  for (let index = 0; index < times; index += 1) {
    await Promise.resolve();
  }
}

function installWindowStub(innerHeight = 320): WindowStub {
  const windowStub: WindowStub = { innerHeight };
  Object.defineProperty(globalThis, "window", {
    configurable: true,
    value: windowStub,
  });
  return windowStub;
}

function installRafStub() {
  let nextId = 1;
  const frameQueue = new Map<number, FrameRequestCallback>();

  Object.defineProperty(globalThis, "requestAnimationFrame", {
    configurable: true,
    value: (callback: FrameRequestCallback) => {
      const id = nextId++;
      frameQueue.set(id, callback);
      return id;
    },
  });

  Object.defineProperty(globalThis, "cancelAnimationFrame", {
    configurable: true,
    value: (id: number) => {
      frameQueue.delete(id);
    },
  });

  return {
    runNextFrame(now: number) {
      const next = frameQueue.entries().next();
      if (next.done) {
        throw new Error("No queued animation frame to run");
      }
      const [id, callback] = next.value;
      frameQueue.delete(id);
      callback(now);
    },
  };
}

function createTestOrchestrator(options?: {
  invoke?: (cmd: string, args: Record<string, unknown>) => Promise<void>;
  popEl?: HTMLDivElement | null;
  footerEl?: HTMLElement | null;
  scrollPaneEl?: HTMLElement | null;
  currentMonitor?: ResizeOrchestratorDeps["currentMonitor"];
  getDisplayScaleSetting?: ResizeOrchestratorDeps["getDisplayScaleSetting"];
  setTextScale?: ResizeOrchestratorDeps["setTextScale"];
}) {
  return createResizeOrchestrator({
    getPopEl: () => options?.popEl ?? null,
    getFooterEl: () => options?.footerEl ?? null,
    getScrollPaneEl: () => options?.scrollPaneEl ?? null,
    invoke: options?.invoke ?? (() => Promise.resolve()),
    onScrollLockChange: () => {},
    currentMonitor: options?.currentMonitor ?? (async () => null),
    getDisplayScaleSetting: options?.getDisplayScaleSetting,
    setTextScale: options?.setTextScale,
    logDebug: () => {},
    formatDebugError: () => ({ message: "test" }),
  });
}

function createPopEl(initialHeight: number) {
  let currentHeight = initialHeight;

  return {
    element: {
      get scrollHeight() {
        return currentHeight;
      },
    } as HTMLDivElement,
    setHeight(nextHeight: number) {
      currentHeight = nextHeight;
    },
  };
}

afterEach(() => {
  vi.restoreAllMocks();
  delete (globalThis as Partial<typeof globalThis> & { window?: Window }).window;
  delete (globalThis as Partial<typeof globalThis> & {
    requestAnimationFrame?: typeof requestAnimationFrame;
  }).requestAnimationFrame;
  delete (globalThis as Partial<typeof globalThis> & {
    cancelAnimationFrame?: typeof cancelAnimationFrame;
  }).cancelAnimationFrame;
});

describe("createResizeOrchestrator", () => {
  it("coalesces overlapping size requests and only applies the latest pending height", async () => {
    installWindowStub(320);
    installRafStub();
    const popEl = createPopEl(420);
    const firstInvoke = createDeferred<void>();
    const secondInvoke = createDeferred<void>();
    const invoke = vi
      .fn<(cmd: string, args: Record<string, unknown>) => Promise<void>>()
      .mockImplementationOnce(() => firstInvoke.promise)
      .mockImplementationOnce(() => secondInvoke.promise);
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: popEl.element,
    });

    orchestrator.syncSizeAndVerify("first");
    popEl.setHeight(460);
    orchestrator.syncSizeAndVerify("second");
    popEl.setHeight(500);
    orchestrator.syncSizeAndVerify("third");

    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenLastCalledWith("set_window_size_and_align", {
      width: WINDOW_WIDTH,
      height: 420,
    });

    firstInvoke.resolve();
    await flushMicrotasks();

    expect(invoke).toHaveBeenCalledTimes(2);
    expect(invoke).toHaveBeenLastCalledWith("set_window_size_and_align", {
      width: WINDOW_WIDTH,
      height: 500,
    });

    secondInvoke.resolve();
    await flushMicrotasks();
    orchestrator.destroy();
  });

  it("snaps accordion toggles to the measured post-update height", async () => {
    installWindowStub(320);
    installRafStub();
    const popEl = createPopEl(460);
    const invoke = vi.fn(() => Promise.resolve());
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: popEl.element,
    });

    orchestrator.handleBreakdownAccordionToggle({
      durationMs: 120,
      expanding: true,
      scope: "main",
    });

    await flushMicrotasks();

    expect(invoke).toHaveBeenCalledTimes(1);
    const lastCall = invoke.mock.calls.at(-1);
    expect(lastCall).toBeDefined();
    if (!lastCall) {
      throw new Error("Expected accordion resize to invoke the native window command");
    }
    const [command, args] = lastCall as unknown as [
      string,
      { width: number; height: number },
    ];
    expect(command).toBe("set_window_size_and_align");
    expect(args).toMatchObject({
      width: WINDOW_WIDTH,
    });
    expect(args.height).toBe(460);

    orchestrator.destroy();
  });

  it("can reconcile the native window rect even when height is unchanged", async () => {
    installWindowStub(420);
    installRafStub();
    const popEl = createPopEl(420);
    const invoke = vi.fn(() => Promise.resolve());
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: popEl.element,
    });

    orchestrator.syncSizeAndVerify("same-height");
    expect(invoke).not.toHaveBeenCalled();

    orchestrator.reconcileWindowGeometry("monitor-change");
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenLastCalledWith("set_window_size_and_align", {
      width: WINDOW_WIDTH,
      height: 420,
    });

    orchestrator.destroy();
  });

  it("defers a shrink under the pointer on a bottom-anchored window, then snaps it in one resize on mouse-leave", async () => {
    installWindowStub(420);
    const { runNextFrame } = installRafStub();
    const popEl = createPopEl(420);
    const invoke = vi.fn(() => Promise.resolve());
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: popEl.element,
    });

    // Release the cold-launch shrink gate; lastWindowH settles at 420 with no resize.
    orchestrator.markInitialContentReady();
    await flushMicrotasks();
    expect(invoke).not.toHaveBeenCalled();

    // Bottom-anchored (Windows taskbar): a shrink moves the top edge, so it is
    // held back while the pointer is over the popover rather than applied.
    orchestrator.setAnchorEdge("bottom");
    orchestrator.setMouseOverWindow(true);
    popEl.setHeight(300);
    orchestrator.syncSizeAndVerify("content-shrank");
    await flushMicrotasks();
    expect(invoke).not.toHaveBeenCalled();

    // Pointer leaves: the deferred shrink must land as a single native resize,
    // with no animation frame in between. Easing it through per-frame
    // set_window_size_and_align calls made the card visibly fold up in
    // stutter-steps on macOS, and the focus-loss hide cut that off mid-fold.
    orchestrator.setMouseOverWindow(false);
    await flushMicrotasks();

    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenLastCalledWith("set_window_size_and_align", {
      width: WINDOW_WIDTH,
      height: 300,
    });
    expect(() => runNextFrame(16)).toThrow("No queued animation frame to run");

    orchestrator.destroy();
  });

  it("drops a deferred shrink once the content grows back to the window height", async () => {
    installWindowStub(420);
    installRafStub();
    const popEl = createPopEl(420);
    const invoke = vi.fn(() => Promise.resolve());
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: popEl.element,
    });

    orchestrator.markInitialContentReady();
    orchestrator.setAnchorEdge("bottom");
    orchestrator.setMouseOverWindow(true);
    // A loading placeholder is briefly shorter, then the data is back.
    popEl.setHeight(300);
    orchestrator.syncSizeAndVerify("content-loading");
    popEl.setHeight(420);
    orchestrator.syncSizeAndVerify("content-loaded");

    orchestrator.setMouseOverWindow(false);
    await flushMicrotasks();
    expect(invoke).not.toHaveBeenCalled();

    orchestrator.destroy();
  });

  it("applies a shrink immediately under the pointer on a top-anchored window", async () => {
    installWindowStub(420);
    installRafStub();
    const popEl = createPopEl(420);
    const invoke = vi.fn(() => Promise.resolve());
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: popEl.element,
    });

    orchestrator.markInitialContentReady();
    await flushMicrotasks();
    expect(invoke).not.toHaveBeenCalled();

    // A tray popover hanging below the macOS menu bar (or Linux top-right)
    // shrinks from the bottom, so nothing moves under the cursor. Switching to
    // a shorter tab must resize right away instead of waiting for mouse-leave.
    orchestrator.setAnchorEdge("top");
    orchestrator.setMouseOverWindow(true);
    popEl.setHeight(300);
    orchestrator.syncSizeAndVerify("tab-switch");
    await flushMicrotasks();

    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenLastCalledWith("set_window_size_and_align", {
      width: WINDOW_WIDTH,
      height: 300,
    });

    orchestrator.destroy();
  });

  it("throttles follow-content updates so transitions do not resize every frame", async () => {
    installWindowStub(320);
    const { runNextFrame } = installRafStub();
    let now = 0;
    vi.spyOn(performance, "now").mockImplementation(() => now);
    const popEl = createPopEl(340);
    const invoke = vi.fn(() => Promise.resolve());
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: popEl.element,
    });

    orchestrator.followContentDuringTransition(80, "test-transition");

    for (const frameNow of [0, 16, 32, 48, 64]) {
      popEl.setHeight(340 + frameNow);
      now = frameNow;
      runNextFrame(frameNow);
      await flushMicrotasks();
    }

    expect(invoke).toHaveBeenCalledTimes(3);
    orchestrator.destroy();
  });

  it("includes fixed footer chrome in the measured window height", async () => {
    installWindowStub(320);
    installRafStub();
    const popEl = createPopEl(400);
    const footerEl = { offsetHeight: 44 } as HTMLElement;
    const invoke = vi.fn(() => Promise.resolve());
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: popEl.element,
      footerEl,
    });

    orchestrator.syncSizeAndVerify("with-footer");
    await flushMicrotasks();

    expect(invoke).toHaveBeenCalledWith("set_window_size_and_align", {
      width: WINDOW_WIDTH,
      height: 444,
    });

    orchestrator.destroy();
  });

  it("measures the full content of a capped scroll pane, not just its visible part", async () => {
    installWindowStub(320);
    installRafStub();
    // The pane shows 500px of its 900px content, so the popover itself only
    // reports 600px; the window still has to size for all of it.
    const popEl = createPopEl(600);
    const scrollPaneEl = { scrollHeight: 900, clientHeight: 500 } as HTMLElement;
    const invoke = vi.fn(() => Promise.resolve());
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: popEl.element,
      scrollPaneEl,
    });

    orchestrator.syncSizeAndVerify("with-pane");
    await flushMicrotasks();

    expect(invoke).toHaveBeenCalledWith("set_window_size_and_align", {
      width: WINDOW_WIDTH,
      height: 1000,
    });

    orchestrator.destroy();
  });

  it("follows the chart detail panel while it unrolls and snaps to its settled height", async () => {
    const windowStub = installWindowStub(320);
    const { runNextFrame } = installRafStub();
    let now = 0;
    vi.spyOn(performance, "now").mockImplementation(() => now);
    const popEl = createPopEl(320);
    const invoke = vi.fn((_cmd: string, args: Record<string, unknown>) => {
      windowStub.innerHeight = args.height as number;
      return Promise.resolve();
    });
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: popEl.element,
    });

    orchestrator.markInitialContentReady();
    await flushMicrotasks();
    expect(invoke).not.toHaveBeenCalled();

    // The panel animates its height over 80ms. The window tracks it with at
    // most one native resize per throttle interval — instead of chasing every
    // ResizeObserver notification — and then lands exactly on the final height.
    orchestrator.setChartHoverActive(true, 80);
    const frames: Array<[number, number]> = [
      [0, 320], [16, 344], [32, 362], [48, 374], [64, 380], [80, 384], [112, 384], [144, 384],
    ];
    for (const [frameNow, height] of frames) {
      popEl.setHeight(height);
      now = frameNow;
      runNextFrame(frameNow);
      await flushMicrotasks();
    }

    expect(invoke.mock.calls.length).toBeLessThan(frames.length);
    expect(invoke).toHaveBeenLastCalledWith("set_window_size_and_align", {
      width: WINDOW_WIDTH,
      height: 384,
    });
    expect(() => runNextFrame(160)).toThrow("No queued animation frame to run");

    // While the panel stays open, observer-driven shrinks remain blocked so
    // sweeping across shorter buckets does not jitter the window.
    popEl.setHeight(350);
    orchestrator.resizeToContent("resize-observer");
    runNextFrame(176);
    await flushMicrotasks();
    expect(invoke).toHaveBeenLastCalledWith("set_window_size_and_align", {
      width: WINDOW_WIDTH,
      height: 384,
    });

    orchestrator.destroy();
  });

  it("keeps a pinned window's height while the chart detail panel is open", async () => {
    const windowStub = installWindowStub(320);
    const { runNextFrame } = installRafStub();
    let now = 0;
    vi.spyOn(performance, "now").mockImplementation(() => now);
    const popEl = createPopEl(320);
    const invoke = vi.fn((_cmd: string, args: Record<string, unknown>) => {
      windowStub.innerHeight = args.height as number;
      return Promise.resolve();
    });
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: popEl.element,
    });

    orchestrator.markInitialContentReady();
    orchestrator.setChartHoverPinned(true);
    await flushMicrotasks();

    // A bottom-anchored window growing would move the bar under the pointer:
    // the panel opens into the scrolling content and the window stays.
    orchestrator.setChartHoverActive(true, 80);
    // No follow loop is started for the unroll...
    expect(() => runNextFrame(0)).toThrow();
    // ...and the taller content does not grow the window either.
    for (const [at, height] of [[32, 362], [80, 384], [144, 384]]) {
      popEl.setHeight(height);
      now = at;
      orchestrator.resizeToContent("observer");
      await flushMicrotasks();
    }
    expect(invoke).not.toHaveBeenCalled();

    orchestrator.destroy();
  });

  it("follows the chart detail panel as it rolls up instead of snapping after it vanishes", async () => {
    const windowStub = installWindowStub(384);
    const { runNextFrame } = installRafStub();
    let now = 0;
    vi.spyOn(performance, "now").mockImplementation(() => now);
    const popEl = createPopEl(384);
    const invoke = vi.fn((_cmd: string, args: Record<string, unknown>) => {
      windowStub.innerHeight = args.height as number;
      return Promise.resolve();
    });
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: popEl.element,
    });

    orchestrator.markInitialContentReady();
    orchestrator.setAnchorEdge("top");
    await flushMicrotasks();
    expect(invoke).not.toHaveBeenCalled();

    orchestrator.setChartHoverActive(false, 80);
    const frames: Array<[number, number]> = [
      [0, 384], [32, 352], [64, 328], [96, 320], [144, 320],
    ];
    for (const [frameNow, height] of frames) {
      popEl.setHeight(height);
      now = frameNow;
      runNextFrame(frameNow);
      await flushMicrotasks();
    }

    const heights = invoke.mock.calls.map(([, args]) => (args as { height: number }).height);
    expect(heights).toEqual([352, 328, 320]);
    expect(() => runNextFrame(160)).toThrow("No queued animation frame to run");

    orchestrator.destroy();
  });

  it("keeps the single-measure chart hover path when the panel does not animate", async () => {
    installWindowStub(384);
    const { runNextFrame } = installRafStub();
    const popEl = createPopEl(384);
    const invoke = vi.fn(() => Promise.resolve());
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: popEl.element,
    });

    orchestrator.markInitialContentReady();
    orchestrator.setAnchorEdge("top");
    await flushMicrotasks();

    // Reduced motion: the panel disappears at once, so one measured resize
    // on the next frame is all that is needed.
    popEl.setHeight(320);
    orchestrator.setChartHoverActive(false);
    runNextFrame(16);
    await flushMicrotasks();

    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenLastCalledWith("set_window_size_and_align", {
      width: WINDOW_WIDTH,
      height: 320,
    });
    expect(() => runNextFrame(32)).toThrow("No queued animation frame to run");

    orchestrator.destroy();
  });
});

describe("display scale", () => {
  const fourK = {
    size: { width: 3840, height: 2160 },
    workArea: { size: { height: 2100 } },
    scaleFactor: 1,
  };

  it("applies the text scale and widens the window without scaling its height", async () => {
    installWindowStub(320);
    installRafStub();
    const popEl = createPopEl(420);
    const invoke = vi.fn<(cmd: string, args: Record<string, unknown>) => Promise<void>>()
      .mockResolvedValue(undefined);
    const setTextScale = vi.fn<(z: number) => Promise<void>>().mockResolvedValue(undefined);
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: popEl.element,
      currentMonitor: async () => fourK,
      getDisplayScaleSetting: () => "1.3",
      setTextScale,
    });

    await orchestrator.refreshWindowMetrics();

    expect(setTextScale).toHaveBeenCalledWith(1.3);
    expect(orchestrator.getDisplayScale()).toBe(1.3);
    expect(invoke).toHaveBeenLastCalledWith("set_window_size_and_align", {
      width: windowWidthForScale(1.3),
      height: 420,
    });
  });

  it("force-applies the new width even when the content height is unchanged", async () => {
    installWindowStub(320);
    installRafStub();
    // Content equals innerHeight, so only the display-scale force-apply can
    // produce the native resize.
    const invoke = vi.fn<(cmd: string, args: Record<string, unknown>) => Promise<void>>()
      .mockResolvedValue(undefined);
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: createPopEl(320).element,
      currentMonitor: async () => fourK,
      getDisplayScaleSetting: () => "1.3",
      setTextScale: vi.fn().mockResolvedValue(undefined),
    });

    await orchestrator.refreshWindowMetrics();

    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("set_window_size_and_align", {
      width: windowWidthForScale(1.3),
      height: 320,
    });
  });

  it("applies a fixed override when no monitor is available", async () => {
    installWindowStub(320);
    installRafStub();
    const invoke = vi.fn<(cmd: string, args: Record<string, unknown>) => Promise<void>>()
      .mockResolvedValue(undefined);
    const setTextScale = vi.fn<(z: number) => Promise<void>>().mockResolvedValue(undefined);
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: createPopEl(320).element,
      currentMonitor: async () => null,
      getDisplayScaleSetting: () => "1.3",
      setTextScale,
    });

    await orchestrator.refreshWindowMetrics();

    expect(setTextScale).toHaveBeenCalledWith(1.3);
    expect(orchestrator.getDisplayScale()).toBe(1.3);
    expect(invoke).toHaveBeenCalledWith("set_window_size_and_align", {
      width: windowWidthForScale(1.3),
      height: 320,
    });
  });

  it("keeps the current scale when auto has no monitor", async () => {
    installWindowStub(320);
    installRafStub();
    let monitor: typeof fourK | null = fourK;
    let setting: "1.3" | "auto" = "1.3";
    const setTextScale = vi.fn<(z: number) => Promise<void>>().mockResolvedValue(undefined);
    const orchestrator = createTestOrchestrator({
      popEl: createPopEl(320).element,
      currentMonitor: async () => monitor,
      getDisplayScaleSetting: () => setting,
      setTextScale,
    });

    await orchestrator.refreshWindowMetrics();
    monitor = null;
    setting = "auto";
    await orchestrator.refreshWindowMetrics();

    expect(setTextScale).toHaveBeenCalledTimes(1);
    expect(orchestrator.getDisplayScale()).toBe(1.3);
  });

  it("keeps the current scale while the setting is not loaded yet", async () => {
    installWindowStub(320);
    installRafStub();
    const setTextScale = vi.fn<(z: number) => Promise<void>>().mockResolvedValue(undefined);
    const orchestrator = createTestOrchestrator({
      popEl: createPopEl(320).element,
      currentMonitor: async () => fourK,
      getDisplayScaleSetting: () => null,
      setTextScale,
    });

    await orchestrator.refreshWindowMetrics();

    expect(setTextScale).not.toHaveBeenCalled();
    expect(orchestrator.getDisplayScale()).toBe(1);
  });

  it("does not call setTextScale again when the scale is unchanged", async () => {
    installWindowStub(320);
    installRafStub();
    const setTextScale = vi.fn<(z: number) => Promise<void>>().mockResolvedValue(undefined);
    const orchestrator = createTestOrchestrator({
      popEl: createPopEl(420).element,
      currentMonitor: async () => fourK,
      getDisplayScaleSetting: () => "1.3",
      setTextScale,
    });

    await orchestrator.refreshWindowMetrics();
    await orchestrator.refreshWindowMetrics();

    expect(setTextScale).toHaveBeenCalledTimes(1);
  });

  it("honours a fixed override without shrinking the monitor caps", async () => {
    installWindowStub(320);
    installRafStub();
    const orchestrator = createTestOrchestrator({
      popEl: createPopEl(420).element,
      currentMonitor: async () => ({
        size: { width: 1512, height: 982 },
        workArea: { size: { height: 950 } },
        scaleFactor: 1,
      }),
      getDisplayScaleSetting: () => "1.3",
      setTextScale: vi.fn().mockResolvedValue(undefined),
    });

    await orchestrator.refreshWindowMetrics();

    expect(orchestrator.getDisplayScale()).toBe(1.3);
    // floor(950 * 0.75) = 712, under the cap scaled with the text (560 * 1.3 = 728)
    expect(orchestrator.getScrollThresholdH()).toBe(712);
    // 950 - 24 = 926
    expect(orchestrator.getMaxWindowH()).toBe(926);
  });

  it("keeps the previous scale when setTextScale rejects", async () => {
    installWindowStub(320);
    installRafStub();
    const invoke = vi.fn<(cmd: string, args: Record<string, unknown>) => Promise<void>>()
      .mockResolvedValue(undefined);
    const orchestrator = createTestOrchestrator({
      invoke,
      popEl: createPopEl(420).element,
      currentMonitor: async () => fourK,
      getDisplayScaleSetting: () => "auto",
      setTextScale: vi.fn().mockRejectedValue(new Error("denied")),
    });

    await orchestrator.refreshWindowMetrics();

    expect(orchestrator.getDisplayScale()).toBe(1);
    expect(invoke).not.toHaveBeenCalled();
  });

  it("stays at 1 without a setTextScale dep (existing behaviour)", async () => {
    installWindowStub(320);
    installRafStub();
    const orchestrator = createTestOrchestrator({
      currentMonitor: async () => fourK,
      getDisplayScaleSetting: () => "auto",
    });
    await orchestrator.refreshWindowMetrics();
    expect(orchestrator.getDisplayScale()).toBe(1);
  });
});
