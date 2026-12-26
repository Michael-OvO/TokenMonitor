//! Claude rate limits via Claude Code's own `/usage` slash command.
//!
//! Mirrors the Codex app-server approach: instead of calling Anthropic's API
//! ourselves with a borrowed OAuth token, we spawn the vendor CLI and let it
//! answer. Claude Code owns the credentials, the token refresh, and any
//! rate-limit retry — we only parse the two lines it prints.
//!
//! `claude -p "/usage"` runs with `num_turns: 0` and `total_cost_usd: 0` — it
//! is a local slash command, not an inference call.

use crate::models::{ProviderRateLimits, RateLimitWindow};
use chrono::{DateTime, Datelike, Local, TimeZone};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;
use tokio::process::Command as TokioCommand;
use tokio::time::timeout;

use super::{claude::claude_window_label, RateLimitFetchError};

/// The resolved CLI, looked up again once it no longer exists (the desktop
/// app replaces its bundled copy on update).
static CACHED_CLAUDE_CLI_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

const CLAUDE_CLI_PATH_ENV: &str = "CLAUDE_CLI_PATH";
const CLAUDE_USAGE_TIMEOUT_SECONDS: u64 = 30;

/// Fixed session id for CLIs too old for `--no-session-persistence`, so their
/// probes reuse one transcript instead of littering `~/.claude/projects` with
/// an empty session per poll. Claude Code rejects `--session-id` once the
/// session exists, so that form only runs when `--resume` finds nothing.
const USAGE_SESSION_ID: &str = "7c9e6a1d-4b3f-4a2e-8d51-746f6b656e6d";

/// The ways `/usage` can be asked, preferred first. The stateless forms write
/// no transcript (a resumed one grew ~4 KB per probe, and each write counted
/// as a log change that invalidated every cached view), and `--safe-mode`
/// also skips the user's hooks, plugins and MCP servers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProbeForm {
    SafeStateless = 0,
    Stateless = 1,
    Resume = 2,
    CreateSession = 3,
}

impl ProbeForm {
    fn from_u8(raw: u8) -> Self {
        match raw {
            1 => Self::Stateless,
            2 => Self::Resume,
            3 => Self::CreateSession,
            _ => Self::SafeStateless,
        }
    }

    fn args(self) -> &'static [&'static str] {
        match self {
            Self::SafeStateless => &["--no-session-persistence", "--safe-mode"],
            Self::Stateless => &["--no-session-persistence"],
            Self::Resume => &["--resume", USAGE_SESSION_ID],
            Self::CreateSession => &["--session-id", USAGE_SESSION_ID],
        }
    }

    /// The form to try after this one printed no rows. `failed` is a rejected
    /// flag or a failing exit. A CLI that ran the probe and printed no rows
    /// (signed out, or an API-key login with no plan) is not asked again:
    /// each spawn costs about 0.3 s of CPU. The legacy session forms are only
    /// reached when the CLI rejects the stateless flags.
    fn next(self, unknown_option: bool, failed: bool) -> Option<Self> {
        match self {
            Self::SafeStateless if unknown_option || failed => Some(Self::Stateless),
            Self::Stateless if unknown_option => Some(Self::Resume),
            Self::Resume => Some(Self::CreateSession),
            _ => None,
        }
    }
}

/// The form that last produced rows, learned once per process so the probe
/// does not re-detect flag support every cycle.
static PROBE_FORM: AtomicU8 = AtomicU8::new(ProbeForm::SafeStateless as u8);

// ── CLI path resolution ──

fn common_claude_cli_paths() -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Some(home) = dirs::home_dir() {
        #[cfg(target_os = "windows")]
        {
            candidates.push(home.join(".local").join("bin").join("claude.exe"));
            if let Ok(appdata) = std::env::var("APPDATA") {
                let appdata = PathBuf::from(appdata);
                candidates.push(appdata.join("npm").join("claude.cmd"));
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            candidates.push(home.join(".local").join("bin").join("claude"));
            candidates.push(home.join(".claude").join("local").join("claude"));
            candidates.push(PathBuf::from("/opt/homebrew/bin/claude"));
            candidates.push(PathBuf::from("/usr/local/bin/claude"));
        }
    }

    candidates
}

pub(crate) fn resolve_claude_cli_path() -> Result<PathBuf, String> {
    let mut cached = CACHED_CLAUDE_CLI_PATH
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(path) = cached.as_ref().filter(|p| p.is_file()) {
        return Ok(path.clone());
    }
    let path = resolve_claude_cli_path_uncached()?;
    *cached = Some(path.clone());
    Ok(path)
}

fn resolve_claude_cli_path_uncached() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os(CLAUDE_CLI_PATH_ENV).map(PathBuf::from) {
        if path.is_file() {
            return Ok(path);
        }
    }

    if let Some(path) = super::command_in_path("claude") {
        return Ok(path);
    }

    common_claude_cli_paths()
        .into_iter()
        .find(|candidate| candidate.is_file())
        .or_else(|| crate::paths::claude_desktop_cli_root().and_then(|r| desktop_bundled_cli(&r)))
        .ok_or_else(|| "Claude CLI was not found on this system".to_string())
}

/// Whether the resolved CLI is the desktop app's bundled copy.
pub(crate) fn cli_is_desktop_bundled(path: &std::path::Path) -> bool {
    crate::paths::claude_desktop_cli_root().is_some_and(|root| path.starts_with(root))
}

/// The newest Claude Code the desktop app bundles under `root`
/// (`<version>/<build>/…/claude`).
fn desktop_bundled_cli(root: &std::path::Path) -> Option<PathBuf> {
    let mut versions: Vec<(Vec<u64>, PathBuf)> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let parts: Option<Vec<u64>> = name.split('.').map(|p| p.parse().ok()).collect();
            Some((parts?, entry.path()))
        })
        .collect();
    versions.sort_by(|a, b| b.0.cmp(&a.0));
    versions.into_iter().find_map(|(_, dir)| {
        std::fs::read_dir(dir).ok()?.flatten().find_map(|build| {
            let build = build.path();
            [
                build
                    .join("claude.app")
                    .join("Contents")
                    .join("MacOS")
                    .join("claude"),
                build.join("claude.exe"),
                build.join("claude"),
            ]
            .into_iter()
            .find(|candidate| candidate.is_file())
        })
    })
}

const AUTH_STATUS_TIMEOUT_SECONDS: u64 = 15;
/// Long enough to sign in in the browser, short enough that an abandoned
/// sign-in does not hold the button forever.
const AUTH_LOGIN_TIMEOUT_SECONDS: u64 = 600;
static SIGN_IN_RUNNING: AtomicBool = AtomicBool::new(false);

/// A Claude Code child: no stdin, killed with its future, run from home (so
/// any transcript lands in the same project directory however TokenMonitor
/// was started), and windowless on Windows.
fn claude_command(cli: &PathBuf) -> TokioCommand {
    let mut command = TokioCommand::new(cli);
    command.kill_on_drop(true);
    command.stdin(std::process::Stdio::null());
    if let Some(home) = dirs::home_dir() {
        command.current_dir(home);
    }
    #[cfg(target_os = "windows")]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command
}

/// `loggedIn` from `claude auth status --json`.
fn parse_auth_status(stdout: &str) -> Option<bool> {
    let value: serde_json::Value = serde_json::from_str(stdout.trim()).ok()?;
    value.get("loggedIn")?.as_bool()
}

/// Whether Claude Code's own sign-in (the CLI's, not the desktop app's) is
/// in place; `None` when that cannot be told (no CLI, or an older CLI
/// without `auth status`).
pub(crate) async fn claude_code_signed_in() -> Option<bool> {
    let cli = resolve_claude_cli_path().ok()?;
    let mut command = claude_command(&cli);
    command.args(["auth", "status", "--json"]);
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::null());
    let output = timeout(
        std::time::Duration::from_secs(AUTH_STATUS_TIMEOUT_SECONDS),
        command.output(),
    )
    .await
    .ok()?
    .ok()?;
    parse_auth_status(&String::from_utf8_lossy(&output.stdout))
}

/// Run Claude Code's own sign-in (`claude auth login`), which opens the
/// browser and stores the CLI's credentials where Claude Code keeps them. One
/// at a time; returns once it ends.
pub(crate) async fn sign_in_claude_code() -> Result<(), String> {
    if SIGN_IN_RUNNING.swap(true, Ordering::SeqCst) {
        return Err("A sign-in is already open in your browser".to_string());
    }
    struct Release;
    impl Drop for Release {
        fn drop(&mut self) {
            SIGN_IN_RUNNING.store(false, Ordering::SeqCst);
        }
    }
    let _release = Release;
    let cli = resolve_claude_cli_path()?;
    let mut command = claude_command(&cli);
    command.args(["auth", "login"]);
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::piped());
    let output = timeout(
        std::time::Duration::from_secs(AUTH_LOGIN_TIMEOUT_SECONDS),
        command.output(),
    )
    .await
    .map_err(|_| "Sign-in timed out".to_string())?
    .map_err(|e| format!("Failed to run Claude Code: {e}"))?;
    // A clean exit is a completed sign-in; only a failed one is worth a
    // second process to tell an abandoned sign-in from an odd exit code.
    if output.status.success() || claude_code_signed_in().await == Some(true) {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = stderr
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("");
    Err(if detail.is_empty() {
        "Sign-in did not complete".to_string()
    } else {
        format!("Sign-in did not complete: {}", detail.trim())
    })
}

// ── Output parsing ──

/// Map a `/usage` row label onto a Claude window id. Rows that are neither a
/// session nor a weekly pool are dropped rather than guessed.
///
/// The per-model suffix is derived from the parenthetical rather than matched
/// against a fixed list: `Current week (Opus)` → `seven_day_opus`, so a newly
/// launched model gets its own bar without a TokenMonitor release. Hard-coding
/// the known models is what made `Current week (Fable)` collapse onto the plain
/// `seven_day` id and collide with the all-models row.
fn window_id_for_label(label: &str) -> Option<String> {
    let label = label.to_ascii_lowercase();
    if label.contains("session") {
        return Some("five_hour".to_string());
    }
    if !label.contains("week") {
        return None;
    }

    let qualifier = label
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(qualifier, _)| qualifier.trim())
        .unwrap_or_default();
    // "all models" is the aggregate pool, which the API calls plain `seven_day`.
    if qualifier.is_empty() || qualifier == "all models" {
        return Some("seven_day".to_string());
    }
    Some(format!("seven_day_{}", snake_case(qualifier)))
}

/// Lowercase a `/usage` qualifier into the API's field-name style, so CLI ids
/// match the ones the OAuth payload uses (`OAuth apps` → `oauth_apps`).
fn snake_case(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

fn month_from_abbrev(raw: &str) -> Option<u32> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let lower = raw.to_ascii_lowercase();
    MONTHS
        .iter()
        .position(|m| lower.starts_with(m))
        .map(|idx| idx as u32 + 1)
}

/// Parse `11:59pm` / `12am` into (hour24, minute).
fn parse_clock(raw: &str) -> Option<(u32, u32)> {
    let raw = raw.trim().to_ascii_lowercase();
    let (time, pm) = if let Some(rest) = raw.strip_suffix("pm") {
        (rest, true)
    } else {
        (raw.strip_suffix("am")?, false)
    };

    let (hour, minute) = match time.split_once(':') {
        Some((h, m)) => (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?),
        None => (time.parse::<u32>().ok()?, 0),
    };
    if hour > 12 || minute > 59 {
        return None;
    }

    // 12am is midnight, 12pm is noon; everything else shifts by 12 for pm.
    let hour24 = match (hour, pm) {
        (12, false) => 0,
        (12, true) => 12,
        (h, true) => h + 12,
        (h, false) => h,
    };
    Some((hour24, minute))
}

/// Parse `Aug 9 at 2:20am (America/New_York)` into an absolute timestamp.
///
/// Claude Code used to separate the date and the clock with `, ` and now uses
/// ` at `. Both are accepted so the parser keeps working against whichever
/// wording the installed CLI emits.
///
/// ponytail: the IANA zone in parentheses is ignored and the machine's local
/// zone is used instead — resolving it properly would mean pulling in
/// `chrono-tz` for one field. Correct whenever the account timezone matches the
/// machine, which is the normal case; a mismatch skews `resets_at` by the zone
/// offset. Add `chrono-tz` if that ever matters.
fn parse_reset_time(raw: &str, now: DateTime<Local>) -> Option<DateTime<Local>> {
    let raw = raw.split(" (").next()?.trim();
    let (date_part, clock_part) = raw.split_once(" at ").or_else(|| raw.split_once(", "))?;

    let mut date_tokens = date_part.split_whitespace();
    let month = month_from_abbrev(date_tokens.next()?)?;
    let day: u32 = date_tokens.next()?.trim_end_matches(',').parse().ok()?;
    let (hour, minute) = parse_clock(clock_part)?;

    // `/usage` prints no year. Resets are always ahead of now, so assume the
    // current year and roll forward when that lands in the past (Dec → Jan).
    let candidate = Local
        .with_ymd_and_hms(now.year(), month, day, hour, minute, 0)
        .single()?;
    if candidate < now - chrono::Duration::days(1) {
        return Local
            .with_ymd_and_hms(now.year() + 1, month, day, hour, minute, 0)
            .single();
    }
    Some(candidate)
}

/// Extract rate-limit windows from `/usage` stdout.
///
/// Target rows look like:
/// ```text
/// Current session: 28% used · resets Aug 5, 11:59pm (America/New_York)
/// Current week (all models): 17% used · resets Aug 10, 11:59pm (America/New_York)
/// ```
/// Everything else in the output (cost summary, usage-behavior tips) is
/// ignored. Rows without a `resets` clause still produce a window with a null
/// reset time rather than being dropped.
pub(super) fn parse_usage_output(output: &str, now: DateTime<Local>) -> Vec<RateLimitWindow> {
    let mut windows = Vec::new();

    for line in output.lines() {
        let line = line.trim();
        // The label separator is ": "; the colon inside "11:59pm" has no
        // trailing space, so this split can't land on the clock.
        let Some((label, rest)) = line.split_once(": ") else {
            continue;
        };
        let Some((percent_raw, after_percent)) = rest.split_once('%') else {
            continue;
        };
        if !after_percent.trim_start().starts_with("used") {
            continue;
        }
        let Ok(utilization) = percent_raw.trim().parse::<f64>() else {
            continue;
        };
        let Some(window_id) = window_id_for_label(label) else {
            continue;
        };

        let resets_at = after_percent
            .split_once("resets ")
            .and_then(|(_, raw)| parse_reset_time(raw, now))
            .map(|dt| dt.to_rfc3339());

        windows.push(RateLimitWindow::new(
            window_id.clone(),
            claude_window_label(&window_id),
            utilization,
            resets_at,
        ));
    }

    windows
}

// ── Probe ──

/// Whose limits a probe asks for: the config directory Claude Code runs on.
#[derive(Clone, Copy, Debug)]
pub(super) enum ProbeDir<'a> {
    /// The one TokenMonitor's own environment names, as every other call.
    Main,
    /// `~/.claude`, whatever that environment says. Without the variable
    /// rather than named in it: Claude Code would then look for `.claude.json`
    /// inside the directory instead of beside it.
    Home,
    Dir(&'a std::path::Path),
}

/// The sign-in an environment can carry (the desktop app's children have it).
/// It wins over a directory's own login, so a probe would read that account's
/// meters, and Claude Code would write it into the directory's `.claude.json`.
const SIGN_IN_ENV: [&str; 6] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_ACCOUNT_UUID",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_ORGANIZATION_UUID",
    "CLAUDE_CODE_USER_EMAIL",
];

impl ProbeDir<'_> {
    fn apply(self, command: &mut TokioCommand) {
        if !matches!(self, Self::Main) {
            for name in SIGN_IN_ENV {
                command.env_remove(name);
            }
        }
        match self {
            Self::Main => {}
            Self::Home => {
                command.env_remove("CLAUDE_CONFIG_DIR");
            }
            Self::Dir(dir) => {
                command.env("CLAUDE_CONFIG_DIR", dir);
            }
        }
    }
}

/// Run one probe and return its parsed rows, whether the CLI rejected a flag
/// (`Error: unknown option '--safe-mode'`), and whether it exited with a
/// failure.
async fn run_usage_command(
    cli: &PathBuf,
    form: ProbeForm,
    dir: ProbeDir<'_>,
) -> Result<(Vec<RateLimitWindow>, bool, bool), RateLimitFetchError> {
    let mut command = claude_command(cli);
    dir.apply(&mut command);
    command.arg("-p").arg("/usage").args(form.args());
    command.stdout(std::process::Stdio::piped());
    // Captured, not discarded: a bad session id or a logged-out CLI only
    // explains itself on stderr, and swallowing it turns every failure into
    // an indistinguishable "no recognizable rows".
    command.stderr(std::process::Stdio::piped());

    let output = timeout(
        std::time::Duration::from_secs(CLAUDE_USAGE_TIMEOUT_SECONDS),
        command.output(),
    )
    .await
    .map_err(|_| RateLimitFetchError::message("Claude CLI /usage probe timed out"))?
    .map_err(|e| RateLimitFetchError::message(format!("Failed to run Claude CLI: {e}")))?;

    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.is_empty() {
        tracing::debug!(?form, stderr = %stderr.trim(), "Claude CLI /usage stderr");
    }
    let unknown_option = stderr.to_ascii_lowercase().contains("unknown option");

    Ok((
        parse_usage_output(&String::from_utf8_lossy(&output.stdout), Local::now()),
        unknown_option,
        !output.status.success(),
    ))
}

pub(super) async fn fetch_claude_rate_limits_via_cli(
    dir: ProbeDir<'_>,
) -> Result<ProviderRateLimits, RateLimitFetchError> {
    let cli = resolve_claude_cli_path().map_err(RateLimitFetchError::message)?;

    let mut form = ProbeForm::from_u8(PROBE_FORM.load(Ordering::Relaxed));
    let windows = loop {
        let (windows, unknown_option, failed) = run_usage_command(&cli, form, dir).await?;
        if !windows.is_empty() {
            // A fresh session only exists once; the next probe resumes it.
            let learned = match form {
                ProbeForm::CreateSession => ProbeForm::Resume,
                other => other,
            };
            PROBE_FORM.store(learned as u8, Ordering::Relaxed);
            break windows;
        }
        match form.next(unknown_option, failed) {
            Some(next) => form = next,
            None => break windows,
        }
    };

    if windows.is_empty() {
        return Err(RateLimitFetchError::message(
            "Claude CLI /usage returned no recognizable rate-limit rows",
        ));
    }

    Ok(ProviderRateLimits {
        provider: "claude".to_string(),
        plan_tier: None,
        windows,
        extra_usage: None,
        credits: None,
        stale: false,
        error: None,
        retry_after_seconds: None,
        cooldown_until: None,
        fetched_at: Local::now().to_rfc3339(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 8, 5, 23, 30, 0)
            .single()
            .unwrap()
    }

    /// Verbatim `claude -p "/usage"` output, captured 2026-08-08. Keep it a
    /// real capture: the reset times silently became `None` for weeks because
    /// this sample still carried the older `Aug 5, 11:59pm` wording that the
    /// CLI had already stopped emitting.
    const SAMPLE: &str = "\
You are currently using your subscription to power your Claude Code usage

Current session: 2% used · resets Aug 9 at 2:20am (America/New_York)
Current week (all models): 55% used · resets Aug 11 at 12am (America/New_York)
Current week (Fable): 67% used · resets Aug 10 at 11:59pm (America/New_York)

What's contributing to your limits usage?
Last 24h · 827 requests · 8 sessions
  90% of your usage came from subagent-heavy sessions
";

    #[test]
    fn a_probe_runs_on_the_directory_asked_for_and_its_own_login() {
        let env = |dir: ProbeDir| -> std::collections::HashMap<String, Option<String>> {
            let mut command = TokioCommand::new("claude");
            dir.apply(&mut command);
            let text = |value: &std::ffi::OsStr| value.to_string_lossy().into_owned();
            let set = command.as_std().get_envs();
            set.map(|(key, value)| (text(key), value.map(text)))
                .collect()
        };
        assert!(
            env(ProbeDir::Main).is_empty(),
            "the main probe is as before"
        );

        let work = env(ProbeDir::Dir(std::path::Path::new("/accounts/work")));
        assert_eq!(work["CLAUDE_CONFIG_DIR"].as_deref(), Some("/accounts/work"));
        let home = env(ProbeDir::Home);
        assert_eq!(home["CLAUDE_CONFIG_DIR"], None);
        for name in SIGN_IN_ENV {
            assert_eq!((&work[name], &home[name]), (&None, &None), "{name}");
        }
    }

    #[test]
    fn parses_every_usage_row_with_its_reset_time() {
        let windows = parse_usage_output(SAMPLE, now());

        assert_eq!(windows.len(), 3, "tip lines must not become windows");
        assert_eq!(windows[0].window_id, "five_hour");
        assert_eq!(windows[0].label, "Session (5hr)");
        assert_eq!(windows[0].utilization, 2.0);
        assert!(windows[0]
            .resets_at
            .as_ref()
            .unwrap()
            .starts_with("2026-08-09T02:20:00"));

        assert_eq!(windows[1].window_id, "seven_day");
        assert_eq!(windows[1].utilization, 55.0);
        assert!(windows[1]
            .resets_at
            .as_ref()
            .unwrap()
            .starts_with("2026-08-11T00:00:00"));

        assert_eq!(windows[2].window_id, "seven_day_fable");
        assert_eq!(windows[2].label, "Weekly Fable");
        assert!(windows[2]
            .resets_at
            .as_ref()
            .unwrap()
            .starts_with("2026-08-10T23:59:00"));
    }

    #[test]
    fn every_row_carries_a_reset_time() {
        for window in parse_usage_output(SAMPLE, now()) {
            assert!(
                window.resets_at.is_some(),
                "{} lost its reset time — has the /usage wording changed again?",
                window.window_id
            );
        }
    }

    #[test]
    fn each_weekly_pool_gets_a_distinct_id() {
        let windows = parse_usage_output(SAMPLE, now());
        let ids: std::collections::HashSet<_> =
            windows.iter().map(|w| w.window_id.as_str()).collect();
        assert_eq!(ids.len(), windows.len(), "window ids collided: {ids:?}");
    }

    /// The pre-2026-08 wording. Users on an older Claude Code still emit it.
    #[test]
    fn parses_the_legacy_comma_separated_reset_time() {
        let windows = parse_usage_output(
            "Current session: 28% used · resets Aug 5, 11:59pm (America/New_York)",
            now(),
        );
        assert_eq!(windows.len(), 1);
        assert!(windows[0]
            .resets_at
            .as_ref()
            .unwrap()
            .starts_with("2026-08-05T23:59:00"));
    }

    #[test]
    fn parses_midnight_without_minutes() {
        let windows = parse_usage_output(
            "Current session: 22% used · resets Aug 6 at 12am (America/New_York)",
            now(),
        );
        assert_eq!(windows.len(), 1);
        assert!(windows[0]
            .resets_at
            .as_ref()
            .unwrap()
            .starts_with("2026-08-06T00:00:00"));
    }

    #[test]
    fn maps_per_model_weekly_pools() {
        for (qualifier, expected) in [
            ("Opus", "seven_day_opus"),
            ("Sonnet", "seven_day_sonnet"),
            ("Fable", "seven_day_fable"),
            // Not a model we ship a label for — the id is still derived, so
            // the pool surfaces instead of colliding with `seven_day`.
            ("OAuth apps", "seven_day_oauth_apps"),
        ] {
            let windows = parse_usage_output(
                &format!(
                    "Current week ({qualifier}): 9% used · resets Aug 10 at 11:59pm (America/New_York)"
                ),
                now(),
            );
            assert_eq!(windows.len(), 1, "{qualifier} row was dropped");
            assert_eq!(windows[0].window_id, expected);
        }
    }

    #[test]
    fn rolls_the_year_forward_across_new_year() {
        let december = Local
            .with_ymd_and_hms(2026, 12, 31, 23, 0, 0)
            .single()
            .unwrap();
        let windows = parse_usage_output(
            "Current session: 5% used · resets Jan 1 at 12am (America/New_York)",
            december,
        );
        assert!(windows[0]
            .resets_at
            .as_ref()
            .unwrap()
            .starts_with("2027-01-01T00:00:00"));
    }

    #[test]
    fn probe_falls_back_to_a_session_only_when_the_cli_rejects_the_flags() {
        use ProbeForm::*;
        // A signed-out CLI runs the probe and prints no rows: one spawn, and
        // no transcript.
        assert_eq!(SafeStateless.next(false, false), None);
        assert_eq!(SafeStateless.next(true, true), Some(Stateless));
        assert_eq!(SafeStateless.next(false, true), Some(Stateless));
        assert_eq!(Stateless.next(false, false), None);
        assert_eq!(Stateless.next(false, true), None);
        assert_eq!(Stateless.next(true, true), Some(Resume));
        assert_eq!(Resume.next(false, false), Some(CreateSession));
        assert_eq!(CreateSession.next(false, false), None);
        for form in [SafeStateless, Stateless, Resume, CreateSession] {
            assert_eq!(ProbeForm::from_u8(form as u8), form);
        }
    }

    #[test]
    fn ignores_output_without_usage_rows() {
        assert!(parse_usage_output("Error: not logged in\n", now()).is_empty());
        assert!(parse_usage_output("", now()).is_empty());
    }

    /// Live probe against the real CLI. Ignored by default because it needs a
    /// logged-in Claude Code on the machine; run with
    /// `cargo test --lib claude_cli -- --ignored --nocapture` after touching
    /// the spawn logic or when CC changes its `/usage` wording.
    #[tokio::test]
    #[ignore]
    async fn live_cli_probe_returns_windows() {
        let rate_limits = fetch_claude_rate_limits_via_cli(ProbeDir::Main)
            .await
            .expect("CLI probe failed");
        assert!(!rate_limits.windows.is_empty());
        for window in &rate_limits.windows {
            println!(
                "{} = {}% resets {:?}",
                window.window_id, window.utilization, window.resets_at
            );
        }

        // Printing alone let a `/usage` wording change blank every reset time
        // without failing anything. Assert the shape the UI actually needs.
        let mut seen = std::collections::HashSet::new();
        for window in &rate_limits.windows {
            assert!(
                window.resets_at.is_some(),
                "{} has no reset time — the /usage wording likely changed",
                window.window_id
            );
            assert!(
                seen.insert(window.window_id.as_str()),
                "duplicate window id {}",
                window.window_id
            );
        }
    }

    #[test]
    fn reads_logged_in_from_auth_status() {
        assert_eq!(
            parse_auth_status(r#"{"loggedIn": false, "authMethod": "none"}"#),
            Some(false)
        );
        assert_eq!(parse_auth_status("{\"loggedIn\":true}\n"), Some(true));
        assert_eq!(parse_auth_status("Not a JSON line"), None);
    }

    #[test]
    fn picks_the_newest_bundled_cli() {
        let root = tempfile::tempdir().unwrap();
        for version in ["2.1.9", "2.1.10", "notes"] {
            let bin = root.path().join(version).join("abc123");
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(bin.join("claude"), b"").unwrap();
        }
        let got = desktop_bundled_cli(root.path()).unwrap();
        assert!(got.starts_with(root.path().join("2.1.10")), "{got:?}");
    }

    #[test]
    fn parse_clock_handles_noon_and_midnight() {
        assert_eq!(parse_clock("12am"), Some((0, 0)));
        assert_eq!(parse_clock("12pm"), Some((12, 0)));
        assert_eq!(parse_clock("1pm"), Some((13, 0)));
        assert_eq!(parse_clock("11:59pm"), Some((23, 59)));
        assert_eq!(parse_clock("garbage"), None);
    }
}
