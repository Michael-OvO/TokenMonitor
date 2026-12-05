import { derived, get, writable } from "svelte/store";
import { invoke } from "@tauri-apps/api/core";
import { load } from "@tauri-apps/plugin-store";
import {
  createRateLimitsPayload,
  createRateLimitsMonitorState,
  eligibleProviders,
  hasUsableRateLimitWindows,
  inferLastSuccessfulAt,
  mergeProviderRateLimits,
  providerDeferredUntil,
  providerPayload,
  RATE_LIMIT_PROVIDER_ORDER,
  RATE_LIMIT_PROVIDER_POLICIES,
  replaceProviderPayload,
  requestedProviders,
  scopeRateLimitRequestState,
  shouldSuppressProviderError,
  type RateLimitProvider,
  type RateLimitScope,
} from "../views/rateLimitMonitor.js";
import type {
  ProviderRateLimits,
  RateLimitsMonitorState,
  RateLimitsPayload,
} from "../types/index.js";
import { logger } from "../utils/logger.js";

const CACHE_KEY = "payload";
const LEGACY_CACHE_FILE = "rate-limits.json";
const LAST_SUCCESSFUL_AT_KEY = "lastSuccessfulAt";
const MIN_RETRY_DELAY_MS = 1_000;

interface PersistedProviderRateLimitRecord {
  payload: ProviderRateLimits | null;
  lastSuccessfulAt: string | null;
}

export const rateLimitsData = writable<RateLimitsPayload | null>(null);
export const rateLimitsMonitorState = writable<RateLimitsMonitorState>(createRateLimitsMonitorState());

const requestedScopeStore = writable<RateLimitScope>("all");

export const rateLimitsRequestState = derived(
  [rateLimitsMonitorState, requestedScopeStore],
  ([$monitorState, $scope]) => scopeRateLimitRequestState($monitorState, $scope),
);

let providerStores: Partial<Record<RateLimitProvider, Awaited<ReturnType<typeof load>>>> = {};
let legacyStore: Awaited<ReturnType<typeof load>> | null = null;
let hydratePromise: Promise<void> | null = null;
let inflightFetches: Partial<
  Record<RateLimitProvider, { promise: Promise<void>; force: boolean }>
> = {};
let retryTimers: Partial<Record<RateLimitProvider, ReturnType<typeof setTimeout>>> = {};
let retriesPaused = false;
let lastRequestedScope: RateLimitScope = "all";
/** The record last written per provider, so an unchanged one is not rewritten. */
let persistedRecords: Partial<Record<RateLimitProvider, string>> = {};

async function ensureProviderStore(provider: RateLimitProvider) {
  if (providerStores[provider]) return providerStores[provider];
  const store = await load(RATE_LIMIT_PROVIDER_POLICIES[provider].cacheFile, {
    defaults: {},
    autoSave: true,
  });
  providerStores[provider] = store;
  return store;
}

async function ensureLegacyStore() {
  if (legacyStore) return legacyStore;
  legacyStore = await load(LEGACY_CACHE_FILE, { defaults: {}, autoSave: true });
  return legacyStore;
}

async function readPersistedProviderRecord(
  provider: RateLimitProvider,
): Promise<PersistedProviderRateLimitRecord> {
  const store = await ensureProviderStore(provider);
  const payload = (await store.get<ProviderRateLimits | null>(CACHE_KEY)) ?? null;
  const lastSuccessfulAt =
    (await store.get<string | null>(LAST_SUCCESSFUL_AT_KEY)) ?? inferLastSuccessfulAt(payload);
  return { payload, lastSuccessfulAt };
}

async function readLegacyPayload(): Promise<RateLimitsPayload | null> {
  try {
    const store = await ensureLegacyStore();
    return (await store.get<RateLimitsPayload | null>(CACHE_KEY)) ?? null;
  } catch {
    return null;
  }
}

async function persistProviderRecord(
  provider: RateLimitProvider,
  payload: ProviderRateLimits | null,
  lastSuccessfulAt: string | null,
): Promise<void> {
  const record = JSON.stringify([payload, lastSuccessfulAt]);
  if (persistedRecords[provider] === record) return;
  try {
    const store = await ensureProviderStore(provider);
    await store.set(CACHE_KEY, payload);
    await store.set(LAST_SUCCESSFUL_AT_KEY, lastSuccessfulAt);
    await store.save();
    persistedRecords[provider] = record;
  } catch (error) {
    logger.warn("rateLimits", `Failed to persist ${provider} rate limits: ${error}`);
  }
}

/** Null when the error has no text of its own; the popover then shows its own line. */
function formatFetchError(error: unknown): string | null {
  if (error instanceof Error) return error.message;
  if (typeof error === "string") return error;
  return null;
}

function updateProviderMonitorState(
  provider: RateLimitProvider,
  updater: (current: RateLimitsMonitorState[RateLimitProvider]) => RateLimitsMonitorState[RateLimitProvider],
) {
  rateLimitsMonitorState.update((state) => ({
    ...state,
    [provider]: updater(state[provider]),
  }));
}

function clearRetryTimer(provider: RateLimitProvider) {
  const timer = retryTimers[provider];
  if (!timer) return;
  clearTimeout(timer);
  delete retryTimers[provider];
}

function scheduleProviderRetry(
  payload: RateLimitsPayload | null,
  provider: RateLimitProvider,
) {
  clearRetryTimer(provider);

  const deferredUntil = providerDeferredUntil(providerPayload(payload, provider), provider);
  updateProviderMonitorState(provider, (state) => ({
    ...state,
    deferredUntil,
  }));

  if (!deferredUntil || retriesPaused) return;

  const delay = new Date(deferredUntil).getTime() - Date.now();
  if (delay <= 0) return;
  const retryDelayMs = Math.max(delay, MIN_RETRY_DELAY_MS);

  retryTimers[provider] = setTimeout(() => {
    delete retryTimers[provider];
    void fetchRateLimits(provider);
  }, retryDelayMs + 50);
}

function scheduleScopeRetries(
  payload: RateLimitsPayload | null,
  scope: RateLimitScope,
) {
  const activeProviders = new Set(requestedProviders(scope));
  for (const provider of RATE_LIMIT_PROVIDER_ORDER) {
    if (!activeProviders.has(provider)) {
      clearRetryTimer(provider);
      continue;
    }
    scheduleProviderRetry(payload, provider);
  }
}

/** Hold the deferred retries while the popover is hidden, where nothing shows
 * the limits; re-arm the ones still ahead when it shows again. */
export function setRateLimitRetriesPaused(paused: boolean) {
  if (paused === retriesPaused) return;
  retriesPaused = paused;
  if (paused) {
    for (const provider of RATE_LIMIT_PROVIDER_ORDER) clearRetryTimer(provider);
  } else {
    scheduleScopeRetries(get(rateLimitsData), lastRequestedScope);
  }
}

function mergedPayloadOrNull(payload: RateLimitsPayload): RateLimitsPayload | null {
  if (RATE_LIMIT_PROVIDER_ORDER.every((provider) => !payload[provider])) return null;
  return payload;
}

function hydrateProviderMonitorState(
  provider: RateLimitProvider,
  payload: ProviderRateLimits | null,
  lastSuccessfulAt: string | null,
) {
  updateProviderMonitorState(provider, () => ({
    loading: false,
    loaded: payload !== null || lastSuccessfulAt !== null,
    error: hasUsableRateLimitWindows(payload) ? null : payload?.error ?? null,
    deferredUntil: providerDeferredUntil(payload, provider),
    failureStreak: 0,
    lastAttemptAt: payload?.fetchedAt ?? null,
    lastSuccessAt: lastSuccessfulAt,
  }));
}

// Unforced reads return what the backend's last refresh probed; `force` asks
// it to probe now.
async function fetchProviderRateLimits(
  provider: RateLimitProvider,
  force = false,
): Promise<void> {
  const inflight = inflightFetches[provider];
  if (inflight) {
    if (inflight.force || !force) return inflight.promise;
    // A plain read in flight only returns the cache: probe once it is done.
    await inflight.promise;
    return fetchProviderRateLimits(provider, force);
  }

  const currentPayload = get(rateLimitsData);
  const cachedProvider = providerPayload(currentPayload, provider);

  updateProviderMonitorState(provider, (state) => ({
    ...state,
    loading: true,
    // Keep the previous visible error while retrying so the UI does not
    // oscillate between empty/error states on quick retries.
    error: state.error,
    deferredUntil: providerDeferredUntil(cachedProvider, provider),
  }));

  const startedAt = new Date().toISOString();

  const promise = (async () => {
    try {
      const freshPayload = await invoke<RateLimitsPayload>("get_rate_limits", {
        provider,
        ...(force ? { force: true } : {}),
      });

      const freshProvider = providerPayload(freshPayload, provider);
      const payloadBeforeMerge = get(rateLimitsData);
      const cachedBeforeMerge = providerPayload(payloadBeforeMerge, provider);
      const previousMonitor = get(rateLimitsMonitorState)[provider];
      const mergedProvider = mergeProviderRateLimits(freshProvider, cachedBeforeMerge);
      const nextPayload = mergedPayloadOrNull(
        replaceProviderPayload(payloadBeforeMerge, provider, mergedProvider),
      );

      const hadPriorUsableData = hasUsableRateLimitWindows(cachedBeforeMerge);
      const freshError = freshProvider?.error ?? null;
      const lastAttemptAt = freshProvider?.fetchedAt ?? startedAt;
      const failureStreak = freshError ? previousMonitor.failureStreak + 1 : 0;
      const lastSuccessfulAt = freshError
        ? previousMonitor.lastSuccessAt
        : freshProvider?.fetchedAt ?? previousMonitor.lastSuccessAt ?? startedAt;

      rateLimitsData.set(nextPayload);
      updateProviderMonitorState(provider, (state) => ({
        ...state,
        loading: false,
        loaded: true,
        error: shouldSuppressProviderError(hadPriorUsableData, previousMonitor.failureStreak)
          ? null
          : hasUsableRateLimitWindows(mergedProvider)
            ? null
            : freshError,
        deferredUntil: providerDeferredUntil(mergedProvider, provider),
        failureStreak,
        lastAttemptAt,
        lastSuccessAt: lastSuccessfulAt,
      }));

      await persistProviderRecord(provider, mergedProvider, lastSuccessfulAt);
      scheduleProviderRetry(nextPayload, provider);
    } catch (error) {
      logger.error("rateLimits", `Failed to fetch ${provider} rate limits: ${error}`);
      const previousMonitor = get(rateLimitsMonitorState)[provider];
      const currentData = get(rateLimitsData);
      const currentProvider = providerPayload(currentData, provider);
      const hadPriorUsableData = hasUsableRateLimitWindows(currentProvider);
      const formattedError = formatFetchError(error);

      updateProviderMonitorState(provider, (state) => ({
        ...state,
        loading: false,
        loaded: true,
        error: shouldSuppressProviderError(hadPriorUsableData, previousMonitor.failureStreak)
          ? null
          : formattedError,
        deferredUntil: providerDeferredUntil(currentProvider, provider),
        failureStreak: previousMonitor.failureStreak + 1,
        lastAttemptAt: startedAt,
      }));

      scheduleProviderRetry(currentData, provider);
    } finally {
      delete inflightFetches[provider];
    }
  })();
  inflightFetches[provider] = { promise, force };

  return promise;
}

export async function hydrateRateLimits(): Promise<void> {
  if (hydratePromise) return hydratePromise;
  logger.debug("rateLimits", "Hydrating from cache");

  hydratePromise = (async () => {
    try {
      const [legacyPayload, ...providerRecords] = await Promise.all([
        readLegacyPayload(),
        ...RATE_LIMIT_PROVIDER_ORDER.map((provider) => readPersistedProviderRecord(provider)),
      ]);

      const recordMap = RATE_LIMIT_PROVIDER_ORDER.reduce((map, provider, index) => {
        map[provider] = providerRecords[index];
        return map;
      }, {} as Record<RateLimitProvider, PersistedProviderRateLimitRecord>);

      const payload = RATE_LIMIT_PROVIDER_ORDER.reduce((nextPayload, provider) => {
        nextPayload[provider] = recordMap[provider]?.payload ?? legacyPayload?.[provider] ?? null;
        return nextPayload;
      }, createRateLimitsPayload());

      const normalizedPayload = mergedPayloadOrNull(payload);
      if (normalizedPayload) {
        rateLimitsData.set(normalizedPayload);
      }

      for (const provider of RATE_LIMIT_PROVIDER_ORDER) {
        const lastSuccessfulAt =
          recordMap[provider]?.lastSuccessfulAt ?? inferLastSuccessfulAt(payload[provider]);
        hydrateProviderMonitorState(provider, payload[provider], lastSuccessfulAt);
      }

      if (legacyPayload) {
        const migrations: Promise<void>[] = [];
        for (const provider of RATE_LIMIT_PROVIDER_ORDER) {
          const record = recordMap[provider];
          const providerPayload = payload[provider];
          const lastSuccessfulAt =
            record?.lastSuccessfulAt ?? inferLastSuccessfulAt(providerPayload);
          if (!record?.payload && providerPayload) {
            migrations.push(persistProviderRecord(provider, providerPayload, lastSuccessfulAt));
          }
        }
        await Promise.all(migrations);
      }

      scheduleScopeRetries(normalizedPayload, lastRequestedScope);
    } catch (error) {
      // Reset so the next call retries instead of returning a stale rejection.
      hydratePromise = null;
      throw error;
    }
  })();

  return hydratePromise;
}

export async function fetchRateLimits(
  scope: RateLimitScope = "all",
  options: { force?: boolean } = {},
): Promise<void> {
  logger.debug(
    "rateLimits",
    `Fetching: scope=${scope}${options.force ? " (forced)" : ""}`,
  );
  lastRequestedScope = scope;
  requestedScopeStore.set(scope);
  await hydrateRateLimits();

  const cached = get(rateLimitsData);
  scheduleScopeRetries(cached, scope);

  // The deferred-until check covers normal polling, where we don't want to
  // re-hit the API before the server-suggested retry window. After explicit
  // user actions (Re-grant Keychain access, Enable rate limits) we should
  // bypass it: the cached cooldown was set before the user resolved the
  // underlying problem and would otherwise prevent the very fetch that's
  // supposed to refresh it.
  const providers = options.force
    ? requestedProviders(scope)
    : eligibleProviders(cached, scope);
  if (providers.length === 0) return;

  await Promise.all(
    providers.map((provider) => fetchProviderRateLimits(provider, options.force)),
  );
}
