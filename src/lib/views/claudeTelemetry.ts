import type { ClaudeOtelSetupState, ClaudeOtelStatus } from "../types/index.js";
import { formatRelativeUnit, type Locale } from "../i18n/locale.js";

export type TelemetryTone = "ok" | "amber" | "warn" | "neutral";

/**
 * Shell lines that point Claude Code's OpenTelemetry export at TokenMonitor.
 * For scripts that isolate settings: runs started with
 * `--setting-sources ""` ignore the `env` block of Claude settings files, so
 * such a launcher must pass these variables itself.
 */
export function telemetryEnvSnippet(port: number): string {
  return [
    "export CLAUDE_CODE_ENABLE_TELEMETRY=1",
    "export OTEL_LOGS_EXPORTER=otlp",
    "export OTEL_EXPORTER_OTLP_PROTOCOL=http/json",
    `export OTEL_EXPORTER_OTLP_ENDPOINT=http://127.0.0.1:${port}`,
  ].join("\n");
}

function ago(iso: string, now: Date, loc: Locale): string {
  const seconds = Math.max(0, Math.round((now.getTime() - new Date(iso).getTime()) / 1000));
  if (seconds < 60) return loc === "zh" ? "刚刚" : "just now";
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return formatRelativeUnit(minutes, "minute", loc);
  const hours = Math.round(minutes / 60);
  if (hours < 48) return formatRelativeUnit(hours, "hour", loc);
  return formatRelativeUnit(Math.round(hours / 24), "day", loc);
}

export function telemetryStatusView(
  setup: ClaudeOtelSetupState | null,
  status: ClaudeOtelStatus | null,
  now: Date = new Date(),
  loc: Locale = "en",
): { label: string; tone: TelemetryTone } {
  if (!setup || !status) return { label: loc === "zh" ? "不可用" : "Unavailable", tone: "neutral" };
  if (!status.listening) return { label: loc === "zh" ? "端口被占用" : "Port busy", tone: "warn" };
  if (setup.state === "conflict") return { label: loc === "zh" ? "配置冲突" : "Conflict", tone: "amber" };
  if (setup.state === "off") return { label: loc === "zh" ? "已关闭" : "Off", tone: "neutral" };
  const onLabel = loc === "zh" ? "已开启" : "On";
  return {
    label: status.lastEventAt ? `${onLabel} · ${ago(status.lastEventAt, now, loc)}` : onLabel,
    tone: "ok",
  };
}

export function telemetryAction(
  setup: ClaudeOtelSetupState | null,
  loc: Locale = "en",
): string | null {
  if (setup?.state === "on") return loc === "zh" ? "关闭" : "Turn off";
  if (setup?.state === "off") return loc === "zh" ? "开启" : "Turn on";
  return null;
}

export function telemetryConflictMessage(
  setup: ClaudeOtelSetupState | null,
  loc: Locale = "en",
): string | null {
  if (setup?.state !== "conflict") return null;
  if (loc === "zh") {
    return `Claude 的 settings.json 中已将 ${setup.key} 设为 "${setup.value}"，TokenMonitor 未覆盖它。如需记录无头调用请先移除该项。`;
  }
  return `${setup.key} is set to "${setup.value}" in Claude's settings.json, so TokenMonitor left it alone. Remove it to record headless runs.`;
}
