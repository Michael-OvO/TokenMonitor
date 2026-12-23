import { describe, expect, it } from "vitest";

import type { DeviceSummary, ProfileUsage, ProjectUsage } from "../types/index.js";
import {
  isKeyInProjects,
  projectKey,
  scopePercent,
  sharePercent,
  sortDevices,
  sortProfiles,
  sortProjects,
} from "./breakdownMetric.js";

function project(name: string, path: string | null, cost: number, tokens: number): ProjectUsage {
  return { name, path, cost, tokens, session_count: 1, sessions: [] };
}

function profile(kind: ProfileUsage["kind"], name: string | null, cost: number, tokens: number): ProfileUsage {
  return { kind, name, paths: [name ?? kind], cost, tokens, session_count: 1 };
}

function device(name: string, is_local: boolean, total_cost: number, total_tokens: number): DeviceSummary {
  return {
    device: name,
    total_cost,
    total_tokens,
    model_breakdown: [],
    is_local,
    status: "online",
    last_synced: null,
    error_message: null,
    cost_percentage: 0,
    include_in_stats: true,
    remote_tz: null,
  };
}

describe("breakdownMetric", () => {
  it("computes sharePercent and returns null when total is zero", () => {
    expect(sharePercent(25, 100)).toBe(25);
    expect(sharePercent(10, 0)).toBeNull();
  });

  it("computes Agents scopePercent using pct_of_total_cost in cost mode and totalTokens in token mode", () => {
    const scope = { tokens: 250, pct_of_total_cost: 42.5 };
    expect(scopePercent(scope, "cost", 1000, 500)).toBe(42.5);
    expect(scopePercent({ tokens: 250, pct_of_total_cost: null }, "cost", 1000, 500)).toBeNull();
    expect(scopePercent(scope, "tokens", 1000, 500)).toBe(25);
    expect(scopePercent(scope, "tokens", undefined, 500)).toBe(50);
    expect(scopePercent(scope, "tokens")).toBeNull();
    expect(scopePercent(scope, "tokens", 0, 500)).toBeNull();
  });

  it("maps null project paths to an empty key", () => {
    expect(projectKey({ path: null })).toBe("");
    expect(projectKey({ path: "/p/app" })).toBe("/p/app");
  });

  it("sorts projects by tokens in token mode with cost tiebreaker and tracks openProject visibility", () => {
    const list = [
      project("Expensive", "/p/expensive", 10, 100),
      project("TieLowCost", "/p/tie-low", 2, 500),
      project("TieHighCost", "/p/tie-high", 5, 500),
      project("HugeTokens", "/p/huge", 1, 2000),
      project("Mid1", "/p/mid1", 4, 400),
      project("Mid2", "/p/mid2", 3, 300),
      project("Mid3", "/p/mid3", 2, 200),
    ];

    expect(sortProjects(list, "cost").map((p) => p.name)).toEqual([
      "Expensive", "TieLowCost", "TieHighCost", "HugeTokens", "Mid1", "Mid2", "Mid3",
    ]);

    const byTokens = sortProjects(list, "tokens");
    expect(byTokens.map((p) => p.name)).toEqual([
      "HugeTokens", "TieHighCost", "TieLowCost", "Mid1", "Mid2", "Mid3", "Expensive",
    ]);

    const top6Cost = sortProjects(list, "cost").slice(0, 6);
    const top6Tokens = byTokens.slice(0, 6);
    expect(isKeyInProjects("/p/expensive", top6Cost)).toBe(true);
    expect(isKeyInProjects("/p/expensive", top6Tokens)).toBe(false);
    expect(isKeyInProjects(null, top6Tokens)).toBe(false);
  });

  it("sorts profiles by tokens while keeping the headless row last", () => {
    const list = [
      profile("default", null, 10, 100),
      profile("root", "Work", 5, 800),
      profile("root", "Side", 2, 800),
      profile("headless", null, 1, 99_999),
    ];

    expect(sortProfiles(list, "cost").map((p) => p.name ?? p.kind)).toEqual([
      "default", "Work", "Side", "headless",
    ]);
    expect(sortProfiles(list, "tokens").map((p) => p.name ?? p.kind)).toEqual([
      "Work", "Side", "default", "headless",
    ]);
  });

  it("sorts devices by metric while always keeping the local device first", () => {
    const list = [
      device("remote-expensive", false, 50, 100),
      device("local-box", true, 1, 10),
      device("remote-token-heavy", false, 5, 9_000),
      device("remote-tie-high-cost", false, 20, 9_000),
    ];

    expect(sortDevices(list, "cost").map((d) => d.device)).toEqual([
      "local-box", "remote-expensive", "remote-tie-high-cost", "remote-token-heavy",
    ]);
    expect(sortDevices(list, "tokens").map((d) => d.device)).toEqual([
      "local-box", "remote-tie-high-cost", "remote-token-heavy", "remote-expensive",
    ]);
  });
});
