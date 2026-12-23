<script lang="ts">
  import { tr } from "../i18n/index.js";
  import { tick } from "svelte";
  import { modelColor, formatCost, formatModelCost, formatTokens, deviceColor, deviceDisplayNames } from "../utils/format.js";
  import { settings } from "../stores/settings.js";
  import { chartMetric } from "../stores/usage.js";
  import { logger } from "../utils/logger.js";
  import {
    isKeyInProjects,
    projectKey,
    scopePercent,
    sharePercent,
    sortDevices,
    sortProfiles,
    sortProjects,
  } from "./breakdownMetric.js";
  import type { AccordionToggleDetail, DeviceSummary, ModelSummary, ProfileUsage, ProjectUsage, SessionUsage, SubagentStats } from "../types/index.js";

  const ACCORDION_TRANSITION_MS = 120;
  const MAX_VISIBLE_DEVICES = 5;
  const MAX_VISIBLE_PROJECTS = 6;

  interface Props {
    models: ModelSummary[];
    totalTokens?: number;
    onAccordionToggle?: (detail: AccordionToggleDetail) => void;
    subagentStats: SubagentStats | null;
    projectStats?: ProjectUsage[] | null;
    profileStats?: ProfileUsage[] | null;
    deviceBreakdown?: DeviceSummary[] | null;
    onDeviceSelect?: (device: string) => void;
    onShowAllDevices?: () => void;
  }
  let { models, totalTokens, onAccordionToggle, subagentStats, projectStats, profileStats, deviceBreakdown, onDeviceSelect, onShowAllDevices }: Props = $props();

  let byTokens = $derived($chartMetric === "tokens");
  let subagentTotalTokens = $derived(
    subagentStats ? subagentStats.main.tokens + subagentStats.subagents.tokens : 0,
  );

  let projects = $derived(projectStats ?? []);
  let sortedProjects = $derived(sortProjects(projects, $chartMetric));
  let visibleProjects = $derived(sortedProjects.slice(0, MAX_VISIBLE_PROJECTS));
  let projectsTotal = $derived(projects.reduce((sum, p) => sum + (byTokens ? p.tokens : p.cost), 0));
  // One project open at a time, keyed by path ("" = no project).
  let openProject = $state<string | null>(null);

  $effect(() => {
    if (openProject !== null && !isKeyInProjects(openProject, visibleProjects)) {
      openProject = null;
      void tick().then(() => {
        onAccordionToggle?.({ durationMs: ACCORDION_TRANSITION_MS, expanding: false, scope: "projects" });
      });
    }
  });

  let profiles = $derived(profileStats ?? []);
  let sortedProfiles = $derived(sortProfiles(profiles, $chartMetric));
  let profilesTotal = $derived(profiles.reduce((sum, p) => sum + (byTokens ? p.tokens : p.cost), 0));

  function profileName(p: ProfileUsage): string {
    if (p.kind === "headless") return $tr.settings.headlessClaudeCode;
    if (p.kind === "default") return p.name ?? $tr.breakdown.defaultProfile;
    return p.name ?? p.paths[0] ?? "";
  }

  function sessionLabel(s: SessionUsage): string {
    if (s.title) return s.title;
    const id = s.key.split(":").pop() ?? s.key;
    return $tr.breakdown.untitledSession(id.slice(0, 8));
  }

  function toggleProject(p: ProjectUsage) {
    const key = projectKey(p);
    const expanding = openProject !== key;
    openProject = expanding ? key : null;
    if (expanding) accordionStates = { ...accordionStates, devices: false };
    void tick().then(() => {
      onAccordionToggle?.({ durationMs: ACCORDION_TRANSITION_MS, expanding, scope: "projects" });
    });
  }

  let hiddenModels = $state<string[]>([]);
  $effect(() => {
    const unsub = settings.subscribe((s) => (hiddenModels = s.hiddenModels));
    return unsub;
  });

  let rows = $derived(
    [...models]
      .filter((m) => !hiddenModels.includes(m.model_key))
      .sort((a, b) => b.cost - a.cost)
  );

  // Sort devices: local first, then by active metric descending.
  let sortedDevices = $derived(
    deviceBreakdown ? sortDevices(deviceBreakdown, $chartMetric) : [],
  );

  // Display names (raw `device` stays the identity used for color/selection/toggle).
  let deviceNames = $derived(deviceDisplayNames(sortedDevices.map((d) => d.device)));

  let visibleDevices = $derived(sortedDevices.slice(0, MAX_VISIBLE_DEVICES));
  let hasMoreDevices = $derived(sortedDevices.length > MAX_VISIBLE_DEVICES);
  let devicesTotal = $derived(
    sortedDevices.reduce((sum, d) => sum + (byTokens ? d.total_tokens : d.total_cost), 0),
  );

  type AccordionScope = "main" | "subagents" | "devices";

  // Replace three separate boolean states with one map
  let accordionStates = $state<Record<AccordionScope, boolean>>({
    main: false,
    subagents: false,
    devices: false,
  });

  // Mutual exclusion table
  const MUTUAL_EXCLUSIONS: Record<AccordionScope, AccordionScope[]> = {
    main: ["devices"],
    subagents: ["devices"],
    devices: ["main", "subagents"],
  };

  function toggleAccordion(scope: AccordionScope) {
    const expanding = !accordionStates[scope];
    logger.info("navigation", `Accordion: ${scope} ${expanding ? "expand" : "collapse"}`);

    // Update state immutably
    const next = { ...accordionStates, [scope]: expanding };
    if (expanding) {
      for (const exclusive of MUTUAL_EXCLUSIONS[scope]) {
        next[exclusive] = false;
      }
    }
    accordionStates = next;
    if (expanding && scope === "devices") openProject = null;
    void tick().then(() => {
      onAccordionToggle?.({
        durationMs: ACCORDION_TRANSITION_MS,
        expanding,
        scope,
      });
    });
  }
</script>

<div class="bd">
  <div class="bd-head">
    <span class="bd-title">{$tr.breakdown.title}</span>
  </div>

  {#if subagentStats}
    <div class="bd-sep">{$tr.breakdown.agents}</div>

    <!-- Main agent row -->
    <button
      class="agent-row"
      class:open={accordionStates.main}
      onclick={() => toggleAccordion("main")}
    >
      <span class="ind"><span class="ind-shape"></span></span>
      <span class="agent-bar" style="background:var(--scope-main)"></span>
      <span class="agent-name">{$tr.breakdown.main}</span>
      {#if subagentStats.main.top_models.length > 0}
        <span class="agent-dots" class:hidden={accordionStates.main}>
          {#each subagentStats.main.top_models as m}
            <span class="agent-dot" style="background:{modelColor(m.model_key)}" title={m.display_name}></span>
          {/each}
        </span>
      {/if}
      <span class="agent-cost">{byTokens ? formatTokens(subagentStats.main.tokens) : formatCost(subagentStats.main.cost)}</span>
      <span class="agent-pct">{scopePercent(subagentStats.main, $chartMetric, totalTokens, subagentTotalTokens)?.toFixed(0) ?? "—"}%</span>
    </button>
    {#if accordionStates.main}
      <div class="sub-group">
        <div class="sub-inner">
          {#each subagentStats.main.top_models as m}
          <div class="sub-row">
            <span class="sub-bar" style="background:{modelColor(m.model_key)}"></span>
            <div class="sub-info">
              <div class="sub-name-row">
                <span class="sub-name">{m.display_name}</span>
                <span class="sub-cost">{formatModelCost(m.cost, m.pricing_available, m.model_key, $tr)}</span>
              </div>
              <div class="sub-tokens"><span>{$tr.breakdown.tokensIn(formatTokens(m.input_tokens))}</span><span>{$tr.breakdown.tokensOut(formatTokens(m.output_tokens))}</span>{#if m.cache_read_tokens > 0}<span>{$tr.breakdown.tokensCache(formatTokens(m.cache_read_tokens))}</span>{/if}</div>
            </div>
          </div>
          {/each}
        </div>
      </div>
    {/if}

    <!-- Subagents row -->
    <button
      class="agent-row"
      class:open={accordionStates.subagents}
      onclick={() => toggleAccordion("subagents")}
    >
      <span class="ind"><span class="ind-shape"></span></span>
      <span class="agent-bar" style="background:var(--scope-sub)"></span>
      <span class="agent-name">{$tr.breakdown.subagents} <span class="agent-meta">{subagentStats.subagents.session_count}</span></span>
      {#if subagentStats.subagents.top_models.length > 0}
        <span class="agent-dots" class:hidden={accordionStates.subagents}>
          {#each subagentStats.subagents.top_models as m}
            <span class="agent-dot" style="background:{modelColor(m.model_key)}" title={m.display_name}></span>
          {/each}
        </span>
      {/if}
      <span class="agent-cost">{byTokens ? formatTokens(subagentStats.subagents.tokens) : formatCost(subagentStats.subagents.cost)}</span>
      <span class="agent-pct">{scopePercent(subagentStats.subagents, $chartMetric, totalTokens, subagentTotalTokens)?.toFixed(0) ?? "—"}%</span>
    </button>
    {#if accordionStates.subagents}
      <div class="sub-group">
        <div class="sub-inner">
          {#each subagentStats.subagents.top_models as m}
          <div class="sub-row">
            <span class="sub-bar" style="background:{modelColor(m.model_key)}"></span>
            <div class="sub-info">
              <div class="sub-name-row">
                <span class="sub-name">{m.display_name}</span>
                <span class="sub-cost">{formatModelCost(m.cost, m.pricing_available, m.model_key, $tr)}</span>
              </div>
              <div class="sub-tokens"><span>{$tr.breakdown.tokensIn(formatTokens(m.input_tokens))}</span><span>{$tr.breakdown.tokensOut(formatTokens(m.output_tokens))}</span>{#if m.cache_read_tokens > 0}<span>{$tr.breakdown.tokensCache(formatTokens(m.cache_read_tokens))}</span>{/if}</div>
            </div>
          </div>
          {/each}
        </div>
      </div>
    {/if}

    <!-- Per-scope change attribution -->
    {#if subagentStats.main.added_lines > 0 || subagentStats.main.removed_lines > 0 || subagentStats.subagents.added_lines > 0 || subagentStats.subagents.removed_lines > 0}
      <div class="ch-row">
        {#if subagentStats.main.added_lines > 0 || subagentStats.main.removed_lines > 0}
          <div><span class="ch-scope">{$tr.breakdown.mainShort}</span> <span class="ch-plus">+{subagentStats.main.added_lines.toLocaleString()}</span>/<span class="ch-minus">&minus;{subagentStats.main.removed_lines.toLocaleString()}</span></div>
        {/if}
        {#if subagentStats.subagents.added_lines > 0 || subagentStats.subagents.removed_lines > 0}
          <div><span class="ch-scope">{$tr.breakdown.subShort}</span> <span class="ch-plus">+{subagentStats.subagents.added_lines.toLocaleString()}</span>/<span class="ch-minus">&minus;{subagentStats.subagents.removed_lines.toLocaleString()}</span></div>
        {/if}
      </div>
    {/if}
  {/if}

  <!-- Projects section (Claude/Codex sessions grouped by git repository) -->
  {#if visibleProjects.length > 0}
    <div class="bd-sep">{$tr.breakdown.projects}</div>
    {#each visibleProjects as project (projectKey(project))}
      {@const open = openProject === projectKey(project)}
      <button
        class="agent-row"
        class:open
        onclick={() => toggleProject(project)}
        title={project.path ?? $tr.breakdown.noWorkingDirectory}
      >
        <span class="ind"><span class="ind-shape"></span></span>
        <span class="agent-name proj-name">{project.path ? project.name : $tr.breakdown.noProject} <span class="agent-meta">{project.session_count}</span></span>
        <span class="agent-cost">{byTokens ? formatTokens(project.tokens) : formatCost(project.cost)}</span>
        <span class="agent-pct">{sharePercent(byTokens ? project.tokens : project.cost, projectsTotal)?.toFixed(0) ?? "—"}%</span>
      </button>
      {#if open}
        <div class="sub-group">
          <div class="sub-inner">
            {#each project.sessions as s (s.key)}
            <div class="sub-row">
              <span class="sub-bar" style="background:var(--scope-main)"></span>
              <div class="sub-info">
                <div class="sub-name-row">
                  <span class="sub-name" title={sessionLabel(s)}>{sessionLabel(s)}</span>
                  <span class="sub-cost">{formatCost(s.cost)}</span>
                </div>
                <div class="sub-tokens"><span>{$tr.breakdown.sessionTokens(formatTokens(s.tokens))}</span>{#if s.subagent_cost > 0 && s.cost > 0}<span>{$tr.breakdown.subagentShare(((s.subagent_cost / s.cost) * 100).toFixed(0))}</span>{/if}</div>
              </div>
            </div>
            {/each}
            {#if project.session_count > project.sessions.length}
              <div class="sub-more">{$tr.breakdown.smallerSessions(project.session_count - project.sessions.length)}</div>
            {/if}
          </div>
        </div>
      {/if}
    {/each}
    {#if projects.length > MAX_VISIBLE_PROJECTS}
      <div class="sub-more">{$tr.breakdown.moreProjects(projects.length - MAX_VISIBLE_PROJECTS)}</div>
    {/if}
  {/if}

  <!-- Profiles section (Claude log roots); rows are not expandable -->
  {#if sortedProfiles.length > 0}
    <div class="bd-sep">{$tr.breakdown.profiles}</div>
    {#each sortedProfiles as profile (profile.kind + profile.paths.join("\n"))}
      <div class="model-row" title={profile.paths.join("\n")}>
        <span class="model-name">{profileName(profile)} <span class="agent-meta">{profile.session_count}</span></span>
        <span class="model-cost">{byTokens ? formatTokens(profile.tokens) : formatCost(profile.cost)}</span>
        <span class="agent-pct">{sharePercent(byTokens ? profile.tokens : profile.cost, profilesTotal)?.toFixed(0) ?? "—"}%</span>
      </div>
    {/each}
  {/if}

  <!-- Models section -->
  {#if rows.length > 0}
    <div class="bd-sep">{$tr.breakdown.models}</div>
    {#each rows as row}
      <div class="model-row">
        <span class="model-bar" style="background:{modelColor(row.model_key)}"></span>
        <span class="model-name">{row.display_name}</span>
        <span class="model-cost">{formatModelCost(row.cost, row.pricing_available, row.model_key, $tr)}</span>
        <span class="model-tokens">{formatTokens(row.tokens)}</span>
      </div>
    {/each}
  {/if}

  <!-- Devices section (only when SSH hosts configured) -->
  {#if sortedDevices.length > 0}
    <div class="bd-sep">{$tr.breakdown.devices}</div>

    <button
      class="agent-row"
      class:open={accordionStates.devices}
      onclick={() => toggleAccordion("devices")}
    >
      <span class="ind"><span class="ind-shape"></span></span>
      <span class="agent-name">{$tr.breakdown.devices} <span class="agent-meta">{sortedDevices.length}</span></span>
      <span class="agent-cost">{byTokens ? formatTokens(devicesTotal) : formatCost(devicesTotal)}</span>
    </button>
    {#if accordionStates.devices}
      <div class="sub-group">
        <div class="sub-inner">
          {#each visibleDevices as device (device.device)}
          <div class="device-row">
            <span class="device-color-bar" style="background:{deviceColor(device.device)}"></span>
            <button class="device-info" type="button" onclick={() => onDeviceSelect?.(device.device)}>
              <span class="device-name-row">
                <span class="device-name">{deviceNames.get(device.device) ?? device.device}</span>
                {#if device.is_local}
                  <span class="device-badge">{$tr.breakdown.thisDevice}</span>
                {/if}
                <span class="device-cost">{byTokens ? formatTokens(device.total_tokens) : formatCost(device.total_cost)}</span>
              </span>
            </button>
          </div>
          {/each}
          {#if hasMoreDevices}
            <button class="device-more" onclick={() => onShowAllDevices?.()} type="button">
              {$tr.breakdown.moreDevices(sortedDevices.length - MAX_VISIBLE_DEVICES)}
            </button>
          {/if}
        </div>
      </div>
    {/if}
  {/if}
</div>

<style>
  .bd { padding: 8px 12px 8px; animation: fadeUp var(--t-slow) var(--ease-out) both .12s; }
  .bd-head {
    display: flex; justify-content: space-between; margin-bottom: 6px; padding: 0 2px;
  }
  .bd-title {
    font: 500 var(--fs-fine)/1 var(--font-ui);
    color: var(--t3);
  }
  .bd-sep {
    padding: 6px 9px 2px;
    font: 500 var(--fs-fine)/1 var(--font-ui);
    color: var(--t4);
    opacity: 0.7;
  }

  /* ── Agent rows ── */
  .agent-row {
    display: flex; align-items: center; width: 100%;
    min-height: 26px; padding: 6px 7px; gap: 7px;
    border: none; background: none; border-radius: 6px; cursor: var(--cursor-action);
    font: inherit; color: inherit; text-align: left;
    transition: background var(--t-fast) ease;
  }
  .agent-row:hover { background: var(--surface-2); }
  .agent-bar { width: 2.5px; height: 14px; border-radius: 1.5px; flex-shrink: 0; }
  .agent-name {
    font: 400 var(--fs-label)/1.2 var(--font-ui);
    color: var(--t2); flex: 1; min-width: 0;
  }
  .agent-meta { margin-left: 4px; font: 400 var(--fs-fine)/1 var(--font-ui); color: var(--t4); font-variant-numeric: tabular-nums; }
  .agent-cost { font: 500 var(--fs-label)/1.2 var(--font-ui); color: var(--t1); font-variant-numeric: tabular-nums; }
  .agent-pct { font: 400 var(--fs-small)/1.2 var(--font-ui); color: var(--t3); min-width: 28px; text-align: right; font-variant-numeric: tabular-nums; }

  /* ── Dot → line indicator ── */
  .ind {
    width: 12px; height: 14px; flex-shrink: 0;
    display: flex; align-items: center; justify-content: center;
  }
  .ind-shape {
    width: 4px; height: 4px;
    background: var(--t4);
    border-radius: 2px;
    transition: width var(--t-normal) var(--ease-out),
                height var(--t-normal) var(--ease-out),
                border-radius var(--t-normal) var(--ease-out),
                background var(--t-fast) ease;
    opacity: 0.6;
  }
  .agent-row:hover .ind-shape { opacity: 1; }
  .agent-row.open .ind-shape {
    width: 1.5px; height: 12px;
    border-radius: 1px;
    opacity: 0.4;
  }

  /* ── Model dots (collapsed) ── */
  .agent-dots {
    display: flex; gap: 3px; margin-right: 4px;
    transition: opacity var(--t-slow) ease, transform var(--t-slow) ease;
  }
  .agent-dots.hidden {
    opacity: 0;
    transform: scale(0.5);
    pointer-events: none;
  }
  .agent-dot {
    width: 5px; height: 5px; border-radius: 50%; flex-shrink: 0;
    opacity: 0.8;
    transition: opacity var(--t-fast) ease;
  }
  .agent-row:hover .agent-dot { opacity: 1; }

  /* ── Expandable sections ── */
  .sub-group {
    overflow: hidden;
  }
  .sub-inner { min-height: 0; }

  .sub-row {
    display: flex; align-items: flex-start;
    min-height: 22px; padding: 4px 7px 4px 24px; gap: 7px;
    border-radius: 5px;
    transition: background var(--t-fast) ease;
  }
  .sub-row:hover {
    background: var(--surface-2);
  }
  .sub-bar { width: 2px; height: 10px; border-radius: 1px; flex-shrink: 0; margin-top: 2px; }
  .sub-info { flex: 1; min-width: 0; }
  .sub-name-row { display: flex; align-items: center; gap: 4px; }
  .sub-name { font: 400 var(--fs-small)/1.2 var(--font-ui); color: var(--t3); flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .sub-cost { font: 400 var(--fs-small)/1.2 var(--font-ui); color: var(--t2); }
  .sub-tokens {
    display: flex; flex-wrap: wrap; gap: 2px 8px;
    font: 400 var(--fs-fine)/1 var(--font-ui); color: var(--t4);
    margin-top: 2px; font-variant-numeric: tabular-nums;
  }

  .proj-name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .sub-more {
    padding: 4px 7px 4px 24px;
    font: 400 var(--fs-fine)/1.2 var(--font-ui); color: var(--t4);
  }

  /* ── Change attribution ── */
  .ch-row {
    display: flex; gap: 16px; padding: 2px 9px 4px;
    font: 400 var(--fs-fine)/1 var(--font-ui); color: var(--t4);
  }
  .ch-scope { color: var(--t4); }
  .ch-plus { color: var(--ch-plus); }
  .ch-minus { color: var(--ch-minus); }

  /* ── Device rows ── */
  .device-row {
    display: flex; align-items: center;
    width: 100%; min-height: 28px; padding: 4px 7px 4px 24px; gap: 4px;
    border: none; background: none; border-radius: 6px; cursor: var(--cursor-action);
    font: inherit; color: inherit; text-align: left;
    transition: background var(--t-fast) ease;
  }
  .device-row:hover { background: var(--surface-2); }

  .device-color-bar { width: 2px; height: 14px; border-radius: 1px; flex-shrink: 0; }
  .device-info {
    flex: 1; min-width: 0;
    border: none; background: none; cursor: var(--cursor-action);
    font: inherit; color: inherit; text-align: left; padding: 0;
    -webkit-app-region: no-drag;
  }
  .device-name-row { display: flex; align-items: center; gap: 4px; }
  .device-name { font: 400 var(--fs-small)/1.2 var(--font-ui); color: var(--t2); flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .device-badge {
    font: 500 var(--fs-fine)/1 var(--font-ui); color: var(--t4);
    background: var(--surface-hover, rgba(128,128,128,0.1));
    padding: 1px 4px; border-radius: 3px; flex-shrink: 0;

  }
  .device-cost { font: 500 var(--fs-small)/1.2 var(--font-ui); color: var(--t1); flex-shrink: 0; font-variant-numeric: tabular-nums; }
  .device-more {
    display: block; width: 100%; padding: 4px 7px 4px 24px;
    border: none; background: none; cursor: var(--cursor-action);
    font: 400 var(--fs-fine)/1.2 var(--font-ui); color: var(--t3);
    text-align: left;
    transition: color var(--t-fast) ease;
    -webkit-app-region: no-drag;
  }
  .device-more:hover { color: var(--t2); }

  /* ── Model rows ── */
  .model-row {
    display: flex; align-items: center;
    min-height: 24px; padding: 6px 7px 6px 21px; gap: 7px;
    border-radius: 6px;
    transition: background var(--t-fast);
  }
  .model-row:hover { background: var(--surface-2); }
  .model-bar { width: 2.5px; height: 14px; border-radius: 1.5px; flex-shrink: 0; }
  .model-name {
    font: 400 var(--fs-label)/1.2 var(--font-ui);
    color: var(--t2); flex: 1; min-width: 0;
    overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
  }
  .model-cost { font: 500 var(--fs-label)/1.2 var(--font-ui); color: var(--t1); font-variant-numeric: tabular-nums; }
  .model-tokens {
    font: 400 var(--fs-small)/1.2 var(--font-ui);
    color: var(--t3); min-width: 32px; text-align: right;
    font-variant-numeric: tabular-nums;
  }
</style>
