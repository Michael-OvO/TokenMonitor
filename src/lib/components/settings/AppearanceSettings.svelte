<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import {
    applyGlass,
    applyTheme,
    settings,
    updateSetting,
    type Settings as SettingsType,
  } from "../../stores/settings.js";
  import { syncTrayConfig } from "../../tray/sync.js";
  import {
    setNativeGlassEffect,
    syncNativeWindowSurface,
    syncNativeWindowTheme,
  } from "../../window/appearance.js";
  import { isMacOS, isWindows } from "../../utils/platform.js";
  import { logger } from "../../utils/logger.js";
  import type { DisplayScaleSetting } from "../../window/sizing.js";
  import { applyLanguage, tr, type LanguageSetting } from "../../i18n/index.js";
  import SegmentedControl from "../SegmentedControl.svelte";
  import ToggleSwitch from "../ToggleSwitch.svelte";

  let displayScaleOptions = $derived<{ value: DisplayScaleSetting; label: string }[]>([
    { value: "auto", label: $tr.settings.displaySizeAuto },
    { value: "1", label: "100%" },
    { value: "1.15", label: "115%" },
    { value: "1.3", label: "130%" },
    { value: "1.5", label: "150%" },
  ]);

  let languageOptions = $derived<{ value: LanguageSetting; label: string }[]>([
    { value: "auto", label: $tr.settings.langAuto },
    { value: "zh-Hans", label: $tr.settings.langZhHans },
    { value: "en", label: $tr.settings.langEn },
  ]);

  function handleLanguage(val: string) {
    const language = val as LanguageSetting;
    updateSetting("language", language);
    // Rust names the tray menu and tells the float ball, neither of which
    // reads the settings store.
    const locale = applyLanguage(language);
    invoke("set_language", { locale }).catch((e) =>
      logger.warn("settings", `set_language failed: ${e}`),
    );
  }

  function handleDisplayScale(val: string) {
    logger.info("settings", `Display size: ${val}`);
    updateSetting("displayScale", val as DisplayScaleSetting);
  }

  let current = $derived($settings as SettingsType);

  function handleTheme(val: string) {
    logger.info("settings", `Theme applied: ${val}`);
    const theme = val as SettingsType["theme"];
    updateSetting("theme", theme);
    applyTheme(theme);
    void Promise.allSettled([
      syncNativeWindowTheme(theme),
      syncNativeWindowSurface(),
      syncTrayConfig(current.trayConfig, null),
    ]);
  }

  function handleCardDetails(checked: boolean) {
    updateSetting("showCardDetails", checked);
  }

  function handleShrinkImmediately(checked: boolean) {
    updateSetting("shrinkImmediately", checked);
  }

  async function handleGlassEffect(checked: boolean) {
    logger.info("settings", `Glass effect: ${checked}`);
    updateSetting("glassEffect", checked);
    applyGlass(checked);
    try {
      await setNativeGlassEffect(checked);
      await syncNativeWindowSurface();
    } catch (e) {
      console.error("Failed to toggle glass effect:", e);
    }
  }

  function handleBrandTheming(checked: boolean) {
    updateSetting("brandTheming", checked);
  }
</script>

<div class="group">
  <div class="group-label">
    <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
      <path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z"></path>
    </svg>
    {$tr.settings.appearance}
  </div>
  <div class="card">
    <div class="row border">
      <span class="label">{$tr.settings.language}</span>
      <SegmentedControl
        options={languageOptions}
        value={current.language}
        onChange={handleLanguage}
      />
    </div>
    <div class="row border">
      <span class="label">{$tr.settings.theme}</span>
      <SegmentedControl
        options={[
          { value: "light", label: $tr.settings.themeLight },
          { value: "dark", label: $tr.settings.themeDark },
          { value: "system", label: $tr.settings.themeSystem },
        ]}
        value={current.theme}
        onChange={handleTheme}
      />
    </div>
    <div class="row border">
      <span class="label">{$tr.settings.displaySize}</span>
      <SegmentedControl
        options={displayScaleOptions}
        value={current.displayScale}
        onChange={handleDisplayScale}
      />
    </div>
    {#if isWindows()}
    <div class="row border">
      <span class="label">{$tr.settings.shrinkImmediately}</span>
      <ToggleSwitch
        label={$tr.settings.shrinkImmediately}
        checked={current.shrinkImmediately}
        onChange={handleShrinkImmediately}
      />
    </div>
    {/if}
    <div class="row border">
      <span class="label">{$tr.settings.brandTheming}</span>
      <ToggleSwitch
        label={$tr.settings.brandTheming}
        checked={current.brandTheming}
        onChange={handleBrandTheming}
      />
    </div>
    <div class="row border">
      <span class="label">{$tr.settings.cardDetails}</span>
      <ToggleSwitch
        label={$tr.settings.cardDetails}
        checked={current.showCardDetails}
        onChange={handleCardDetails}
      />
    </div>
    {#if isMacOS() || isWindows()}
    <div class="row">
      <span class="label">{$tr.settings.glassEffect}</span>
      <ToggleSwitch
        label={$tr.settings.glassEffect}
        checked={current.glassEffect}
        onChange={handleGlassEffect}
      />
    </div>
    {/if}
  </div>
</div>

<style>
  .group {
    margin-bottom: 8px;
  }
  /* `.group-label` is defined globally in `src/app.css`. */
  .card {
    background: var(--surface-2);
    border-radius: 8px;
    overflow: hidden;
  }
  .row {
    padding: 7px 10px;
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 6px 10px;
    flex-wrap: wrap;
    min-width: 0;
  }
  .row.border {
    border-bottom: 1px solid var(--border-subtle);
  }
  .label {
    flex: 1 1 110px;
    min-width: 0;
    font: 400 var(--fs-label)/1 var(--font-ui);
    color: var(--t1);
  }
</style>
