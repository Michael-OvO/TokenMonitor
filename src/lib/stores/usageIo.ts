import type { Messages } from "../i18n/messages.js";
import { invoke } from "@tauri-apps/api/core";

// Mirrors src-tauri/src/commands/usage_io.rs (camelCase wire format).
export type ExportResult = {
  path: string;
  sourceCount: number;
  recordCount: number;
};

export type ImportSourceStats = {
  sourceKey: string;
  seen: number;
  newBuckets: number;
  deduped: number;
};

export type ImportResult = {
  sources: ImportSourceStats[];
  totalSeen: number;
  totalNew: number;
  totalDeduped: number;
  /** Malformed/oversized lines skipped while parsing a JSONL file (e.g. a torn
   * final append). 0 for a clean import or a single-document JSON snapshot. */
  skipped: number;
};

/**
 * Write the usage archive to a JSON file at the caller-chosen `path`.
 * `hiddenModels` (the UI's hidden-models setting) is forwarded so the export
 * excludes models hidden in the dashboard — export visibility == UI visibility.
 */
export async function exportUsageData(
  path: string,
  hiddenModels: string[] = [],
): Promise<ExportResult> {
  return invoke<ExportResult>("export_usage_data", { path, hiddenModels });
}

/**
 * Push the background auto-export config to the backend. `hiddenModels` is
 * included so the rolling mirror filters the same models the dashboard hides;
 * changing it forces a full rewrite backend-side.
 */
export async function setAutoExportConfig(
  enabled: boolean,
  folder: string | null,
  hiddenModels: string[] = [],
): Promise<void> {
  await invoke("set_auto_export_config", { enabled, folder, hiddenModels });
}

/**
 * Merge a previously exported JSON document into the archive (dedup on import).
 * `fileName` (the picked file's name) lets the backend attribute a
 * `TokenMonitor-Usage-<slug>.jsonl` peer file to the SAME device alias that
 * auto-sync would, so a manual import doesn't create a duplicate device.
 */
export async function importUsageData(
  json: string,
  fileName?: string,
): Promise<ImportResult> {
  return invoke<ImportResult>("import_usage_data", { json, fileName: fileName ?? null });
}

/** File name (without directory) of an export path, for compact UI display. */
export function exportFileName(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

export function formatExportSummary(r: ExportResult, t: Messages): string {
  if (r.recordCount === 0) return t.settings.exportNothing;
  return t.settings.exportSaved(r.recordCount, r.sourceCount, exportFileName(r.path));
}

export function formatImportSummary(r: ImportResult, t: Messages): string {
  if (r.totalSeen === 0) {
    return r.skipped > 0 ? t.settings.importNothingSkipped(r.skipped) : t.settings.importNothing;
  }
  const base = t.settings.importDone(r.totalSeen, r.totalNew, r.totalDeduped);
  return r.skipped > 0 ? `${base}${t.settings.importSkippedSuffix(r.skipped)}` : base;
}
