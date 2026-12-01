import { describe, expect, it } from "vitest";
import type { ClaudeOtelStatus } from "../types/index.js";
import { getMessages } from "../i18n/index.js";
import { telemetryAction, telemetryConflictMessage, telemetryEnvSnippet, telemetryStatusView } from "./claudeTelemetry.js";

const EN = getMessages("en");
const ZH = getMessages("zh-Hans");

const status = (over: Partial<ClaudeOtelStatus> = {}): ClaudeOtelStatus => ({
  port: 53218,
  listening: true,
  bindError: null,
  eventsReceived: 0,
  lastEventAt: null,
  ledgerDir: "/tmp/claude-otel",
  ...over,
});

describe("telemetryEnvSnippet", () => {
  it("exports the OTLP/HTTP JSON settings for the given port", () => {
    const lines = telemetryEnvSnippet(53218).split("\n");
    expect(lines).toEqual([
      "export CLAUDE_CODE_ENABLE_TELEMETRY=1",
      "export OTEL_LOGS_EXPORTER=otlp",
      "export OTEL_EXPORTER_OTLP_PROTOCOL=http/json",
      "export OTEL_EXPORTER_OTLP_ENDPOINT=http://127.0.0.1:53218",
    ]);
  });
});

describe("telemetryStatusView", () => {
  const now = new Date("2026-11-14T08:00:00Z");
  const on = { state: "on" } as const;
  const off = { state: "off" } as const;

  it("handles missing data, a busy port, conflicts and off", () => {
    expect(telemetryStatusView(null, status(), EN, now)).toEqual({ label: "Unavailable", tone: "neutral" });
    expect(telemetryStatusView(on, status({ listening: false, bindError: "in use" }), EN, now)).toEqual({ label: "Port busy", tone: "warn" });
    expect(telemetryStatusView({ state: "conflict", key: "K", value: "V" }, status(), EN, now)).toEqual({ label: "Conflict", tone: "amber" });
    expect(telemetryStatusView(off, status(), EN, now)).toEqual({ label: "Off", tone: "neutral" });
  });

  it("shows the newest request when on", () => {
    expect(telemetryStatusView(on, status(), EN, now)).toEqual({ label: "On", tone: "ok" });
    expect(telemetryStatusView(on, status({ lastEventAt: "2026-11-14T07:55:00Z" }), EN, now).label).toBe("On · 5m ago");
  });
});

describe("telemetryAction / telemetryConflictMessage", () => {
  it("offers the opposite action and explains conflicts", () => {
    expect(telemetryAction({ state: "on" }, EN)).toBe("Turn off");
    expect(telemetryAction({ state: "off" }, EN)).toBe("Turn on");
    expect(telemetryAction({ state: "conflict", key: "K", value: "V" }, EN)).toBeNull();
    expect(telemetryAction(null, EN)).toBeNull();
    expect(telemetryConflictMessage({ state: "conflict", key: "OTEL_LOGS_EXPORTER", value: "none" }, EN)).toBe(
      "OTEL_LOGS_EXPORTER is set to \"none\" in Claude's settings.json, so TokenMonitor left it alone. Remove it to record headless runs.",
    );
    expect(telemetryConflictMessage({ state: "on" }, EN)).toBeNull();
  });

  it("localizes status, actions, and conflict messages for zh-Hans", () => {
    const now = new Date("2026-11-14T08:00:00Z");
    expect(telemetryStatusView(null, status(), ZH, now)).toEqual({ label: "不可用", tone: "neutral" });
    expect(telemetryStatusView({ state: "off" }, status(), ZH, now)).toEqual({ label: "已关闭", tone: "neutral" });
    expect(telemetryStatusView({ state: "on" }, status({ lastEventAt: "2026-11-14T07:55:00Z" }), ZH, now)).toEqual({
      label: "已开启 · 5分钟前",
      tone: "ok",
    });
    expect(telemetryAction({ state: "on" }, ZH)).toBe("关闭记录");
    expect(telemetryAction({ state: "off" }, ZH)).toBe("开启记录");
    expect(telemetryConflictMessage({ state: "conflict", key: "K", value: "V" }, ZH)).toContain("settings.json");
  });
});
