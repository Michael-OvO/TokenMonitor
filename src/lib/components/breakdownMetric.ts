import type { DeviceSummary, ProfileUsage, ProjectUsage, ScopeUsageSummary } from "../types/index.js";

export type BreakdownMetric = "cost" | "tokens";

export function projectKey(p: Pick<ProjectUsage, "path">): string {
  return p.path ?? "";
}

export function sharePercent(value: number, total: number): number | null {
  return total > 0 ? (value / total) * 100 : null;
}

/**
 * Share shown on an Agents outer row. Cost mode uses Rust's `pct_of_total_cost`
 * (denominator = `payload.total_cost`); token mode mirrors that with
 * `totalTokens`, falling back to `fallbackTotalTokens` if not passed.
 */
export function scopePercent(
  scope: Pick<ScopeUsageSummary, "tokens" | "pct_of_total_cost">,
  metric: BreakdownMetric,
  totalTokens?: number,
  fallbackTotalTokens = 0,
): number | null {
  if (metric === "cost") return scope.pct_of_total_cost;
  const denom = totalTokens ?? fallbackTotalTokens;
  return sharePercent(scope.tokens, denom);
}

/** Sort projects for the chosen metric; cost mode preserves the backend order. */
export function sortProjects(projects: readonly ProjectUsage[], metric: BreakdownMetric): ProjectUsage[] {
  if (metric === "cost") return [...projects];
  return [...projects].sort((a, b) => (b.tokens - a.tokens) || (b.cost - a.cost));
}

export function isKeyInProjects(key: string | null, visible: readonly Pick<ProjectUsage, "path">[]): boolean {
  return key !== null && visible.some((p) => projectKey(p) === key);
}

/** Sort Claude profiles for the chosen metric, keeping the headless ledger last. */
export function sortProfiles(profiles: readonly ProfileUsage[], metric: BreakdownMetric): ProfileUsage[] {
  if (metric === "cost") return [...profiles];
  return [...profiles].sort((a, b) => {
    const aHeadless = a.kind === "headless" ? 1 : 0;
    const bHeadless = b.kind === "headless" ? 1 : 0;
    if (aHeadless !== bHeadless) return aHeadless - bHeadless;
    return (b.tokens - a.tokens) || (b.cost - a.cost);
  });
}

/** Sort devices: local device always first, then descending by the chosen metric. */
export function sortDevices(devices: readonly DeviceSummary[], metric: BreakdownMetric): DeviceSummary[] {
  return [...devices].sort((a, b) => {
    if (a.is_local && !b.is_local) return -1;
    if (!a.is_local && b.is_local) return 1;
    if (metric === "tokens") {
      return (b.total_tokens - a.total_tokens) || (b.total_cost - a.total_cost);
    }
    return b.total_cost - a.total_cost;
  });
}
