//! Rate limits of the other Claude accounts: the config directories added in
//! Settings or listed in `CLAUDE_CONFIG_DIR`, besides the main one the Claude
//! meters already follow.
//!
//! Each is read the way the main one is without its statusline: the usage
//! response Claude Code keeps in the directory's `.claude.json` while fresh,
//! else `claude -p /usage` run with that directory as `CLAUDE_CONFIG_DIR`.
//! Claude Code handles the credentials; none are read here. These readings are
//! for the popover alone: the tray, plan budgets and estimates stay the main
//! account's.

use super::claude::{reading_from_claude_config, ClaudeAccount};
use super::claude_cli::{fetch_claude_rate_limits_via_cli, ProbeDir};
use super::http::{merge_provider_rate_limits, provider_rate_limit_error};
use super::{is_fresh, stands_in_for_probe, CLAUDE_MIN_REFETCH_SECS};
use crate::commands::AppState;
use crate::models::ProviderRateLimits;
use crate::stats::profile::{config_dir, distinct_names};
use crate::usage::integrations::{claude_root_key, ClaudeRoot, ClaudeRootKind};
use chrono::Utc;
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use tokio::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeProfileLimits {
    /// The name given in Settings, else the directory's.
    pub name: String,
    pub path: String,
    pub rate_limits: ProviderRateLimits,
}

/// A config directory signed in to an account of its own.
#[derive(Debug, Clone, PartialEq)]
struct Profile {
    name: String,
    dir: PathBuf,
    account: ClaudeAccount,
}

fn read_config(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// The directories of `roots` whose account is neither `main` nor that of one
/// before it: several directories can share a subscription, and its meters are
/// shown once. A directory nobody is signed in to is left out.
fn profiles(
    roots: &[ClaudeRoot],
    main: Option<&ClaudeAccount>,
    config_file: impl Fn(&Path) -> PathBuf,
) -> Vec<Profile> {
    let listed: Vec<&ClaudeRoot> = roots
        .iter()
        .filter(|root| root.kind == ClaudeRootKind::Root)
        .collect();
    let dirs: Vec<&Path> = listed.iter().map(|root| config_dir(&root.path)).collect();
    let names = distinct_names(&dirs);
    let mut seen: HashSet<ClaudeAccount> = main.cloned().into_iter().collect();
    listed
        .iter()
        .zip(dirs)
        .zip(names)
        .filter_map(|((root, dir), name)| {
            let account = ClaudeAccount::from_config(&read_config(&config_file(dir))?)?;
            seen.insert(account.clone()).then(|| Profile {
                name: root.alias.clone().unwrap_or(name),
                dir: dir.to_path_buf(),
                account,
            })
        })
        .collect()
}

/// The last reading per directory and account, so signing a directory in to
/// another account does not show the previous one's meters.
type Readings = HashMap<(String, ClaudeAccount), ProviderRateLimits>;

async fn read_profile(
    profile: &Profile,
    cached: Option<ProviderRateLimits>,
) -> Option<ProviderRateLimits> {
    let now = Utc::now();
    if is_fresh(cached.as_ref(), CLAUDE_MIN_REFETCH_SECS, now, false) {
        return cached;
    }
    let config = crate::paths::claude_config_file_in(&profile.dir);
    let logged = tokio::task::spawn_blocking(move || read_config(&config))
        .await
        .ok()
        .flatten()
        .and_then(|config| reading_from_claude_config(&config))
        .filter(|reading| {
            stands_in_for_probe(reading, cached.as_ref(), CLAUDE_MIN_REFETCH_SECS, now)
        });
    if logged.is_some() {
        return logged;
    }
    let dir = if crate::paths::is_claude_home(&profile.dir) {
        ProbeDir::Home
    } else {
        ProbeDir::Dir(&profile.dir)
    };
    let fresh = fetch_claude_rate_limits_via_cli(dir)
        .await
        .unwrap_or_else(|error| {
            tracing::debug!(error = %error.message, "Claude profile /usage probe failed");
            provider_rate_limit_error("claude", error)
        });
    merge_provider_rate_limits(Some(fresh), cached)
}

/// The limits of each further Claude account, in the order of their
/// directories. Asked by the popover while it shows the Claude limits; one
/// call at a time, one probe at a time, each account at most every 5 minutes.
#[tauri::command]
pub async fn get_claude_profile_limits(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<ClaudeProfileLimits>, String> {
    static READINGS: Mutex<Option<Readings>> = Mutex::const_new(None);

    if !state.usage_access_enabled() || !state.rate_limits_enabled.load(Ordering::SeqCst) {
        return Ok(Vec::new());
    }
    let roots = state.parser.claude_roots();
    if !roots.iter().any(|root| root.kind == ClaudeRootKind::Root) {
        return Ok(Vec::new());
    }
    let found = tokio::task::spawn_blocking(move || {
        let main = crate::paths::claude_global_config_file()
            .and_then(|path| read_config(&path))
            .and_then(|config| ClaudeAccount::from_config(&config));
        profiles(&roots, main.as_ref(), crate::paths::claude_config_file_in)
    })
    .await
    .map_err(|e| e.to_string())?;

    let mut slot = READINGS.lock().await;
    let mut known = slot.take().unwrap_or_default();
    let mut kept = Readings::new();
    let mut out = Vec::with_capacity(found.len());
    for profile in found {
        let key = (claude_root_key(&profile.dir), profile.account.clone());
        let Some(rate_limits) = read_profile(&profile, known.remove(&key)).await else {
            continue;
        };
        kept.insert(key, rate_limits.clone());
        out.push(ClaudeProfileLimits {
            name: profile.name,
            path: profile.dir.to_string_lossy().into_owned(),
            rate_limits,
        });
    }
    *slot = Some(kept);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn signed_in(dir: &Path, account: &str, org: &str) {
        std::fs::create_dir_all(dir.join("projects")).unwrap();
        let config = serde_json::json!({
            "oauthAccount": {"accountUuid": account, "organizationUuid": org}
        });
        std::fs::write(dir.join(".claude.json"), config.to_string()).unwrap();
    }

    fn root(dir: &Path, kind: ClaudeRootKind, alias: Option<&str>) -> ClaudeRoot {
        ClaudeRoot {
            alias: alias.map(str::to_string),
            ..ClaudeRoot::new(dir.join("projects"), kind)
        }
    }

    fn account(account: &str, org: &str) -> ClaudeAccount {
        ClaudeAccount {
            account: account.into(),
            organization: Some(org.into()),
        }
    }

    fn found(roots: &[ClaudeRoot], main: Option<&ClaudeAccount>) -> Vec<String> {
        profiles(roots, main, |dir| dir.join(".claude.json"))
            .into_iter()
            .map(|profile| profile.name)
            .collect()
    }

    #[test]
    fn each_further_account_is_a_profile_once() {
        let tmp = TempDir::new().unwrap();
        let dir = |name: &str| tmp.path().join(name);
        signed_in(&dir("main"), "me", "personal");
        signed_in(&dir("same"), "me", "personal");
        signed_in(&dir("work"), "me", "company");
        signed_in(&dir("work-copy"), "me", "company");
        signed_in(&dir("other"), "you", "yours");
        std::fs::create_dir_all(dir("signed-out").join("projects")).unwrap();
        std::fs::write(dir("signed-out").join(".claude.json"), "{}").unwrap();

        let listed = ClaudeRootKind::Root;
        let roots = [
            root(&dir("main"), ClaudeRootKind::Default, None),
            root(&dir("same"), listed, None),
            root(&dir("work"), listed, Some("Company")),
            root(&dir("work-copy"), listed, None),
            root(&dir("other"), listed, None),
            root(&dir("signed-out"), listed, None),
            root(&dir("missing"), listed, None),
        ];
        let main = account("me", "personal");
        assert_eq!(found(&roots, Some(&main)), ["Company", "other"]);
        // Nobody signed in to the main directory: every account is a further one.
        assert_eq!(found(&roots, None), ["same", "Company", "other"]);
    }

    #[test]
    fn the_headless_ledger_and_the_default_directories_are_not_profiles() {
        let tmp = TempDir::new().unwrap();
        signed_in(tmp.path(), "me", "personal");
        for kind in [ClaudeRootKind::Default, ClaudeRootKind::Headless] {
            assert!(found(&[root(tmp.path(), kind, None)], None).is_empty());
        }
    }

    /// The directory's own usage cache answers without a process: no CLI is
    /// needed for this to pass.
    #[tokio::test]
    async fn a_fresh_usage_cache_stands_in_for_a_probe() {
        let tmp = TempDir::new().unwrap();
        let resets = (Utc::now() + chrono::Duration::hours(2)).to_rfc3339();
        let config = serde_json::json!({
            "oauthAccount": {"accountUuid": "me", "organizationUuid": "work"},
            "cachedUsageUtilization": {
                "accountUuid": "me",
                "fetchedAtMs": Utc::now().timestamp_millis(),
                "utilization": {"five_hour": {"utilization": 42.0, "resets_at": resets}}
            }
        });
        std::fs::write(tmp.path().join(".claude.json"), config.to_string()).unwrap();
        let profile = Profile {
            name: "Work".into(),
            dir: tmp.path().to_path_buf(),
            account: account("me", "work"),
        };
        let reading = read_profile(&profile, None).await.unwrap();
        assert_eq!(reading.error, None);
        assert_eq!(reading.windows[0].window_id, "five_hour");
        assert_eq!(reading.windows[0].utilization, 42.0);
    }
}
