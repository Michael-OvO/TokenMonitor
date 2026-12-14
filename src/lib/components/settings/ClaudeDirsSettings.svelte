<script lang="ts">
  import CollapsibleRow from "./CollapsibleRow.svelte";
  import ProviderLogo from "../ProviderLogo.svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import { claudeDirKey, settings, updateSetting, type ClaudeExtraDir } from "../../stores/settings.js";
  import { tr } from "../../i18n/index.js";
  import { logger } from "../../utils/logger.js";

  // Claude Code config directories counted besides CLAUDE_CONFIG_DIR or the
  // defaults (#48): each a profile of its own in the Claude view.
  let expanded = $state(false);
  let dirs = $derived($settings.claudeExtraDirs);

  async function addDir() {
    let selected: string | string[] | null;
    try {
      selected = await open({ directory: true, multiple: false });
    } catch (error) {
      logger.warn("settings", `Claude directory picker failed: ${error}`);
      return;
    }
    if (typeof selected !== "string") return;
    const key = claudeDirKey(selected);
    if (dirs.some((dir) => claudeDirKey(dir.path) === key)) return;
    await updateSetting("claudeExtraDirs", [...dirs, { path: selected }]);
  }

  async function removeDir(path: string) {
    await updateSetting(
      "claudeExtraDirs",
      dirs.filter((dir) => dir.path !== path),
    );
  }

  async function renameDir(path: string, alias: string) {
    const next: ClaudeExtraDir[] = dirs.map((dir) =>
      dir.path === path ? { path, alias: alias.trim() || undefined } : dir,
    );
    await updateSetting("claudeExtraDirs", next);
  }
</script>

<CollapsibleRow label={$tr.settings.claudeDirs} open={expanded} onToggle={() => (expanded = !expanded)}>
  {#snippet icon()}<ProviderLogo kind="claude" size={13} class="cursor-icon" />{/snippet}
  {#snippet right()}
    {#if dirs.length > 0}<span class="count">{dirs.length}</span>{/if}
  {/snippet}
  <div class="dirs">
    <div class="hint">{$tr.settings.claudeDirsHint}</div>
    {#each dirs as dir (dir.path)}
      <div class="dir">
        <span class="dir-path" title={dir.path}>{dir.path}</span>
        <div class="dir-controls">
          <input
            class="dir-alias"
            type="text"
            maxlength="40"
            placeholder={$tr.settings.claudeDirAlias}
            aria-label={$tr.settings.claudeDirAliasAria(dir.path)}
            value={dir.alias ?? ""}
            onchange={(event) => renameDir(dir.path, event.currentTarget.value)}
          />
          <button
            type="button"
            class="btn btn-danger"
            aria-label={$tr.settings.claudeDirRemoveAria(dir.path)}
            onclick={() => removeDir(dir.path)}
          >
            {$tr.settings.claudeDirRemove}
          </button>
        </div>
      </div>
    {/each}
    <div class="dir-add">
      <button type="button" class="btn" onclick={addDir}>{$tr.settings.claudeDirAdd}</button>
    </div>
  </div>
</CollapsibleRow>

<style>
  .dirs {
    padding: 8px 10px;
  }
  .dirs .hint {
    margin-top: 0;
  }
  .dir {
    margin-top: 8px;
  }
  .dir-path {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font: 400 var(--fs-small)/1.35 var(--font-ui);
    color: var(--t2);
  }
  .dir-controls {
    display: flex;
    gap: 6px;
    margin-top: 4px;
  }
  .dir-alias {
    flex: 1 1 auto;
    min-width: 0;
    box-sizing: border-box;
    background: var(--surface-hover);
    border: 1px solid var(--border);
    border-radius: 5px;
    padding: 4px 7px;
    font: 400 var(--fs-label)/1 var(--font-ui);
    color: var(--t1);
    outline: none;
  }
  .dir-alias:focus {
    border-color: color-mix(in srgb, var(--accent, #6366f1) 55%, var(--border));
  }
  .dir-add {
    margin-top: 8px;
  }
</style>
