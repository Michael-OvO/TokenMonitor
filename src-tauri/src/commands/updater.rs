use super::AppState;
use crate::updater::persistence;
use crate::updater::scheduler;
use crate::updater::state::{DownloadProgress, UpdaterState};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterStatusPayload {
    pub state: UpdaterState,
    pub current_version: String,
    /// How the frontend should present the install action.
    /// "auto" → call updater_install; "manual" → open GitHub release page in browser.
    pub install_mode: &'static str,
}

/// Returns "auto" unless running from a `.deb` install on Linux
/// (detected by absence of `APPIMAGE` env var on a Linux target).
fn install_mode() -> &'static str {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("APPIMAGE").is_some() {
            "auto"
        } else {
            "manual"
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        "auto"
    }
}

#[tauri::command]
pub async fn updater_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<UpdaterStatusPayload, String> {
    let guard = state.updater.read().await;
    Ok(UpdaterStatusPayload {
        state: guard.clone(),
        current_version: app.package_info().version.to_string(),
        install_mode: install_mode(),
    })
}

#[tauri::command]
pub async fn updater_check_now(app: AppHandle) -> Result<(), String> {
    scheduler::run_check(&app).await
}

#[tauri::command]
pub async fn updater_set_auto_check(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    {
        let mut guard = state.updater.write().await;
        guard.auto_check_enabled = enabled;
        persistence::save(&app, &guard)?;
    }
    let _ = app.emit("updater://status-changed", ());
    Ok(())
}

#[tauri::command]
pub async fn updater_set_channel(
    app: AppHandle,
    state: State<'_, AppState>,
    channel: String,
) -> Result<(), String> {
    if !crate::updater::channels::is_valid_channel(&channel) {
        return Err(format!("Invalid update channel: {channel}"));
    }
    if channel != "main" {
        let app_data = app.path().app_data_dir().map_err(|e| e.to_string())?;
        if crate::updater::channels::load_cached_pubkey(&app_data, &channel).is_none() {
            return Err(format!("No confirmed signing key for {channel}"));
        }
    }
    {
        let mut guard = state.updater.write().await;
        guard.update_channel = channel;
        guard.available = None;
        persistence::save(&app, &guard)?;
    }
    let _ = app.emit("updater://status-changed", ());
    Ok(())
}

#[tauri::command]
pub async fn updater_skip_version(
    app: AppHandle,
    state: State<'_, AppState>,
    version: String,
) -> Result<(), String> {
    {
        let mut guard = state.updater.write().await;
        guard.skipped_versions.insert(version);
        persistence::save(&app, &guard)?;
    }
    let _ = app.emit("updater://status-changed", ());
    Ok(())
}

/// Undo a skip: the version shows in the banner and the tray badge again.
#[tauri::command]
pub async fn updater_unskip_version(
    app: AppHandle,
    state: State<'_, AppState>,
    version: String,
) -> Result<(), String> {
    {
        let mut guard = state.updater.write().await;
        guard.skipped_versions.remove(&version);
        persistence::save(&app, &guard)?;
    }
    let _ = app.emit("updater://status-changed", ());
    Ok(())
}

#[tauri::command]
pub async fn updater_dismiss(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    {
        let mut guard = state.updater.write().await;
        guard.dismissed_for_session = true;
    }
    let _ = app.emit("updater://status-changed", ());
    Ok(())
}

#[tauri::command]
pub async fn updater_install(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    // One install at a time: a second click would download the same bundle
    // again and both would report progress.
    static INSTALLING: AtomicBool = AtomicBool::new(false);
    struct Installing;
    impl Drop for Installing {
        fn drop(&mut self) {
            INSTALLING.store(false, Ordering::SeqCst);
        }
    }
    if INSTALLING.swap(true, Ordering::SeqCst) {
        return Err("An update is already being installed".to_string());
    }
    let _installing = Installing;

    let channel = {
        let guard = state.updater.read().await;
        guard.update_channel.clone()
    };
    let updater = scheduler::build_updater_for_channel(&app, &channel)?;
    let update = updater
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "No update available".to_string())?;

    // Progress-reporting download + install. Emits updater://progress on every chunk.
    let app_clone = app.clone();
    let state_clone = state.updater.clone();
    let mut downloaded: u64 = 0;
    let download_result = update
        .download_and_install(
            move |chunk, total| {
                // Counted here, in arrival order; a task per chunk raced for
                // the state lock and reported progress out of order.
                downloaded += chunk as u64;
                let percent = total
                    .filter(|t| *t > 0)
                    .map(|t| (downloaded as f32 / t as f32) * 100.0);
                let progress = DownloadProgress {
                    downloaded,
                    total,
                    percent,
                };
                if let Ok(mut guard) = state_clone.try_write() {
                    guard.progress = Some(progress.clone());
                }
                let _ = app_clone.emit("updater://progress", progress);
            },
            || {
                // Download finished callback — nothing extra to do.
            },
        )
        .await;

    match download_result {
        Ok(()) => {
            app.restart();
        }
        Err(e) => {
            let msg = e.to_string();
            let mut guard = state.updater.write().await;
            guard.progress = None;
            guard.last_check_error = Some(msg.clone());
            drop(guard);
            let _ = app.emit("updater://status-changed", ());
            Err(msg)
        }
    }
}

#[tauri::command]
pub async fn updater_discover_channels(
) -> Result<Vec<crate::updater::channels::ChannelInfo>, String> {
    Ok(crate::updater::channels::discover_channels().await)
}

/// A fork channel's signing key, and whether the user has confirmed it.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ChannelKey {
    pub pubkey: String,
    pub fingerprint: String,
    pub trusted: bool,
}

/// The key a fork channel would be verified with: the confirmed one when there
/// is one, else the key its latest release publishes, which is not saved until
/// the user confirms it through `updater_trust_channel_pubkey`.
#[tauri::command]
pub async fn updater_fetch_channel_pubkey(
    app: AppHandle,
    channel: String,
) -> Result<ChannelKey, String> {
    use crate::updater::channels;
    let app_data = app.path().app_data_dir().map_err(|e| e.to_string())?;

    if let Some(cached) = channels::load_cached_pubkey(&app_data, &channel) {
        return Ok(ChannelKey {
            fingerprint: channels::pubkey_fingerprint(&cached),
            pubkey: cached,
            trusted: true,
        });
    }

    let pubkey = channels::fetch_fork_pubkey(&channel).await?;
    Ok(ChannelKey {
        fingerprint: channels::pubkey_fingerprint(&pubkey),
        pubkey,
        trusted: false,
    })
}

/// Pin `pubkey` as the signing key of a fork channel, after the user confirmed
/// its fingerprint. A channel that already has a key keeps it.
#[tauri::command]
pub async fn updater_trust_channel_pubkey(
    app: AppHandle,
    channel: String,
    pubkey: String,
) -> Result<(), String> {
    use crate::updater::channels;
    if channel == "main" || !channels::is_valid_channel(&channel) {
        return Err(format!("Not a fork channel: {channel}"));
    }
    let app_data = app.path().app_data_dir().map_err(|e| e.to_string())?;
    match channels::load_cached_pubkey(&app_data, &channel) {
        Some(kept) if kept == pubkey => Ok(()),
        // Replacing a confirmed key takes `updater_forget_channel_pubkey` first.
        Some(_) => Err(format!("{channel} already has a confirmed signing key")),
        None => channels::save_cached_pubkey(&app_data, &channel, &pubkey),
    }
}

/// Forget the key confirmed for a fork channel (a rotated key, or one trusted
/// by mistake). Updates go back to the official channel until a key is
/// confirmed again.
#[tauri::command]
pub async fn updater_forget_channel_pubkey(
    app: AppHandle,
    state: State<'_, AppState>,
    channel: String,
) -> Result<(), String> {
    let app_data = app.path().app_data_dir().map_err(|e| e.to_string())?;
    crate::updater::channels::remove_cached_pubkey(&app_data, &channel)?;
    {
        let mut guard = state.updater.write().await;
        if guard.update_channel == channel {
            guard.update_channel = "main".to_string();
            guard.available = None;
            persistence::save(&app, &guard)?;
        }
    }
    let _ = app.emit("updater://status-changed", ());
    Ok(())
}
