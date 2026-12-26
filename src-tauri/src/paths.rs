//! Central registry of every filesystem path the app may read.
//!
//! Every non-test `fs::read_dir` / `fs::read_to_string` / `File::open` outside
//! the app's own data directory should resolve its path through one of the
//! functions here, so that the full set of touched locations stays visible and
//! auditable in one file. This helps reason about macOS TCC prompts, document
//! privacy behavior, and surface a "what does this app read?" view in the UI.
//!
//! Paths are not created or watched here — this is purely a lookup layer.

use std::env;
use std::path::PathBuf;

/// Describes one path (or set of paths) the app may read at runtime, along
/// with the reason and whether the user can override the location.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct AccessedPath {
    pub purpose: &'static str,
    pub path: PathBuf,
    pub env_override: Option<&'static str>,
}

fn home() -> Option<PathBuf> {
    dirs::home_dir()
}

fn config() -> Option<PathBuf> {
    dirs::config_dir()
}

/// Default Claude Code project-logs roots. May be overridden by
/// `$CLAUDE_CONFIG_DIR` (comma-separated list of directories). The env-var
/// branch is handled in `usage::integrations` to preserve existing caller
/// semantics; this function returns the *default* roots only.
pub fn claude_project_roots_default() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(cfg) = config() {
        roots.push(cfg.join("claude").join("projects"));
    }
    if let Some(h) = home() {
        roots.push(h.join(".claude").join("projects"));
    }
    roots
}

/// Default Codex session-logs root. May be overridden by `$CODEX_HOME`.
pub fn codex_sessions_default() -> Option<PathBuf> {
    home().map(|h| h.join(".codex").join("sessions"))
}

/// Codex's thread-name index, for session titles in the project breakdown.
/// Honors `$CODEX_HOME`.
pub fn codex_session_index_file() -> Option<PathBuf> {
    env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".codex")))
        .map(|dir| dir.join("session_index.jsonl"))
}

/// Default Kimi Code CLI session-log roots. The current CLI stores `wire.jsonl`
/// files under `~/.kimi-code/sessions`; the legacy `kimi-cli` used
/// `~/.kimi/sessions`. Both are returned so either install is picked up. May be
/// overridden by `$KIMI_DATA_DIR` (handled in `usage::integrations`).
pub fn kimi_sessions_defaults() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(h) = home() {
        roots.push(h.join(".kimi").join("sessions"));
        roots.push(h.join(".kimi-code").join("sessions"));
    }
    roots
}

/// Gemini CLI data home: `~/.gemini`, or `$GEMINI_CLI_HOME/.gemini` like the
/// CLI itself. Antigravity keeps its data under the same directory.
pub fn gemini_home() -> Option<PathBuf> {
    env::var_os("GEMINI_CLI_HOME")
        .filter(|raw| !raw.is_empty())
        .map(PathBuf::from)
        .or_else(home)
        .map(|h| h.join(".gemini"))
}

/// Gemini CLI chat logs: `tmp/<project>/chats/session-*.json[l]`.
pub fn gemini_sessions_default() -> Option<PathBuf> {
    gemini_home().map(|h| h.join("tmp"))
}

/// Gemini CLI OAuth token file, read to call the quota API.
pub fn gemini_oauth_creds_file() -> Option<PathBuf> {
    gemini_home().map(|h| h.join("oauth_creds.json"))
}

/// Antigravity conversation databases (`<uuid>.db`), for the standalone app,
/// the IDE flavor and the CLI (`agy`).
pub fn antigravity_conversation_defaults() -> Vec<PathBuf> {
    gemini_home()
        .map(|h| {
            vec![
                h.join("antigravity").join("conversations"),
                h.join("antigravity-ide").join("conversations"),
                h.join("antigravity-cli").join("conversations"),
            ]
        })
        .unwrap_or_default()
}

/// Where a running Antigravity writes `hub_*.json` (its local server's port
/// and CSRF token), read to ask it for the model quotas.
pub fn antigravity_daemon_dir() -> Option<PathBuf> {
    gemini_home().map(|h| h.join("antigravity").join("daemon"))
}

/// Kimi Code CLI credential file (`credentials/kimi-code.json` under the data
/// home), read to call the rate-limit usage API. Honors `$KIMI_DATA_DIR`
/// (comma-separated, matching the sessions-dir override): the first entry
/// whose credential file exists wins, so multi-entry overrides pointing at
/// several data homes still find their token. Falls back to the first entry
/// (for a sensible error message), then to `~/.kimi-code`.
pub fn kimi_credentials_file() -> Option<PathBuf> {
    if let Ok(raw) = env::var("KIMI_DATA_DIR") {
        let homes: Vec<PathBuf> = raw
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(PathBuf::from)
            .collect();
        if !homes.is_empty() {
            return homes
                .iter()
                .map(|home| home.join("credentials").join("kimi-code.json"))
                .find(|path| path.exists())
                .or_else(|| {
                    homes
                        .first()
                        .map(|home| home.join("credentials").join("kimi-code.json"))
                });
        }
    }
    home().map(|h| {
        h.join(".kimi-code")
            .join("credentials")
            .join("kimi-code.json")
    })
}

/// Default Cursor workspace storage root for local chat/session metadata.
pub fn cursor_workspace_storage_default() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        home().map(|h| {
            h.join("Library")
                .join("Application Support")
                .join("Cursor")
                .join("User")
                .join("workspaceStorage")
        })
    }

    #[cfg(target_os = "windows")]
    {
        env::var("APPDATA").ok().map(|appdata| {
            PathBuf::from(appdata)
                .join("Cursor")
                .join("User")
                .join("workspaceStorage")
        })
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        home().map(|h| {
            h.join(".config")
                .join("Cursor")
                .join("User")
                .join("workspaceStorage")
        })
    }
}

/// Default Cursor global state DB path.
pub fn cursor_global_state_vscdb_default() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        home().map(|h| {
            h.join("Library")
                .join("Application Support")
                .join("Cursor")
                .join("User")
                .join("globalStorage")
                .join("state.vscdb")
        })
    }

    #[cfg(target_os = "windows")]
    {
        env::var("APPDATA").ok().map(|appdata| {
            PathBuf::from(appdata)
                .join("Cursor")
                .join("User")
                .join("globalStorage")
                .join("state.vscdb")
        })
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        home().map(|h| {
            h.join(".config")
                .join("Cursor")
                .join("User")
                .join("globalStorage")
                .join("state.vscdb")
        })
    }
}

/// Default Cursor `Local State` path, which holds the DPAPI/Keychain-wrapped
/// `os_crypt.encrypted_key` used to decrypt the at-rest IDE access token.
pub fn cursor_local_state_default() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        home().map(|h| {
            h.join("Library")
                .join("Application Support")
                .join("Cursor")
                .join("Local State")
        })
    }

    #[cfg(target_os = "windows")]
    {
        env::var("APPDATA")
            .ok()
            .map(|appdata| PathBuf::from(appdata).join("Cursor").join("Local State"))
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        home().map(|h| h.join(".config").join("Cursor").join("Local State"))
    }
}

/// `~/.ssh/config` — read only when SSH remote devices are configured.
pub fn ssh_config() -> Option<PathBuf> {
    home().map(|h| h.join(".ssh").join("config"))
}

/// Path of `~/.claude/settings.json` — read and patched by the statusline
/// installer to point Claude Code at our script.
#[allow(dead_code)]
pub fn claude_settings_file() -> Option<PathBuf> {
    env::var("CLAUDE_CONFIG_DIR")
        .ok()
        .and_then(|raw| {
            raw.split(',')
                .map(str::trim)
                .find(|entry| !entry.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| home().map(|h| h.join(".claude")))
        .map(|p| p.join("settings.json"))
}

/// Claude credentials JSON (non-macOS fallback when Keychain isn't used).
#[cfg_attr(not(test), allow(dead_code))]
pub fn claude_credentials_file() -> Option<PathBuf> {
    env::var("CLAUDE_CONFIG_DIR")
        .ok()
        .and_then(|raw| {
            raw.split(',')
                .map(str::trim)
                .find(|entry| !entry.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| home().map(|h| h.join(".claude")))
        .map(|p| p.join(".credentials.json"))
}

/// Claude Code's global config (`~/.claude.json`, or `.claude.json` inside
/// `$CLAUDE_CONFIG_DIR`): read for the account's organization UUID and Claude
/// Code's cached usage response (`cachedUsageUtilization`).
pub fn claude_global_config_file() -> Option<PathBuf> {
    match env::var("CLAUDE_CONFIG_DIR") {
        Ok(raw) => raw
            .split(',')
            .map(str::trim)
            .find(|entry| !entry.is_empty())
            .map(|dir| PathBuf::from(dir).join(".claude.json")),
        Err(_) => home().map(|h| h.join(".claude.json")),
    }
}

/// Whether `dir` is `~/.claude`, which Claude Code uses without
/// `CLAUDE_CONFIG_DIR`.
pub fn is_claude_home(dir: &std::path::Path) -> bool {
    use crate::usage::integrations::claude_root_key;
    home().is_some_and(|h| claude_root_key(&h.join(".claude")) == claude_root_key(dir))
}

/// The global config of the config directory `dir`, one of the Claude
/// directories in Settings or `CLAUDE_CONFIG_DIR`: `.claude.json` inside it,
/// except for `~/.claude`, whose file sits beside it. Known only at run time,
/// so `accessed_paths` cannot list these.
pub fn claude_config_file_in(dir: &std::path::Path) -> PathBuf {
    match home() {
        Some(home) if is_claude_home(dir) => home.join(".claude.json"),
        _ => dir.join(".claude.json"),
    }
}

/// TokenMonitor's own ledger of Claude Code API requests received over the
/// local OpenTelemetry endpoint (`usage::claude_otel`). Lives in the app data
/// directory — Tauri resolves `app_data_dir()` to `dirs::data_dir()/<identifier>`
/// on every platform — and is read back as an extra Claude log root, so headless
/// `claude -p --no-session-persistence` calls, which write no session log, are
/// still priced.
pub fn claude_otel_ledger_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join(APP_IDENTIFIER).join("claude-otel"))
}

/// TokenMonitor's own store of parsed session logs (`usage::parse_store`):
/// the rows of every quiet Claude and Codex log, so a launch reads only the
/// logs written since instead of every log again.
pub fn parse_store_file() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join(APP_IDENTIFIER).join("parse-store.sqlite"))
}

/// Directory name, under the app data directory, of the fork update channels'
/// signing keys the user confirmed (`updater::channels`).
pub const UPDATER_CHANNEL_KEYS_DIR: &str = "channel-keys";

pub fn updater_channel_keys_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join(APP_IDENTIFIER).join(UPDATER_CHANNEL_KEYS_DIR))
}

/// Which OTel env keys TokenMonitor itself added to Claude's settings, so
/// turning capture off never removes a key the user had set before.
pub fn claude_otel_setup_file() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join(APP_IDENTIFIER).join("claude-otel-setup.json"))
}

/// Whether the user has seen the Codex reset forecast the tray dot is about
/// (`reset_dot`), so a restart does not turn it red again.
pub fn codex_reset_dot_file() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join(APP_IDENTIFIER).join("codex-reset-dot.json"))
}

/// Where the Claude desktop app keeps the copies of Claude Code it bundles
/// (`<version>/<build>/claude.app/Contents/MacOS/claude` on macOS). Used to
/// run `/usage`, `auth status` and `auth login` when no Claude CLI is
/// installed, so a desktop-only user can still sign Claude Code in.
pub fn claude_desktop_cli_root() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    let base = config();
    #[cfg(not(target_os = "linux"))]
    let base = dirs::data_dir();
    base.map(|d| d.join("Claude").join("claude-code"))
}

/// The Claude projects root of a config directory the user added in Settings
/// (Settings → Integrations → Claude directories): `<dir>/projects`, or `dir`
/// itself when it already is one. Only absolute paths, so nothing resolves
/// against the app's working directory. These roots are known only at run
/// time, so `accessed_paths` cannot list them.
pub fn claude_extra_project_root(dir: &str) -> Option<PathBuf> {
    let dir = PathBuf::from(dir.trim());
    if dir.as_os_str().is_empty() || !dir.is_absolute() {
        return None;
    }
    if dir.file_name().is_some_and(|name| name == "projects") {
        Some(dir)
    } else {
        Some(dir.join("projects"))
    }
}

/// Must match `identifier` in `tauri.conf.json` (checked by a test).
pub const APP_IDENTIFIER: &str = "com.tokenmonitor.app";

/// Enumerate every path the app *may* read, for audit and UI display.
#[cfg_attr(not(test), allow(dead_code))]
pub fn accessed_paths() -> Vec<AccessedPath> {
    let mut out = Vec::new();
    for p in claude_project_roots_default() {
        out.push(AccessedPath {
            purpose: "Claude Code session logs",
            path: p,
            env_override: Some("CLAUDE_CONFIG_DIR"),
        });
    }
    if let Some(p) = claude_global_config_file() {
        out.push(AccessedPath {
            purpose: "Claude Code's cached usage and organization id for rate limits",
            path: p,
            env_override: Some("CLAUDE_CONFIG_DIR"),
        });
    }
    if let Some(p) = claude_desktop_cli_root() {
        out.push(AccessedPath {
            purpose:
                "Claude Code bundled with the Claude desktop app, run when no CLI is installed",
            path: p,
            env_override: None,
        });
    }
    if let Some(p) = claude_otel_ledger_dir() {
        out.push(AccessedPath {
            purpose: "Claude Code API requests received over local OpenTelemetry",
            path: p,
            env_override: None,
        });
    }
    if let Some(p) = updater_channel_keys_dir() {
        out.push(AccessedPath {
            purpose: "Signing keys confirmed for fork update channels",
            path: p,
            env_override: None,
        });
    }
    if let Some(p) = parse_store_file() {
        out.push(AccessedPath {
            purpose: "Parsed Claude and Codex session logs kept between launches",
            path: p,
            env_override: None,
        });
    }
    if let Some(p) = codex_reset_dot_file() {
        out.push(AccessedPath {
            purpose: "Whether the Codex reset forecast behind the tray dot was seen",
            path: p,
            env_override: None,
        });
    }
    if let Some(p) = codex_sessions_default() {
        out.push(AccessedPath {
            purpose: "Codex CLI session logs",
            path: p,
            env_override: Some("CODEX_HOME"),
        });
    }
    if let Some(p) = codex_session_index_file() {
        out.push(AccessedPath {
            purpose: "Codex thread names for session titles",
            path: p,
            env_override: Some("CODEX_HOME"),
        });
    }
    // Not a fixed location: `stats::project` reads `.git` (and a worktree's
    // `gitdir`/`commondir`) above each session's working directory.
    for p in kimi_sessions_defaults() {
        out.push(AccessedPath {
            purpose: "Kimi Code CLI session logs",
            path: p,
            env_override: Some("KIMI_DATA_DIR"),
        });
    }
    if let Some(p) = kimi_credentials_file() {
        out.push(AccessedPath {
            purpose: "Kimi Code CLI credentials for rate-limit reads",
            path: p,
            env_override: Some("KIMI_DATA_DIR"),
        });
    }
    if let Some(p) = gemini_sessions_default() {
        out.push(AccessedPath {
            purpose: "Gemini CLI session logs",
            path: p,
            env_override: Some("GEMINI_CLI_HOME"),
        });
    }
    if let Some(p) = gemini_oauth_creds_file() {
        out.push(AccessedPath {
            purpose: "Gemini CLI credentials for quota reads",
            path: p,
            env_override: Some("GEMINI_CLI_HOME"),
        });
    }
    for p in antigravity_conversation_defaults() {
        out.push(AccessedPath {
            purpose: "Antigravity conversation databases",
            path: p,
            env_override: Some("GEMINI_CLI_HOME"),
        });
    }
    if let Some(p) = antigravity_daemon_dir() {
        out.push(AccessedPath {
            purpose: "Antigravity local server address for quota reads",
            path: p,
            env_override: Some("GEMINI_CLI_HOME"),
        });
    }
    if let Some(p) = cursor_workspace_storage_default() {
        out.push(AccessedPath {
            purpose: "Cursor IDE workspace session metadata",
            path: p,
            env_override: Some("CURSOR_USER_DIR"),
        });
    }
    if let Some(p) = cursor_global_state_vscdb_default() {
        out.push(AccessedPath {
            purpose: "Cursor IDE global auth/session state DB",
            path: p,
            env_override: Some("CURSOR_USER_DIR"),
        });
    }
    if let Some(p) = cursor_local_state_default() {
        out.push(AccessedPath {
            purpose: "Cursor IDE key store for decrypting the at-rest access token",
            path: p,
            env_override: Some("CURSOR_USER_DIR"),
        });
    }
    if let Some(p) = ssh_config() {
        out.push(AccessedPath {
            purpose: "SSH host discovery (only when remote devices configured)",
            path: p,
            env_override: None,
        });
    }
    if let Some(p) = claude_credentials_file() {
        out.push(AccessedPath {
            purpose: "Claude OAuth credentials for silent rate-limit reads",
            path: p,
            env_override: Some("CLAUDE_CONFIG_DIR"),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accessed_paths_includes_claude_and_codex_and_ssh() {
        let set: Vec<_> = accessed_paths().iter().map(|p| p.purpose).collect();
        assert!(set.iter().any(|p| p.contains("Claude Code")));
        assert!(set.iter().any(|p| p.contains("Codex")));
        assert!(set.iter().any(|p| p.contains("Cursor IDE")));
        assert!(set.iter().any(|p| p.contains("Kimi")));
        assert!(set.iter().any(|p| p.contains("SSH")));
        assert!(set.iter().any(|p| p.contains("OpenTelemetry")));
    }

    #[test]
    fn app_identifier_matches_tauri_conf() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], APP_IDENTIFIER);
    }

    #[test]
    fn claude_project_roots_default_is_deterministic() {
        // Same inputs → same paths across two calls (no hidden state).
        assert_eq!(
            claude_project_roots_default(),
            claude_project_roots_default()
        );
    }

    #[test]
    fn antigravity_app_ide_and_cli_are_read_and_listed() {
        let home = gemini_home().unwrap();
        let roots = crate::usage::integrations::UsageIntegrationId::Gemini.detect_roots();
        let listed: Vec<_> = accessed_paths().into_iter().map(|p| p.path).collect();
        for dir in ["antigravity", "antigravity-ide", "antigravity-cli"] {
            let path = home.join(dir).join("conversations");
            assert!(roots.contains(&path), "not read: {dir}");
            assert!(listed.contains(&path), "not listed: {dir}");
        }
    }
}
