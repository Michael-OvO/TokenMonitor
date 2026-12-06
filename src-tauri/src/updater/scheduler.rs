use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_updater::UpdaterExt;

use super::persistence;
use super::state::UpdateInfo;
use crate::commands::AppState;

#[allow(dead_code)]
const INITIAL_DELAY: Duration = Duration::from_secs(10);
#[allow(dead_code)]
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 3600);
#[allow(dead_code)]
const BACKOFF_MIN: Duration = Duration::from_secs(12 * 3600);
#[allow(dead_code)]
const BACKOFF_MAX: Duration = Duration::from_secs(24 * 3600);

/// Spawn the background updater task. Called from `lib.rs` setup().
#[allow(dead_code)]
pub fn spawn<R: Runtime>(app: AppHandle<R>) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(INITIAL_DELAY).await;
        let mut backoff: Option<Duration> = None;
        loop {
            let enabled = {
                let state = app.state::<AppState>();
                let guard = state.updater.read().await;
                guard.auto_check_enabled
            };
            if enabled {
                match run_check(&app).await {
                    Ok(_) => backoff = None,
                    Err(e) => {
                        tracing::warn!("Updater check failed: {e}");
                        backoff = Some(match backoff {
                            None => BACKOFF_MIN,
                            Some(prev) => (prev * 2).min(BACKOFF_MAX),
                        });
                    }
                }
            }
            let sleep_for = backoff.unwrap_or(CHECK_INTERVAL);
            tokio::time::sleep(sleep_for).await;
        }
    });
}

/// Build the GitHub releases endpoint URL for a given channel.
/// "main" → official repo; "owner/repo" → that fork's releases.
pub fn channel_endpoint(channel: &str) -> String {
    let repo = if channel == "main" || channel.is_empty() {
        "Michael-OvO/TokenMonitor"
    } else {
        channel
    };
    format!(
        "https://github.com/{}/releases/latest/download/latest.json",
        repo
    )
}

/// Build an updater configured for the given channel (endpoint + pubkey).
pub fn build_updater_for_channel<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
) -> Result<tauri_plugin_updater::Updater, String> {
    if !channel.is_empty() && !super::channels::is_valid_channel(channel) {
        return Err(format!("Invalid update channel: {channel}"));
    }
    let endpoint = channel_endpoint(channel);
    let url: url::Url = endpoint
        .parse()
        .map_err(|e: url::ParseError| e.to_string())?;
    let mut builder = app.updater_builder();
    builder = builder.endpoints(vec![url]).map_err(|e| e.to_string())?;

    if channel != "main" && !channel.is_empty() {
        // A fork's updates are checked against the key the user confirmed for
        // it, and nothing else.
        let pubkey = app
            .path()
            .app_data_dir()
            .ok()
            .and_then(|dir| super::channels::load_cached_pubkey(&dir, channel))
            .ok_or_else(|| format!("No confirmed signing key for {channel}"))?;
        builder = builder.pubkey(pubkey.trim());
    }

    builder.build().map_err(|e| e.to_string())
}

/// Execute a single update check and update state. Exposed for `check_now`.
#[allow(dead_code)]
pub async fn run_check<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let channel = {
        let state = app.state::<AppState>();
        let guard = state.updater.read().await;
        guard.update_channel.clone()
    };
    // A channel whose updater can't be built is reported like a failed check,
    // so the popover says why.
    let check_result = match build_updater_for_channel(app, &channel) {
        Ok(updater) => updater.check().await.map_err(|e| e.to_string()),
        Err(e) => Err(e),
    };

    let state = app.state::<AppState>();
    let mut guard = state.updater.write().await;
    guard.last_check = Some(chrono::Utc::now());

    match check_result {
        Ok(Some(update)) => {
            let pub_date = update.date.and_then(|d| {
                chrono::DateTime::parse_from_rfc3339(&d.to_string())
                    .ok()
                    .map(|dt| dt.with_timezone(&chrono::Utc))
            });
            let info = UpdateInfo {
                version: update.version.clone(),
                current_version: update.current_version.clone(),
                notes: update.body.clone(),
                pub_date,
            };
            guard.available = Some(info);
            guard.last_check_error = None;

            // Do not fire an OS notification here. On macOS, a background
            // notification can surface a system permission prompt while the app
            // is hidden and before our own disclosure UI. The in-app update
            // banner emitted below is permission-free.

            let _ = persistence::save(app, &guard);
            drop(guard);
            let _ = app.emit("updater://status-changed", ());
            Ok(())
        }
        Ok(None) => {
            guard.available = None;
            guard.last_check_error = None;
            let _ = persistence::save(app, &guard);
            drop(guard);
            let _ = app.emit("updater://status-changed", ());
            Ok(())
        }
        Err(e) => {
            let msg = e.to_string();
            // A missing `latest.json` (404) is the normal state before the first
            // manifest has been published — don't surface it as an error. DNS
            // and other network failures ARE real and worth reporting.
            let is_missing_manifest = msg.contains("Could not fetch a valid release JSON");
            if is_missing_manifest {
                guard.available = None;
                guard.last_check_error = None;
            } else {
                guard.last_check_error = Some(msg.clone());
            }
            let _ = persistence::save(app, &guard);
            drop(guard);
            let _ = app.emit("updater://status-changed", ());
            Err(msg)
        }
    }
}
