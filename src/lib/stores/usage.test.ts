import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { get } from "svelte/store";
import type { UsagePayload } from "../types/index.js";

const mockInvoke = vi.fn();
const mockLogger = vi.hoisted(() => ({
  error: vi.fn(),
  warn: vi.fn(),
  info: vi.fn(),
  debug: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => mockInvoke(...args),
}));

vi.mock("../utils/logger.js", () => ({
  logger: mockLogger,
}));

vi.mock("@tauri-apps/plugin-store", () => ({
  load: vi.fn(),
}));

vi.mock("../window/uiStability.js", () => ({
  isResizeDebugEnabled: () => false,
  logResizeDebug: vi.fn(),
  formatDebugError: (e: unknown) => ({ message: String(e) }),
}));

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makePayload(overrides: Partial<UsagePayload> = {}): UsagePayload {
  return {
    total_cost: 1.23,
    total_tokens: 5000,
    session_count: 3,
    input_tokens: 3000,
    output_tokens: 2000,
    cache_read_tokens: 0,
    cache_write_5m_tokens: 0,
    cache_write_1h_tokens: 0,
    web_search_requests: 0,
    chart_buckets: [],
    model_breakdown: [],
    active_block: null,
    five_hour_cost: 0.5,
    last_updated: "2026-03-16T00:00:00.000Z",
    from_cache: false,
    period_label: "Today",
    has_earlier_data: false,
    change_stats: null,
    subagent_stats: null,
    usage_source: "parser",
    usage_warning: null,
    device_breakdown: null,
    device_chart_buckets: null,
    provider_detected: null,
    ...overrides,
  };
}

async function loadUsageModule() {
  return import("./usage.js");
}

beforeEach(() => {
  vi.resetModules();
  vi.useRealTimers();
  mockInvoke.mockReset();
  for (const log of Object.values(mockLogger)) {
    log.mockReset();
  }
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("fetchData", () => {
  it("replaces unrelated stale UI data with an empty payload during a cold fetch", async () => {
    const { usageData, isLoading, fetchData } = await loadUsageModule();
    usageData.set(makePayload({ total_cost: 99, period_label: "Wrong view" }));

    const request = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(request.promise);

    const fetchPromise = fetchData("codex", "day");

    expect(get(usageData)).toEqual(
      expect.objectContaining({
        total_cost: 0,
        total_tokens: 0,
        session_count: 0,
        input_tokens: 0,
        output_tokens: 0,
        chart_buckets: [],
        model_breakdown: [],
        active_block: null,
        five_hour_cost: 0,
        from_cache: false,
        period_label: "",
        has_earlier_data: false,
      }),
    );
    expect(get(isLoading)).toBe(true);

    const fresh = makePayload({ total_cost: 8.75, period_label: "March 16, 2026" });
    request.resolve(fresh);
    await fetchPromise;

    expect(mockInvoke).toHaveBeenCalledWith("get_usage_data", {
      provider: "codex",
      period: "day",
      offset: 0,
    });
    expect(get(usageData)).toEqual(fresh);
    expect(get(isLoading)).toBe(false);
  });

  it("serves a warm cache entry synchronously and refreshes it in the background", async () => {
    const { usageData, isLoading, fetchData } = await loadUsageModule();
    const cached = makePayload({ total_cost: 1.0 });
    mockInvoke.mockResolvedValueOnce(cached);
    await fetchData("claude", "day");

    const refresh = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(refresh.promise);

    const fetchPromise = fetchData("claude", "day");

    expect(get(usageData)).toEqual(cached);
    expect(get(isLoading)).toBe(false);

    await fetchPromise;
    expect(get(usageData)).toEqual(cached);

    const fresh = makePayload({ total_cost: 2.0 });
    refresh.resolve(fresh);

    await vi.waitFor(() => {
      expect(get(usageData)).toEqual(fresh);
    });
    expect(get(isLoading)).toBe(false);
  });

  it("clears a stale blocking loader when a newer view resolves from the warm cache path", async () => {
    const { usageData, isLoading, fetchData } = await loadUsageModule();
    const warmCached = makePayload({ total_cost: 3.2, period_label: "This week" });
    mockInvoke.mockResolvedValueOnce(warmCached);
    await fetchData("all", "week");

    const slow = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(slow.promise);
    const firstCall = fetchData("all", "5h");
    expect(get(isLoading)).toBe(true);

    const backgroundRefresh = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(backgroundRefresh.promise);
    const secondCall = fetchData("all", "week");

    expect(get(usageData)).toEqual(warmCached);
    expect(get(isLoading)).toBe(false);

    await secondCall;

    backgroundRefresh.resolve(makePayload({ total_cost: 4.1, period_label: "This week" }));
    await vi.waitFor(() => {
      expect(get(usageData)).toEqual(expect.objectContaining({ total_cost: 4.1 }));
    });

    slow.resolve(makePayload({ total_cost: 9.9, period_label: "Wrong result" }));
    await firstCall;

    expect(get(isLoading)).toBe(false);
  });

  it("shows expired cache data while refetching and then replaces it", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-03-16T12:00:00.000Z"));

    const { usageData, isLoading, fetchData } = await loadUsageModule();
    const cached = makePayload({ total_cost: 4.0 });
    mockInvoke.mockResolvedValueOnce(cached);
    await fetchData("claude", "week");

    vi.setSystemTime(new Date("2026-03-16T12:05:01.000Z"));

    const refresh = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(refresh.promise);

    const fetchPromise = fetchData("claude", "week");

    expect(get(usageData)).toEqual(cached);
    expect(get(isLoading)).toBe(true);

    const fresh = makePayload({ total_cost: 7.5 });
    refresh.resolve(fresh);
    await fetchPromise;

    expect(get(usageData)).toEqual(fresh);
    expect(get(isLoading)).toBe(false);
  });

  it("keeps expired cache data visible when a refresh fails", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-03-16T12:00:00.000Z"));

    const { usageData, isLoading, fetchData } = await loadUsageModule();
    const cached = makePayload({ total_cost: 4.0 });
    mockInvoke.mockResolvedValueOnce(cached);
    await fetchData("claude", "month");

    vi.setSystemTime(new Date("2026-03-16T12:05:01.000Z"));
    mockInvoke.mockRejectedValueOnce(new Error("backend unavailable"));

    await fetchData("claude", "month");

    expect(get(usageData)).toEqual(cached);
    expect(get(isLoading)).toBe(false);
  });

  it("surfaces a retryable error when a warm-cache background refresh fails", async () => {
    const { usageData, usageRefreshError, fetchData } = await loadUsageModule();
    const cached = makePayload({ total_cost: 1.0 });
    mockInvoke.mockResolvedValueOnce(cached);
    await fetchData("claude", "day");

    mockInvoke.mockRejectedValueOnce(new Error("backend unavailable"));
    await fetchData("claude", "day");

    await vi.waitFor(() => {
      expect(get(usageRefreshError)).toBe(true);
    });
    expect(get(usageData)).toEqual(cached);
    expect(mockLogger.error).toHaveBeenCalled();
  });

  it("dedupes concurrent IPC invokes for the same provider/period/offset", async () => {
    const { usageData, isLoading, fetchData } = await loadUsageModule();
    const shared = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(shared.promise);

    const first = fetchData("claude", "day");
    const second = fetchData("claude", "day");

    expect(mockInvoke).toHaveBeenCalledTimes(1);
    expect(mockInvoke).toHaveBeenCalledWith("get_usage_data", {
      provider: "claude",
      period: "day",
      offset: 0,
    });

    const resolved = makePayload({ total_cost: 3.33, period_label: "Today" });
    shared.resolve(resolved);
    await Promise.all([first, second]);

    expect(get(usageData)).toEqual(resolved);
    expect(get(isLoading)).toBe(false);
  });

  it("logs backend usage warnings returned by successful fetches", async () => {
    const { fetchData } = await loadUsageModule();
    mockInvoke.mockResolvedValueOnce(
      makePayload({ usage_warning: "Cursor API unauthorized. Refresh your token." }),
    );

    await fetchData("cursor", "day");

    expect(mockLogger.warn).toHaveBeenCalledWith(
      "usage",
      expect.stringContaining("provider=cursor period=day offset=0"),
    );
    expect(mockLogger.warn).toHaveBeenCalledWith(
      "usage",
      expect.stringContaining("Cursor API unauthorized"),
    );
  });

  it("ignores stale responses from earlier requests", async () => {
    const { usageData, isLoading, fetchData } = await loadUsageModule();
    const slow = deferred<UsagePayload>();
    const fast = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(slow.promise).mockReturnValueOnce(fast.promise);

    const firstCall = fetchData("claude", "5h");
    const secondCall = fetchData("claude", "week");

    const latest = makePayload({ total_cost: 9.5, period_label: "This week" });
    fast.resolve(latest);
    await secondCall;

    expect(get(usageData)).toEqual(latest);
    expect(get(isLoading)).toBe(false);

    slow.resolve(makePayload({ total_cost: 1.0, period_label: "Last 5 hours" }));
    await firstCall;

    expect(get(usageData)).toEqual(latest);
    expect(get(isLoading)).toBe(false);
  });

  it("caches stale responses even when they no longer apply to the UI", async () => {
    const { usageData, fetchData } = await loadUsageModule();
    const slow = deferred<UsagePayload>();
    const fast = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(slow.promise).mockReturnValueOnce(fast.promise);

    const firstCall = fetchData("claude", "5h");
    const secondCall = fetchData("claude", "week");

    const visiblePayload = makePayload({ total_cost: 9.5, period_label: "This week" });
    fast.resolve(visiblePayload);
    await secondCall;

    const cachedOnlyPayload = makePayload({ total_cost: 1.0, period_label: "Last 5 hours" });
    slow.resolve(cachedOnlyPayload);
    await firstCall;

    expect(get(usageData)).toEqual(visiblePayload);

    const backgroundRefresh = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(backgroundRefresh.promise);

    const thirdCall = fetchData("claude", "5h");

    expect(get(usageData)).toEqual(cachedOnlyPayload);
    await thirdCall;

    backgroundRefresh.resolve(makePayload({ total_cost: 1.2, period_label: "Last 5 hours" }));
    await vi.waitFor(() => {
      expect(get(usageData)).toEqual(
        expect.objectContaining({ total_cost: 1.2, period_label: "Last 5 hours" }),
      );
    });
  });
});

describe("warmCache", () => {
  it("fills the frontend cache without mutating the UI and makes the next fetch synchronous", async () => {
    const { usageData, warmCache, fetchData } = await loadUsageModule();
    const warmed = makePayload({ total_cost: 6.4 });
    const warmRequest = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(warmRequest.promise);

    warmCache("claude", "month");

    await vi.waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("get_usage_data", {
        provider: "claude",
        period: "month",
        offset: 0,
        background: true,
      });
    });
    expect(get(usageData)).toBeNull();

    warmRequest.resolve(warmed);
    await Promise.resolve();

    const refresh = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(refresh.promise);

    const fetchPromise = fetchData("claude", "month");

    expect(get(usageData)).toEqual(warmed);
    await fetchPromise;

    const fresh = makePayload({ total_cost: 7.1 });
    refresh.resolve(fresh);

    await vi.waitFor(() => {
      expect(get(usageData)).toEqual(fresh);
    });
  });

  it("does not let a cleared cache be repopulated by an older in-flight warm request", async () => {
    const { clearUsageCache, warmCache, fetchData, usageData, isLoading } = await loadUsageModule();
    const warmRequest = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(warmRequest.promise);

    warmCache("claude", "month");
    clearUsageCache();

    warmRequest.resolve(makePayload({ total_cost: 6.4 }));
    await Promise.resolve();

    const coldRequest = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(coldRequest.promise);

    const fetchPromise = fetchData("claude", "month");

    expect(get(isLoading)).toBe(true);
    expect(get(usageData)).toEqual(
      expect.objectContaining({
        total_cost: 0,
        total_tokens: 0,
        session_count: 0,
      }),
    );

    coldRequest.resolve(makePayload({ total_cost: 7.1 }));
    await fetchPromise;

    expect(get(usageData)).toEqual(expect.objectContaining({ total_cost: 7.1 }));
  });

  it("logs backend usage warnings returned by warm-cache requests", async () => {
    const { warmCache } = await loadUsageModule();
    mockInvoke.mockResolvedValueOnce(
      makePayload({ usage_warning: "Cursor API returned no usage entries." }),
    );

    warmCache("cursor", "week");

    await vi.waitFor(() => {
      expect(mockLogger.warn).toHaveBeenCalledWith(
        "usage",
        expect.stringContaining("Backend warning (warm-cache): provider=cursor period=week offset=0"),
      );
    });
  });

  it("never warms year, the most expensive view", async () => {
    const { warmCache } = await loadUsageModule();
    mockInvoke.mockResolvedValue(makePayload());

    warmCache("claude", "year");
    warmCache("claude", "week");

    await vi.waitFor(() => expect(mockInvoke).toHaveBeenCalledTimes(1));
    await new Promise((r) => setTimeout(r, 0));
    expect(mockInvoke).toHaveBeenCalledTimes(1);
    expect(mockInvoke).toHaveBeenCalledWith("get_usage_data", expect.objectContaining({ period: "week" }));
  });

  it("skips a view fetched since the last publish, and warms it after the next", async () => {
    const { fetchData, notePublish, warmCache } = await loadUsageModule();
    mockInvoke.mockResolvedValue(makePayload());
    await fetchData("claude", "week");

    warmCache("claude", "week");
    await new Promise((r) => setTimeout(r, 0));
    expect(mockInvoke).toHaveBeenCalledTimes(1);

    notePublish();
    warmCache("claude", "week");
    await vi.waitFor(() => expect(mockInvoke).toHaveBeenCalledTimes(2));
  });

  it("holds warm-ups until the publish, and a navigation drops those still queued", async () => {
    const { fetchData, holdWarmupsUntilPublish, notePublish, warmCache } = await loadUsageModule();
    mockInvoke.mockResolvedValue(makePayload());

    holdWarmupsUntilPublish();
    warmCache("claude", "week");
    await new Promise((r) => setTimeout(r, 0));
    expect(mockInvoke).not.toHaveBeenCalled();

    notePublish();
    await vi.waitFor(() => expect(mockInvoke).toHaveBeenCalledTimes(1));

    holdWarmupsUntilPublish();
    warmCache("claude", "month");
    await fetchData("codex", "day");
    notePublish();
    await new Promise((r) => setTimeout(r, 0));
    expect(mockInvoke).toHaveBeenCalledTimes(2);
    expect(mockInvoke).not.toHaveBeenCalledWith("get_usage_data", expect.objectContaining({ period: "month" }));
  });
});

describe("selective cache invalidation", () => {
  it("clears only the targeted providers and keeps unrelated warm caches", async () => {
    const { usageData, isLoading, fetchData, clearUsageCacheForProviders } = await loadUsageModule();
    const claude = makePayload({ total_cost: 6.4, period_label: "Claude month" });
    const codex = makePayload({ total_cost: 2.5, period_label: "Codex month" });
    mockInvoke.mockResolvedValueOnce(claude);
    await fetchData("claude", "month");
    mockInvoke.mockResolvedValueOnce(codex);
    await fetchData("codex", "month");

    clearUsageCacheForProviders(["claude"]);

    const codexRefresh = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(codexRefresh.promise);
    const codexFetchPromise = fetchData("codex", "month");

    expect(get(usageData)).toEqual(codex);
    expect(get(isLoading)).toBe(false);
    await codexFetchPromise;

    const claudeRefetch = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(claudeRefetch.promise);
    const claudeFetchPromise = fetchData("claude", "month");

    expect(get(isLoading)).toBe(true);
    expect(get(usageData)).toEqual(
      expect.objectContaining({
        total_cost: 0,
        total_tokens: 0,
        session_count: 0,
      }),
    );

    claudeRefetch.resolve(claude);
    await claudeFetchPromise;
    codexRefresh.resolve(codex);
  });

  it("allows the current view to be re-seeded after a targeted invalidation", async () => {
    const { usageData, isLoading, fetchData, clearUsageCacheForProviders, seedUsageCache } =
      await loadUsageModule();
    const initial = makePayload({ total_cost: 4.2, period_label: "Today" });
    mockInvoke.mockResolvedValueOnce(initial);
    await fetchData("claude", "day");

    clearUsageCacheForProviders(["claude"]);

    const reseeded = makePayload({ total_cost: 8.8, period_label: "Today" });
    seedUsageCache("claude", "day", 0, reseeded);

    const refresh = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(refresh.promise);
    const fetchPromise = fetchData("claude", "day");

    expect(get(usageData)).toEqual(reseeded);
    expect(get(isLoading)).toBe(false);
    await fetchPromise;

    refresh.resolve(reseeded);
  });
});

describe("shallowPayloadEqual", () => {
  it("returns true for structurally identical payloads", async () => {
    const { shallowPayloadEqual } = await loadUsageModule();
    const a = makePayload();
    const b = makePayload();
    expect(shallowPayloadEqual(a, b)).toBe(true);
  });

  it("returns false when a key numeric field differs", async () => {
    const { shallowPayloadEqual } = await loadUsageModule();
    const a = makePayload({ total_cost: 10.02 });
    const b = makePayload({ total_cost: 0.85 });
    expect(shallowPayloadEqual(a, b)).toBe(false);
  });

  it("returns false when chart_buckets length differs", async () => {
    const { shallowPayloadEqual } = await loadUsageModule();
    const a = makePayload({ chart_buckets: [] });
    const b = makePayload({
      chart_buckets: [{ label: "12:00", sort_key: "2026-03-16T12:00:00", total: 1.0, segments: [] }],
    });
    expect(shallowPayloadEqual(a, b)).toBe(false);
  });

  it("returns false when period_label differs", async () => {
    const { shallowPayloadEqual } = await loadUsageModule();
    const a = makePayload({ period_label: "Today" });
    const b = makePayload({ period_label: "March 16, 2026" });
    expect(shallowPayloadEqual(a, b)).toBe(false);
  });

  it("returns false when only the period range differs", async () => {
    const { shallowPayloadEqual } = await loadUsageModule();
    const a = makePayload({ period_range: { kind: "span", start: "2026-11-30", end: "2026-12-01" } });
    const b = makePayload({ period_range: { kind: "span", start: "2026-11-30", end: "2026-12-02" } });
    expect(shallowPayloadEqual(a, b)).toBe(false);
    expect(shallowPayloadEqual(a, makePayload({ period_range: null }))).toBe(false);
  });

  it("returns false when model breakdown costs differ", async () => {
    const { shallowPayloadEqual } = await loadUsageModule();
    const a = makePayload({
      model_breakdown: [{ display_name: "Sonnet", model_key: "sonnet-4-6", cost: 1, tokens: 100, change_stats: null }],
    });
    const b = makePayload({
      model_breakdown: [{ display_name: "Sonnet", model_key: "sonnet-4-6", cost: 2, tokens: 100, change_stats: null }],
    });
    expect(shallowPayloadEqual(a, b)).toBe(false);
  });

  it("returns false when only the profile breakdown differs", async () => {
    const { shallowPayloadEqual } = await loadUsageModule();
    const profile = (cost: number) => ({
      kind: "root" as const,
      name: "AccountB",
      paths: ["/home/u/AccountB"],
      cost,
      tokens: 100,
      session_count: 1,
    });
    const a = makePayload({ profile_stats: [profile(1), profile(2)] });
    expect(shallowPayloadEqual(a, makePayload({ profile_stats: [profile(1), profile(2)] }))).toBe(true);
    expect(shallowPayloadEqual(a, makePayload({ profile_stats: [profile(1), profile(3)] }))).toBe(false);
    expect(shallowPayloadEqual(a, makePayload({ profile_stats: null }))).toBe(false);
    // The same row moved to another directory (shown on hover).
    const moved = { ...profile(1), paths: ["/home/u/AccountB2"] };
    expect(shallowPayloadEqual(a, makePayload({ profile_stats: [moved, profile(2)] }))).toBe(false);
    // Token-only change on a profile row.
    const moreTokens = { ...profile(1), tokens: 200 };
    expect(shallowPayloadEqual(a, makePayload({ profile_stats: [moreTokens, profile(2)] }))).toBe(false);
  });

  it("returns false when only a device's token count differs", async () => {
    const { shallowPayloadEqual } = await loadUsageModule();
    const dev = (total_tokens: number) => ({
      device: "local",
      total_cost: 1,
      total_tokens,
      model_breakdown: [],
      is_local: true,
      status: "online" as const,
      last_synced: null,
      error_message: null,
      cost_percentage: 100,
      include_in_stats: true,
      remote_tz: null,
    });
    const a = makePayload({ device_breakdown: [dev(100)] });
    expect(shallowPayloadEqual(a, makePayload({ device_breakdown: [dev(100)] }))).toBe(true);
    expect(shallowPayloadEqual(a, makePayload({ device_breakdown: [dev(250)] }))).toBe(false);
  });
});

describe("fetchData — shallow equality dedup", () => {
  it("skips usageData.set when background refresh returns identical data", async () => {
    const { usageData, fetchData } = await loadUsageModule();
    const initial = makePayload({ total_cost: 5.0 });
    mockInvoke.mockResolvedValueOnce(initial);
    await fetchData("claude", "day");

    // Track store updates
    const updates: unknown[] = [];
    const unsub = usageData.subscribe((v) => updates.push(v));
    updates.length = 0;

    // Background refresh returns identical payload (same key fields)
    const identical = makePayload({ total_cost: 5.0 });
    mockInvoke.mockResolvedValueOnce(identical);
    await fetchData("claude", "day");

    // Wait for background refresh to resolve
    await vi.waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledTimes(2);
    });
    // Give the .then() callback time to run
    await new Promise((r) => setTimeout(r, 0));

    // The cache hit may fire one set (reference check), but the background
    // refresh should NOT fire another set since data is shallowly equal.
    // At most 1 update from the cache-hit path (if reference differs).
    expect(updates.length).toBeLessThanOrEqual(1);
    unsub();
  });

  it("moves only the stamp when a newer sample brings the same numbers", async () => {
    const { usageData, fetchData } = await loadUsageModule();
    // At launch: last session's copy, restored from disk.
    const restored = makePayload({
      total_cost: 5.0,
      from_cache: true,
      last_updated: "2026-03-16T00:00:00.000Z",
    });
    mockInvoke.mockResolvedValueOnce(restored);
    await fetchData("claude", "day");
    const shown = get(usageData)!;

    // The first refresh publishes the same totals from a fresh sample.
    const published = makePayload({
      total_cost: 5.0,
      from_cache: false,
      last_updated: "2026-03-16T00:40:00.000Z",
    });
    mockInvoke.mockResolvedValueOnce(published);
    await fetchData("claude", "day", 0, { silent: true });

    await vi.waitFor(() => {
      expect(get(usageData)?.from_cache).toBe(false);
    });
    const now = get(usageData)!;
    expect(now.last_updated).toBe(published.last_updated);
    expect(now.chart_buckets).toBe(shown.chart_buckets);
  });
});

describe("warmAllPeriods", () => {
  it("warms every lightweight period except the skipped one", async () => {
    const { warmAllPeriods } = await loadUsageModule();
    mockInvoke.mockResolvedValue(makePayload());

    warmAllPeriods("claude", "day");

    await vi.waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledTimes(3);
    });

    const calledPeriods = new Set(
      mockInvoke.mock.calls
        .filter(([command]) => command === "get_usage_data")
        .map(([, args]) => (args as { period: string }).period),
    );

    expect(calledPeriods).toEqual(new Set(["5h", "week", "month"]));
  });

  it("issues each warm request only after the previous one resolves", async () => {
    const { warmAllPeriods } = await loadUsageModule();
    const first = deferred<UsagePayload>();
    const second = deferred<UsagePayload>();
    mockInvoke
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(second.promise)
      .mockResolvedValue(makePayload());

    warmAllPeriods("claude", "day");

    await vi.waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledTimes(1);
    });
    await new Promise((r) => setTimeout(r, 0));
    expect(mockInvoke).toHaveBeenCalledTimes(1);

    first.resolve(makePayload());
    await vi.waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledTimes(2);
    });
    await new Promise((r) => setTimeout(r, 0));
    expect(mockInvoke).toHaveBeenCalledTimes(2);

    second.reject(new Error("backend unavailable"));
    await vi.waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledTimes(3);
    });
  });

  it("marks warm requests as background so they do not move the active view", async () => {
    const { warmAllPeriods } = await loadUsageModule();
    mockInvoke.mockResolvedValue(makePayload());

    warmAllPeriods("codex", "5h");

    await vi.waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledTimes(3);
    });
    for (const [command, args] of mockInvoke.mock.calls) {
      expect(command).toBe("get_usage_data");
      expect(args).toEqual(expect.objectContaining({ provider: "codex", background: true }));
    }
  });
});

describe("warmStartupViews", () => {
  it("warms 5h then day across tabs, the All tab last in each period, its month last of all", async () => {
    const { warmStartupViews } = await loadUsageModule();
    mockInvoke.mockResolvedValue(makePayload());

    warmStartupViews(["all", "claude", "codex"], { provider: "all", period: "day" });

    await vi.waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledTimes(11);
    });
    const order = mockInvoke.mock.calls.map(([, args]) => {
      const { provider, period } = args as { provider: string; period: string };
      return `${provider}/${period}`;
    });
    expect(order).toEqual([
      "claude/5h", "codex/5h", "all/5h",
      "claude/day", "codex/day",
      "claude/week", "codex/week", "all/week",
      "claude/month", "codex/month", "all/month",
    ]);
  });
});

describe("All-tab scope", () => {
  it("requests and caches the enabled integrations instead of `all`", async () => {
    mockInvoke.mockResolvedValue(makePayload());
    const { settings } = await import("./settings.js");
    const { createDefaultHeaderTabs } = await import("../providerMetadata.js");
    const tabs = createDefaultHeaderTabs();
    tabs.codex = { ...tabs.codex, enabled: false };
    settings.update((current) => ({ ...current, headerTabs: tabs }));

    const { fetchData } = await loadUsageModule();
    await fetchData("all", "day", 0);
    expect(mockInvoke).toHaveBeenCalledWith("get_usage_data", {
      provider: "claude+cursor+kimi+gemini",
      period: "day",
      offset: 0,
    });

    // Re-enabling the tab is a different scope, so it must hit IPC again
    // rather than reuse the claude+cursor+kimi+gemini cache entry.
    const restored = { ...tabs, codex: { ...tabs.codex, enabled: true } };
    settings.update((current) => ({ ...current, headerTabs: restored }));
    await fetchData("all", "day", 0);
    expect(mockInvoke).toHaveBeenLastCalledWith("get_usage_data", {
      provider: "all",
      period: "day",
      offset: 0,
    });
    expect(mockInvoke).toHaveBeenCalledTimes(2);
  });

  it("leaves single-provider tabs untouched", async () => {
    mockInvoke.mockResolvedValue(makePayload());
    const { fetchData } = await loadUsageModule();
    await fetchData("codex", "week", 0);
    expect(mockInvoke).toHaveBeenCalledWith("get_usage_data", {
      provider: "codex",
      period: "week",
      offset: 0,
    });
  });
});

describe("seedUsageCache", () => {
  it("seeds the All tab under its Header Tabs scope, so its fetch paints the seed", async () => {
    const { settings } = await import("./settings.js");
    const { createDefaultHeaderTabs } = await import("../providerMetadata.js");
    const tabs = createDefaultHeaderTabs();
    tabs.codex = { ...tabs.codex, enabled: false };
    settings.update((current) => ({ ...current, headerTabs: tabs }));
    const { fetchData, seedUsageCache, usageData, isLoading } = await loadUsageModule();

    seedUsageCache("all", "day", 0, makePayload({ total_cost: 7, from_cache: true }));
    const fresh = deferred<UsagePayload>();
    mockInvoke.mockReturnValueOnce(fresh.promise);
    void fetchData("all", "day", 0);
    expect(get(usageData)?.total_cost).toBe(7);
    expect(get(isLoading)).toBe(false);

    fresh.resolve(makePayload({ total_cost: 8 }));
    await vi.waitFor(() => expect(get(usageData)?.total_cost).toBe(8));
    expect(get(usageData)?.from_cache).toBe(false);
  });
});

describe("subset scope cache invalidation", () => {
  it("drops a subset entry when one of its providers is cleared", async () => {
    const { settings } = await import("./settings.js");
    const { createDefaultHeaderTabs } = await import("../providerMetadata.js");
    const tabs = createDefaultHeaderTabs();
    tabs.codex = { ...tabs.codex, enabled: false };
    settings.update((current) => ({ ...current, headerTabs: tabs }));
    const { fetchData, seedUsageCache, clearUsageCacheForProviders, usageData } =
      await loadUsageModule();

    // Warm entry for the All tab's scope is served synchronously.
    seedUsageCache("claude+cursor+kimi+gemini", "day", 0, makePayload({ total_cost: 9 }));
    mockInvoke.mockReturnValueOnce(deferred<UsagePayload>().promise);
    void fetchData("all", "day", 0);
    expect(get(usageData)?.total_cost).toBe(9);

    // Clearing one member drops the subset entry: the next fetch is cold.
    clearUsageCacheForProviders(["claude"]);
    mockInvoke.mockReturnValueOnce(deferred<UsagePayload>().promise);
    void fetchData("all", "day", 0);
    expect(get(usageData)?.total_cost).not.toBe(9);
  });
});
