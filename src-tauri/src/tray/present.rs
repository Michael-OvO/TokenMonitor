//! Puts the title and the drawn scene on the tray, skipping values it already
//! shows, and plays the avatar's wink.
//!
//! Everything that touches the tray handle runs on the main thread. The
//! handle `tray_by_id` returns owns the platform status item and is reference
//! counted non-atomically (`Rc`) behind Tauri's `Send` wrapper; cloning or
//! dropping it on a tokio worker races the main thread's own clones, and a
//! lost decrement can tear the NSStatusItem down off the main thread (an
//! AppKit assertion in `-[NSStatusBar removeStatusItem:]`).

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use tauri::AppHandle;

use super::scene::TrayScene;

pub const TRAY_ID: &str = "main-tray";

/// What the tray last showed. A publish that changes neither skips the
/// platform calls: on Windows each one is a `Shell_NotifyIcon` round trip into
/// explorer.exe, and `set_icon` also builds a new HICON.
struct Shown {
    title: Option<String>,
    /// The scene from the last publish, before the wink is applied.
    base: Option<TrayScene>,
    /// The icon on screen: its scene and, off macOS, the tray darkness it was
    /// drawn for (AppKit follows the appearance by itself).
    icon: Option<(TrayScene, bool)>,
}

static SHOWN: Mutex<Shown> = Mutex::new(Shown {
    title: None,
    base: None,
    icon: None,
});

/// The wink's current frame, as `f32` bits: 0 open, 1 closed.
static WINK: AtomicU32 = AtomicU32::new(0);
/// Bumped per wink, so a newer one stops an older one's frames.
static WINK_RUN: AtomicU64 = AtomicU64::new(0);

/// (wink, how long the frame stays up in ms): a quick close, a held wink,
/// a slower open.
#[cfg(target_os = "macos")]
const WINK_FRAMES: &[(f32, u64)] = &[
    (0.4, 28),
    (0.8, 28),
    (1.0, 280),
    (0.75, 36),
    (0.45, 36),
    (0.18, 36),
    (0.0, 0),
];

fn shown() -> MutexGuard<'static, Shown> {
    SHOWN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Show `title` and, unless `scene` is `None` (keep the icon as it is), the
/// scene. Winks when the update badge first appears.
pub(crate) fn present(app: &AppHandle, title: String, scene: Option<TrayScene>) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(tray) = handle.tray_by_id(TRAY_ID) else {
            return;
        };
        let mut shown = shown();
        // macOS: the title sits beside the icon. Windows/Linux: `set_title` is
        // a noop and the tooltip carries it.
        apply_if_changed(&mut shown.title, title, |title| {
            tray.set_title(Some(title)).is_ok()
                && tray
                    .set_tooltip(Some(&format!("TokenMonitor: {title}")))
                    .is_ok()
        });
        if let Some(scene) = scene {
            let badge_appeared = scene.badge && shown.base.as_ref().is_some_and(|base| !base.badge);
            shown.base = Some(scene);
            repaint(&tray, &mut shown);
            drop(shown);
            if badge_appeared {
                wink(&handle);
            }
        }
    });
}

/// Draw the bare face until the first publish brings bars. Main thread only;
/// call once, right after the tray is built.
pub(crate) fn show_face(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let mut shown = shown();
        shown.base.get_or_insert_with(TrayScene::default);
        repaint(&tray, &mut shown);
    }
}

/// The bare face as a bitmap, for the tray builder off macOS.
#[cfg(not(target_os = "macos"))]
pub(crate) fn face_bitmap() -> tauri::image::Image<'static> {
    let bitmap = super::raster::rasterize(&TrayScene::default(), super::raster::tray_is_dark());
    tauri::image::Image::new_owned(bitmap.rgba, bitmap.width, bitmap.height)
}

/// Play one wink on the menu bar face, unless Reduce Motion is on. macOS only:
/// elsewhere every frame would be a `Shell_NotifyIcon` round trip.
pub(crate) fn wink(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        if crate::platform::macos::tray_image::reduce_motion() {
            return;
        }
        let run = WINK_RUN.fetch_add(1, Ordering::SeqCst) + 1;
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            for &(wink, hold_ms) in WINK_FRAMES {
                if WINK_RUN.load(Ordering::SeqCst) != run {
                    return;
                }
                WINK.store(wink.to_bits(), Ordering::SeqCst);
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || {
                    if let Some(tray) = handle.tray_by_id(TRAY_ID) {
                        repaint(&tray, &mut shown());
                    }
                });
                tokio::time::sleep(std::time::Duration::from_millis(hold_ms)).await;
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, &WINK_RUN);
    }
}

fn repaint<R: tauri::Runtime>(tray: &tauri::tray::TrayIcon<R>, shown: &mut Shown) {
    let Some(base) = shown.base.clone() else {
        return;
    };
    let scene = base.with_wink(f32::from_bits(WINK.load(Ordering::SeqCst)));
    #[cfg(target_os = "macos")]
    let dark = false;
    #[cfg(not(target_os = "macos"))]
    let dark = super::raster::tray_is_dark();
    apply_if_changed(&mut shown.icon, (scene, dark), |(scene, dark)| {
        draw(tray, scene, *dark)
    });
}

#[cfg(target_os = "macos")]
fn draw<R: tauri::Runtime>(tray: &tauri::tray::TrayIcon<R>, scene: &TrayScene, _: bool) -> bool {
    crate::platform::macos::tray_image::apply(tray, scene)
}

#[cfg(not(target_os = "macos"))]
fn draw<R: tauri::Runtime>(tray: &tauri::tray::TrayIcon<R>, scene: &TrayScene, dark: bool) -> bool {
    let bitmap = super::raster::rasterize(scene, dark);
    let image = tauri::image::Image::new_owned(bitmap.rgba, bitmap.width, bitmap.height);
    tray.set_icon(Some(image)).is_ok()
}

/// Run `apply` unless `shown` already holds `next`; keep `next` only when
/// `apply` worked, so a failed call is retried by the next paint.
fn apply_if_changed<T: PartialEq>(shown: &mut Option<T>, next: T, apply: impl FnOnce(&T) -> bool) {
    if shown.as_ref() != Some(&next) {
        *shown = apply(&next).then_some(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unchanged_tray_value_is_not_reapplied_and_a_failed_one_is_retried() {
        let mut shown = None;
        let mut calls = 0;
        let mut paint = |next: &'static str, works: bool| {
            apply_if_changed(&mut shown, next, |_| {
                calls += 1;
                works
            })
        };
        paint("$1.00", true);
        paint("$1.00", true);
        paint("$2.00", false);
        paint("$2.00", true);
        assert_eq!(calls, 3);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_wink_closes_fully_and_ends_open() {
        assert!(WINK_FRAMES.iter().any(|&(w, _)| w == 1.0));
        assert_eq!(WINK_FRAMES.last().unwrap().0, 0.0);
        let total: u64 = WINK_FRAMES.iter().map(|&(_, ms)| ms).sum();
        assert!(total < 600, "a wink, not a show: {total} ms");
    }
}
