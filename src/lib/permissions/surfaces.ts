import type { Messages } from "../i18n/messages.js";
import type { Settings } from "../stores/settings.js";

export type PermissionSurfaceId =
  | "usage_logs"
  | "claude_statusline"
  | "claude_otel"
  | "login_item"
  | "ssh_config"
  | "announced_resets"
  | "codex_reset_watch"
  | "updates";

export type PermissionTone = "ok" | "warn" | "neutral";

export type PermissionRequestPolicy =
  | "after_first_run_disclosure"
  | "explicit_install"
  | "explicit_toggle"
  | "configured_only"
  | "never_requests_os_prompt";

export interface PermissionSurface {
  id: PermissionSurfaceId;
  title: string;
  status: string;
  tone: PermissionTone;
  why: string;
  requestPolicy: PermissionRequestPolicy;
  requestCopy: string;
  paths: string[];
}

export interface PermissionPlatform {
  macos: boolean;
}

type PermissionSettings = Pick<
  Settings,
  "hasSeenWelcome" | "rateLimitsEnabled" | "statuslineInstalled" | "claudeOtelEnabled" | "launchAtLogin" | "sshHosts"
  | "announcedResets"
  | "codexResetWatch"
>;

export function getPermissionSurfaces(
  settings: PermissionSettings,
  _platform: PermissionPlatform,
  t: Messages,
): PermissionSurface[] {
  const copy = t.permissions;
  const status = copy.status;
  const sshConfigured = settings.sshHosts.some((host) => host.enabled);
  return [
    {
      id: "usage_logs",
      ...copy.usageLogs,
      status: settings.hasSeenWelcome ? status.enabled : status.afterWelcome,
      tone: settings.hasSeenWelcome ? "ok" : "neutral",
      requestPolicy: "after_first_run_disclosure",
      paths: [
        "~/.claude/projects",
        "~/.config/claude/projects",
        "~/.codex/sessions",
        copy.paths.sessionIndex,
        copy.paths.sessionGit,
      ],
    },
    {
      id: "claude_statusline",
      ...copy.claudeStatusline,
      status: settings.statuslineInstalled
        ? status.installed
        : settings.rateLimitsEnabled
        ? status.pendingInstall
        : status.off,
      tone: settings.statuslineInstalled
        ? "ok"
        : settings.rateLimitsEnabled
        ? "warn"
        : "neutral",
      requestPolicy: "explicit_install",
      paths: [
        copy.paths.statuslineSettings,
        "<app-data>/statusline/events.jsonl",
      ],
    },
    {
      id: "claude_otel",
      ...copy.claudeOtel,
      status: settings.claudeOtelEnabled ? status.on : status.off,
      tone: settings.claudeOtelEnabled ? "ok" : "neutral",
      requestPolicy: "explicit_toggle",
      paths: [
        copy.paths.otelSettings,
        "<app-data>/claude-otel/*.jsonl",
      ],
    },
    {
      id: "login_item",
      ...copy.loginItem,
      status: settings.launchAtLogin ? status.enabled : status.off,
      tone: settings.launchAtLogin ? "ok" : "neutral",
      requestPolicy: "explicit_toggle",
      paths: [],
    },
    {
      id: "ssh_config",
      ...copy.sshConfig,
      status: sshConfigured ? status.configured : status.off,
      tone: sshConfigured ? "ok" : "neutral",
      requestPolicy: "configured_only",
      paths: ["~/.ssh/config", copy.paths.sshIncludes],
    },
    {
      id: "announced_resets",
      ...copy.announcedResets,
      status: settings.announcedResets ? status.enabled : status.off,
      tone: settings.announcedResets ? "ok" : "neutral",
      requestPolicy: "explicit_toggle",
      paths: [],
    },
    {
      id: "codex_reset_watch",
      ...copy.codexResetWatch,
      status: settings.codexResetWatch ? status.enabled : status.off,
      tone: settings.codexResetWatch ? "ok" : "neutral",
      requestPolicy: "explicit_toggle",
      paths: [],
    },
    {
      id: "updates",
      ...copy.updates,
      status: status.bannerOnly,
      tone: "ok",
      requestPolicy: "never_requests_os_prompt",
      paths: [],
    },
  ];
}

export function permissionSurfaceById(
  surfaces: PermissionSurface[],
  id: PermissionSurfaceId,
): PermissionSurface | undefined {
  return surfaces.find((surface) => surface.id === id);
}
