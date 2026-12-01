import type { ClaudeOtelSetupState, ClaudeOtelStatus } from "../types/index.js";
import type { Messages } from "../i18n/messages.js";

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

function ago(iso: string, now: Date, t: Messages): string {
  const seconds = Math.max(0, Math.round((now.getTime() - new Date(iso).getTime()) / 1000));
  if (seconds < 60) return t.time.justNow;
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return t.time.minutesAgo(minutes);
  const hours = Math.round(minutes / 60);
  if (hours < 48) return t.time.hoursAgo(hours);
  return t.time.daysAgo(Math.round(hours / 24));
}

export function telemetryStatusView(
  setup: ClaudeOtelSetupState | null,
  status: ClaudeOtelStatus | null,
  t: Messages,
  now: Date = new Date(),
): { label: string; tone: TelemetryTone } {
  const s = t.settings;
  if (!setup || !status) return { label: s.otelUnavailable, tone: "neutral" };
  if (!status.listening) return { label: s.otelPortBusy, tone: "warn" };
  if (setup.state === "conflict") return { label: s.otelConflict, tone: "amber" };
  if (setup.state === "off") return { label: s.otelOff, tone: "neutral" };
  return {
    label: status.lastEventAt ? `${s.otelOn} · ${ago(status.lastEventAt, now, t)}` : s.otelOn,
    tone: "ok",
  };
}

export function telemetryAction(setup: ClaudeOtelSetupState | null, t: Messages): string | null {
  if (setup?.state === "on") return t.settings.otelTurnOff;
  if (setup?.state === "off") return t.settings.otelTurnOn;
  return null;
}

export function telemetryConflictMessage(
  setup: ClaudeOtelSetupState | null,
  t: Messages,
): string | null {
  if (setup?.state !== "conflict") return null;
  return t.settings.otelConflictMessage(setup.key, setup.value);
}
