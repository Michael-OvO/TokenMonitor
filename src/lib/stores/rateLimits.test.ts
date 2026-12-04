import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { get } from "svelte/store";
import type { ProviderRateLimits, RateLimitsPayload } from "../types/index.js";

const mockInvoke = vi.fn();
const mockLoad = vi.fn();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => mockInvoke(...args),
}));

vi.mock("@tauri-apps/plugin-store", () => ({
  load: (...args: unknown[]) => mockLoad(...args),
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

function providerRateLimits(
  provider: "claude" | "codex" | "cursor",
  overrides: Partial<ProviderRateLimits> = {},
): ProviderRateLimits {
  return {
    provider,
    planTier: provider === "claude" ? "Pro" : null,
    windows: [],
    extraUsage: null,
    credits: null,
    stale: false,
    error: null,
    retryAfterSeconds: null,
    cooldownUntil: null,
    fetchedAt: "2026-03-17T00:00:00.000Z",
    ...overrides,
  };
}

function makePayload(overrides: Partial<RateLimitsPayload> = {}): RateLimitsPayload {
  return {
    claude: providerRateLimits("claude"),
    codex: providerRateLimits("codex"),
    ...overrides,
  };
}

function makeStore(saved: Record<string, unknown> = {}) {
  const values = new Map(Object.entries(saved));
  return {
    get: vi.fn(async (key: string) => values.get(key) ?? null),
    set: vi.fn(async (key: string, value: unknown) => {
      values.set(key, value);
    }),
    save: vi.fn().mockResolvedValue(undefined),
  };
}

function installStoreMap(stores: Record<string, ReturnType<typeof makeStore>>) {
  mockLoad.mockImplementation(async (file: string) => {
    const store = stores[file];
    if (!store) {
      throw new Error(`Unexpected store load for ${file}`);
    }
    return store;
  });
}

async function loadRateLimitStore() {
  return import("./rateLimits.js");
}

beforeEach(() => {
  vi.resetModules();
  vi.useRealTimers();
  mockInvoke.mockReset();
  mockLoad.mockReset();
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("hydrateRateLimits", () => {
  it("hydrates provider-specific stores and migrates legacy payloads", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-03-17T12:00:30.000Z"));

    const legacyPayload = makePayload({
      claude: providerRateLimits("claude", {
        windows: [
          {
            windowId: "five_hour",
            label: "Session (5hr)",
            utilization: 33,
            resetsAt: "2026-03-17T14:00:00.000Z",
          },
        ],
        cooldownUntil: "2026-03-17T12:05:00.000Z",
        fetchedAt: "2026-03-17T12:00:00.000Z",
      }),
    });

    const legacyStore = makeStore({ payload: legacyPayload });
    const claudeStore = makeStore();
    const codexStore = makeStore({
      payload: providerRateLimits("codex", {
        windows: [
          {
            windowId: "primary",
            label: "Session (5hr)",
            utilization: 7,
            resetsAt: "2026-03-17T13:00:00.000Z",
          },
        ],
        fetchedAt: "2026-03-17T11:58:00.000Z",
      }),
      lastSuccessfulAt: "2026-03-17T11:58:00.000Z",
    });

    installStoreMap({
      "rate-limits.json": legacyStore,
      "rate-limits-claude.json": claudeStore,
      "rate-limits-codex.json": codexStore,
      "rate-limits-cursor.json": makeStore(),
      "rate-limits-kimi.json": makeStore(),
      "rate-limits-gemini.json": makeStore(),
    });

    const { hydrateRateLimits, rateLimitsData, rateLimitsMonitorState, rateLimitsRequestState } =
      await loadRateLimitStore();

    await hydrateRateLimits();

    expect(get(rateLimitsData)).toEqual({
      claude: legacyPayload.claude,
      codex: expect.objectContaining({
        provider: "codex",
      }),
      cursor: null,
      kimi: null,
      gemini: null,
    });
    expect(get(rateLimitsMonitorState).claude.lastSuccessAt).toBe("2026-03-17T12:00:00.000Z");
    expect(get(rateLimitsRequestState).deferredUntil).toBe("2026-03-17T12:05:00.000Z");
    expect(claudeStore.set).toHaveBeenCalledWith(
      "payload",
      expect.objectContaining({ provider: "claude" }),
    );
  });
});

describe("fetchRateLimits", () => {
  it("keeps an existing provider error visible while a retry request is loading", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-03-17T12:10:00.000Z"));

    const legacyStore = makeStore();
    const claudeStore = makeStore({
      payload: providerRateLimits("claude", {
        windows: [],
        error: "Usage API returned 429",
        cooldownUntil: null,
        fetchedAt: "2026-03-17T11:59:00.000Z",
      }),
      lastSuccessfulAt: "2026-03-17T11:55:00.000Z",
    });
    const codexStore = makeStore();
    installStoreMap({
      "rate-limits.json": legacyStore,
      "rate-limits-claude.json": claudeStore,
      "rate-limits-codex.json": codexStore,
      "rate-limits-cursor.json": makeStore(),
      "rate-limits-kimi.json": makeStore(),
      "rate-limits-gemini.json": makeStore(),
    });

    const request = deferred<RateLimitsPayload>();
    mockInvoke.mockReturnValueOnce(request.promise);

    const { fetchRateLimits, rateLimitsMonitorState, rateLimitsRequestState } =
      await loadRateLimitStore();

    const fetchPromise = fetchRateLimits("claude");

    await vi.waitFor(() => {
      expect(get(rateLimitsMonitorState).claude.loading).toBe(true);
    });

    expect(get(rateLimitsMonitorState).claude.error).toBe("Usage API returned 429");
    expect(get(rateLimitsRequestState).error).toBe("Usage API returned 429");

    request.resolve(
      makePayload({
        claude: providerRateLimits("claude", {
          windows: [
            {
              windowId: "five_hour",
              label: "Session (5hr)",
              utilization: 19,
              resetsAt: "2026-03-17T14:10:00.000Z",
            },
          ],
          error: null,
          fetchedAt: "2026-03-17T12:10:10.000Z",
        }),
        codex: null,
      }),
    );
    await fetchPromise;

    expect(get(rateLimitsMonitorState).claude.error).toBeNull();
    expect(get(rateLimitsRequestState).error).toBeNull();
  });

  it("fetches and persists only the requested provider while keeping provider-level monitor state", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-03-17T12:01:30.000Z"));

    const legacyStore = makeStore();
    const claudeStore = makeStore();
    const codexStore = makeStore();
    installStoreMap({
      "rate-limits.json": legacyStore,
      "rate-limits-claude.json": claudeStore,
      "rate-limits-codex.json": codexStore,
      "rate-limits-cursor.json": makeStore(),
      "rate-limits-kimi.json": makeStore(),
      "rate-limits-gemini.json": makeStore(),
    });

    const request = deferred<RateLimitsPayload>();
    const payload = makePayload({
      claude: providerRateLimits("claude", {
        windows: [
          {
            windowId: "five_hour",
            label: "Session (5hr)",
            utilization: 24,
            resetsAt: "2026-03-17T14:00:00.000Z",
          },
        ],
        fetchedAt: "2026-03-17T12:01:00.000Z",
      }),
      codex: null,
    });
    mockInvoke.mockReturnValueOnce(request.promise);

    const { fetchRateLimits, rateLimitsData, rateLimitsMonitorState, rateLimitsRequestState } =
      await loadRateLimitStore();

    const fetchPromise = fetchRateLimits("claude");

    await vi.waitFor(() => {
      expect(get(rateLimitsMonitorState).claude.loading).toBe(true);
    });

    request.resolve(payload);
    await fetchPromise;

    expect(mockInvoke).toHaveBeenCalledWith("get_rate_limits", { provider: "claude" });
    expect(get(rateLimitsData)?.claude).toEqual(payload.claude);
    expect(get(rateLimitsMonitorState).claude).toEqual({
      loading: false,
      loaded: true,
      error: null,
      // Pre-rewrite this was 12:06:00 (a 5-minute throttle floor). Now
      // that Claude's `minFetchIntervalMs` is 0, the only deferral source
      // is an active server-side cooldown — and there is none here, so
      // the next eligible fetch is immediate (`null`).
      deferredUntil: null,
      failureStreak: 0,
      lastAttemptAt: "2026-03-17T12:01:00.000Z",
      lastSuccessAt: "2026-03-17T12:01:00.000Z",
    });
    expect(get(rateLimitsRequestState)).toEqual({
      loading: false,
      loaded: true,
      error: null,
      deferredUntil: null,
    });
    expect(claudeStore.set).toHaveBeenCalledWith(
      "payload",
      expect.objectContaining({ provider: "claude" }),
    );
    expect(codexStore.set).not.toHaveBeenCalled();
  });

  it("defers Claude refreshes during cooldown and retries automatically once the defer window closes", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-03-17T12:00:00.000Z"));

    const claudeStore = makeStore({
      payload: providerRateLimits("claude", {
        windows: [
          {
            windowId: "five_hour",
            label: "Session (5hr)",
            utilization: 61,
            resetsAt: "2026-03-17T14:00:00.000Z",
          },
        ],
        cooldownUntil: "2026-03-17T12:00:02.000Z",
        fetchedAt: "2026-03-17T12:00:00.000Z",
      }),
      lastSuccessfulAt: "2026-03-17T11:55:00.000Z",
    });
    const codexStore = makeStore();
    const legacyStore = makeStore();
    installStoreMap({
      "rate-limits.json": legacyStore,
      "rate-limits-claude.json": claudeStore,
      "rate-limits-codex.json": codexStore,
      "rate-limits-cursor.json": makeStore(),
      "rate-limits-kimi.json": makeStore(),
      "rate-limits-gemini.json": makeStore(),
    });

    mockInvoke.mockResolvedValueOnce(
      makePayload({
        claude: providerRateLimits("claude", {
          windows: [
            {
              windowId: "five_hour",
              label: "Session (5hr)",
              utilization: 18,
              resetsAt: "2026-03-17T14:30:00.000Z",
            },
          ],
          fetchedAt: "2026-03-17T12:05:00.000Z",
        }),
        codex: null,
      }),
    );

    const { fetchRateLimits, rateLimitsMonitorState } = await loadRateLimitStore();

    await fetchRateLimits("claude");

    expect(mockInvoke).not.toHaveBeenCalled();
    // Deferral is now driven entirely by `cooldownUntil` since the
    // throttle is gone — fetch can retry as soon as the cooldown lifts
    // (12:00:02), not after a 5-minute floor.
    expect(get(rateLimitsMonitorState).claude.deferredUntil).toBe("2026-03-17T12:00:02.000Z");

    await vi.advanceTimersByTimeAsync(2_100);

    expect(mockInvoke).toHaveBeenCalledWith("get_rate_limits", { provider: "claude" });
    expect(get(rateLimitsMonitorState).claude.lastSuccessAt).toBe("2026-03-17T12:05:00.000Z");
  });

  it("clamps very short retry delays to avoid sub-second error thrash", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-03-17T12:00:00.000Z"));

    const legacyStore = makeStore();
    const claudeStore = makeStore();
    const codexStore = makeStore({
      payload: providerRateLimits("codex", {
        windows: [],
        error: "No rate limit data in Codex session files",
        cooldownUntil: "2026-03-17T12:00:00.100Z",
        fetchedAt: "2026-03-17T11:58:00.000Z",
      }),
      lastSuccessfulAt: "2026-03-17T11:58:00.000Z",
    });
    installStoreMap({
      "rate-limits.json": legacyStore,
      "rate-limits-claude.json": claudeStore,
      "rate-limits-codex.json": codexStore,
      "rate-limits-cursor.json": makeStore(),
      "rate-limits-kimi.json": makeStore(),
      "rate-limits-gemini.json": makeStore(),
    });

    mockInvoke.mockResolvedValueOnce(
      makePayload({
        claude: null,
        codex: providerRateLimits("codex", {
          windows: [
            {
              windowId: "primary",
              label: "Session (5hr)",
              utilization: 11,
              resetsAt: "2026-03-17T13:00:00.000Z",
            },
          ],
          error: null,
          fetchedAt: "2026-03-17T12:00:01.200Z",
        }),
      }),
    );

    const { fetchRateLimits } = await loadRateLimitStore();

    await fetchRateLimits("codex");
    expect(mockInvoke).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(200);
    expect(mockInvoke).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(900);
    expect(mockInvoke).toHaveBeenCalledWith("get_rate_limits", { provider: "codex" });
  });

  it("fetches only the eligible provider in all-scope mode", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-03-17T12:00:30.000Z"));

    // Pre-rewrite this test relied on the 5-minute throttle to make
    // Claude ineligible. With `minFetchIntervalMs: 0` for both
    // providers, the *only* deferral source is an active cooldown — so
    // we deliberately give Claude a cooldown that runs past `now` to
    // test the "filter ineligible providers" branch.
    const claudeStore = makeStore({
      payload: providerRateLimits("claude", {
        windows: [
          {
            windowId: "five_hour",
            label: "Session (5hr)",
            utilization: 14,
            resetsAt: "2026-03-17T14:00:00.000Z",
          },
        ],
        cooldownUntil: "2026-03-17T12:05:00.000Z",
        fetchedAt: "2026-03-17T12:00:00.000Z",
      }),
      lastSuccessfulAt: "2026-03-17T12:00:00.000Z",
    });
    const codexStore = makeStore({
      payload: providerRateLimits("codex", {
        windows: [
          {
            windowId: "primary",
            label: "Session (5hr)",
            utilization: 7,
            resetsAt: "2026-03-17T13:00:00.000Z",
          },
        ],
        fetchedAt: "2026-03-17T11:58:00.000Z",
      }),
      lastSuccessfulAt: "2026-03-17T11:58:00.000Z",
    });
    const legacyStore = makeStore();
    installStoreMap({
      "rate-limits.json": legacyStore,
      "rate-limits-claude.json": claudeStore,
      "rate-limits-codex.json": codexStore,
      "rate-limits-cursor.json": makeStore(),
      "rate-limits-kimi.json": makeStore(),
      "rate-limits-gemini.json": makeStore(),
    });

    mockInvoke.mockImplementation(async (_cmd: string, args: Record<string, string>) => {
      if (args.provider === "codex") {
        return makePayload({
          claude: null,
          codex: providerRateLimits("codex", {
            windows: [
              {
                windowId: "primary",
                label: "Session (5hr)",
                utilization: 9,
                resetsAt: "2026-03-17T13:30:00.000Z",
              },
            ],
            fetchedAt: "2026-03-17T12:00:30.000Z",
          }),
        });
      }
      return makePayload({ claude: null, codex: null });
    });

    const { fetchRateLimits, rateLimitsData, rateLimitsMonitorState, rateLimitsRequestState } =
      await loadRateLimitStore();

    await fetchRateLimits("all");

    expect(mockInvoke).toHaveBeenCalledWith("get_rate_limits", { provider: "codex" });
    expect(mockInvoke).toHaveBeenCalledWith("get_rate_limits", { provider: "cursor" });
    expect(get(rateLimitsData)?.claude).toEqual(expect.objectContaining({ provider: "claude" }));
    expect(get(rateLimitsData)?.codex).toEqual(
      expect.objectContaining({
        provider: "codex",
        fetchedAt: "2026-03-17T12:00:30.000Z",
      }),
    );
    expect(get(rateLimitsMonitorState).claude.deferredUntil).toBe("2026-03-17T12:05:00.000Z");
    expect(get(rateLimitsRequestState).deferredUntil).toBe("2026-03-17T12:05:00.000Z");
  });

  it("suppresses the first transport failure when prior provider data exists", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-03-17T12:10:00.000Z"));

    const claudeStore = makeStore({
      payload: providerRateLimits("claude", {
        windows: [
          {
            windowId: "five_hour",
            label: "Session (5hr)",
            utilization: 28,
            resetsAt: "2026-03-17T14:00:00.000Z",
          },
        ],
        fetchedAt: "2026-03-17T11:59:00.000Z",
      }),
      lastSuccessfulAt: "2026-03-17T11:59:00.000Z",
    });
    const codexStore = makeStore();
    const legacyStore = makeStore();
    installStoreMap({
      "rate-limits.json": legacyStore,
      "rate-limits-claude.json": claudeStore,
      "rate-limits-codex.json": codexStore,
      "rate-limits-cursor.json": makeStore(),
      "rate-limits-kimi.json": makeStore(),
      "rate-limits-gemini.json": makeStore(),
    });

    mockInvoke.mockRejectedValueOnce(new Error("backend unavailable"));

    const { fetchRateLimits, rateLimitsMonitorState, rateLimitsRequestState } =
      await loadRateLimitStore();

    await fetchRateLimits("claude");

    expect(get(rateLimitsMonitorState).claude.failureStreak).toBe(1);
    expect(get(rateLimitsMonitorState).claude.error).toBeNull();
    expect(get(rateLimitsRequestState).error).toBeNull();
  });

  it("stores no error text when the failure has none of its own", async () => {
    installStoreMap({
      "rate-limits.json": makeStore(),
      "rate-limits-claude.json": makeStore(),
      "rate-limits-codex.json": makeStore(),
      "rate-limits-cursor.json": makeStore(),
      "rate-limits-kimi.json": makeStore(),
      "rate-limits-gemini.json": makeStore(),
    });
    mockInvoke.mockRejectedValueOnce("backend unavailable").mockRejectedValueOnce({ code: 1 });

    const { fetchRateLimits, rateLimitsMonitorState } = await loadRateLimitStore();

    await fetchRateLimits("claude");
    expect(get(rateLimitsMonitorState).claude.error).toBe("backend unavailable");

    await fetchRateLimits("claude", { force: true });
    expect(get(rateLimitsMonitorState).claude.error).toBeNull();
    expect(get(rateLimitsMonitorState).claude.failureStreak).toBe(2);
  });

  it("asks the backend to probe only when the fetch is forced", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-03-17T12:00:30.000Z"));

    installStoreMap({
      "rate-limits.json": makeStore(),
      "rate-limits-claude.json": makeStore(),
      "rate-limits-codex.json": makeStore(),
      "rate-limits-cursor.json": makeStore(),
      "rate-limits-kimi.json": makeStore(),
      "rate-limits-gemini.json": makeStore(),
    });
    mockInvoke.mockResolvedValue(makePayload({ codex: null }));

    const { fetchRateLimits } = await loadRateLimitStore();

    await fetchRateLimits("claude", { force: true });

    expect(mockInvoke).toHaveBeenCalledTimes(1);
    expect(mockInvoke).toHaveBeenCalledWith("get_rate_limits", {
      provider: "claude",
      force: true,
    });
  });

  it("runs a forced fetch after a plain read already in flight instead of reusing it", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-03-17T12:00:30.000Z"));

    installStoreMap({
      "rate-limits.json": makeStore(),
      "rate-limits-claude.json": makeStore(),
      "rate-limits-codex.json": makeStore(),
      "rate-limits-cursor.json": makeStore(),
      "rate-limits-kimi.json": makeStore(),
      "rate-limits-gemini.json": makeStore(),
    });
    const plainRead = deferred<RateLimitsPayload>();
    mockInvoke.mockReturnValueOnce(plainRead.promise);
    mockInvoke.mockResolvedValue(makePayload({ codex: null }));

    const { fetchRateLimits } = await loadRateLimitStore();

    const plain = fetchRateLimits("claude");
    await vi.waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledTimes(1);
    });
    const forced = fetchRateLimits("claude", { force: true });
    plainRead.resolve(makePayload({ codex: null }));
    await Promise.all([plain, forced]);

    expect(mockInvoke).toHaveBeenCalledTimes(2);
    expect(mockInvoke).toHaveBeenNthCalledWith(1, "get_rate_limits", { provider: "claude" });
    expect(mockInvoke).toHaveBeenNthCalledWith(2, "get_rate_limits", {
      provider: "claude",
      force: true,
    });
  });

  it("serves a plain read from a forced fetch already in flight", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-03-17T12:00:30.000Z"));

    installStoreMap({
      "rate-limits.json": makeStore(),
      "rate-limits-claude.json": makeStore(),
      "rate-limits-codex.json": makeStore(),
      "rate-limits-cursor.json": makeStore(),
      "rate-limits-kimi.json": makeStore(),
      "rate-limits-gemini.json": makeStore(),
    });
    const probe = deferred<RateLimitsPayload>();
    mockInvoke.mockReturnValueOnce(probe.promise);

    const { fetchRateLimits } = await loadRateLimitStore();

    const forced = fetchRateLimits("claude", { force: true });
    await vi.waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledTimes(1);
    });
    const plain = fetchRateLimits("claude");
    probe.resolve(makePayload({ codex: null }));
    await Promise.all([forced, plain]);

    expect(mockInvoke).toHaveBeenCalledTimes(1);
  });

  it("rewrites a provider's file only when its record changed", async () => {
    const claudeStore = makeStore();
    installStoreMap({
      "rate-limits.json": makeStore(),
      "rate-limits-claude.json": claudeStore,
      "rate-limits-codex.json": makeStore(),
      "rate-limits-cursor.json": makeStore(),
      "rate-limits-kimi.json": makeStore(),
      "rate-limits-gemini.json": makeStore(),
    });
    const reading = makePayload({ codex: null });
    const newer = makePayload({
      claude: providerRateLimits("claude", { fetchedAt: "2026-03-17T00:05:00.000Z" }),
      codex: null,
    });
    mockInvoke
      .mockResolvedValueOnce(reading)
      .mockResolvedValueOnce(structuredClone(reading))
      .mockResolvedValueOnce(newer);

    const { fetchRateLimits } = await loadRateLimitStore();

    await fetchRateLimits("claude");
    await fetchRateLimits("claude");
    expect(claudeStore.save).toHaveBeenCalledTimes(1);
    await fetchRateLimits("claude");
    expect(claudeStore.save).toHaveBeenCalledTimes(2);
  });

  it("holds deferred retries while the popover is hidden and re-arms them on show", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-03-17T12:00:00.000Z"));

    installStoreMap({
      "rate-limits.json": makeStore(),
      "rate-limits-claude.json": makeStore({
        payload: providerRateLimits("claude", {
          cooldownUntil: "2026-03-17T12:00:05.000Z",
          fetchedAt: "2026-03-17T12:00:00.000Z",
        }),
      }),
      "rate-limits-codex.json": makeStore(),
      "rate-limits-cursor.json": makeStore(),
      "rate-limits-kimi.json": makeStore(),
      "rate-limits-gemini.json": makeStore(),
    });
    mockInvoke.mockResolvedValue(makePayload({ codex: null }));

    const { fetchRateLimits, setRateLimitRetriesPaused } = await loadRateLimitStore();

    await fetchRateLimits("claude");
    expect(vi.getTimerCount()).toBe(1);
    setRateLimitRetriesPaused(true);
    expect(vi.getTimerCount()).toBe(0);
    await fetchRateLimits("claude");
    expect(vi.getTimerCount()).toBe(0);

    setRateLimitRetriesPaused(false);
    expect(vi.getTimerCount()).toBe(1);
    await vi.advanceTimersByTimeAsync(5_100);
    expect(mockInvoke).toHaveBeenCalledWith("get_rate_limits", { provider: "claude" });
  });
});
