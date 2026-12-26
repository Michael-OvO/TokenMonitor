//! The tray dot for Codex Reset Watch: red for a forecast of a likely reset the
//! user has not seen yet, gray once they have, gone once the reset is detected
//! or the forecast falls again. Opt-in, under the Reset Watch switch.

use crate::models::ProviderRateLimits;
use crate::reset_watch::ResetWatch;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

/// The 48 h chance that makes a reset likely enough for a dot.
const LIKELY_PERCENT: u8 = 50;
/// Below this the forecast is over. Lower than [`LIKELY_PERCENT`], so a chance
/// hovering around it is one forecast rather than a new red dot each time.
const OVER_PERCENT: u8 = 40;
/// A fall of the longest meter before its reset time that counts as a reset;
/// smaller ones are the sources rounding differently.
const RESET_DROP: f64 = 5.0;
/// Windows shorter than this reset by themselves several times a day.
const LONG_WINDOW_MINUTES: u64 = 24 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetDot {
    /// A likely reset the user has not seen the forecast of.
    New,
    /// Seen, and the reset has not come yet.
    Seen,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    #[default]
    Idle,
    New,
    Seen,
    /// The reset came; quiet until the forecast has fallen, since it can stay
    /// high for a while after the reset it predicted.
    Done,
}

#[derive(Debug)]
struct Tracker {
    phase: Phase,
    /// When the last forecast stops counting. Past it nothing is drawn: the
    /// popover shows no forecast either, so there would be nothing to see.
    expires: Option<DateTime<Utc>>,
    /// The longest Codex meter as last read: utilization and reset time.
    meter: Option<(f64, DateTime<Utc>)>,
}

impl Tracker {
    const fn new() -> Self {
        Self {
            phase: Phase::Idle,
            expires: None,
            meter: None,
        }
    }

    fn forecast(&mut self, forecast: &ResetWatch) {
        self.expires = parse(&forecast.expires_at);
        let chance = forecast.reset_chance48h_percent;
        if chance < OVER_PERCENT {
            self.phase = Phase::Idle;
        } else if chance >= LIKELY_PERCENT && self.phase == Phase::Idle {
            self.phase = Phase::New;
        }
    }

    fn seen(&mut self) {
        if self.phase == Phase::New {
            self.phase = Phase::Seen;
        }
    }

    fn meters(&mut self, limits: &ProviderRateLimits, now: DateTime<Utc>) {
        let longest = limits
            .windows
            .iter()
            .filter(|w| w.window_minutes.is_some_and(|m| m >= LONG_WINDOW_MINUTES))
            .max_by_key(|w| w.window_minutes);
        let Some((used, resets_at)) =
            longest.and_then(|w| Some((w.utilization, parse(w.resets_at.as_deref()?)?)))
        else {
            return;
        };
        let reset_early = self
            .meter
            .is_some_and(|(before, due)| before - used >= RESET_DROP && now < due);
        self.meter = Some((used, resets_at));
        if reset_early && matches!(self.phase, Phase::New | Phase::Seen) {
            self.phase = Phase::Done;
        }
    }

    fn dot(&self, now: DateTime<Utc>) -> Option<ResetDot> {
        self.expires.filter(|expires| *expires > now)?;
        match self.phase {
            Phase::New => Some(ResetDot::New),
            Phase::Seen => Some(ResetDot::Seen),
            Phase::Idle | Phase::Done => None,
        }
    }
}

fn parse(at: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(at)
        .ok()
        .map(|at| at.with_timezone(&Utc))
}

static ENABLED: AtomicBool = AtomicBool::new(false);
static TRACKER: Mutex<Tracker> = Mutex::new(Tracker::new());

fn tracker() -> MutexGuard<'static, Tracker> {
    TRACKER.lock().unwrap_or_else(|e| e.into_inner())
}

/// Change the tracker, and keep a new phase on disk so a restart does not turn
/// a forecast already seen red again.
fn update(change: impl FnOnce(&mut Tracker)) {
    let mut tracker = tracker();
    let before = tracker.phase;
    change(&mut tracker);
    if tracker.phase != before {
        if let Some(path) = crate::paths::codex_reset_dot_file() {
            save(&path, tracker.phase);
        }
    }
}

fn save(path: &Path, phase: Phase) {
    let written = serde_json::to_string(&phase)
        .map_err(std::io::Error::from)
        .and_then(|text| std::fs::write(path, text));
    if let Err(error) = written {
        tracing::debug!("codex reset dot not saved: {error}");
    }
}

fn load(path: &Path) -> Phase {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Take up the phase the last run left. Call once, before the refresh loop.
pub(crate) fn init() {
    if let Some(path) = crate::paths::codex_reset_dot_file() {
        tracker().phase = load(&path);
    }
}

pub(crate) fn enabled() -> bool {
    ENABLED.load(Ordering::SeqCst)
}

pub(crate) fn observe_forecast(forecast: &ResetWatch) {
    update(|tracker| tracker.forecast(forecast));
}

pub(crate) fn observe_meters(limits: &ProviderRateLimits) {
    update(|tracker| tracker.meters(limits, Utc::now()));
}

/// The dot to draw now, if any.
pub(crate) fn current() -> Option<ResetDot> {
    enabled().then(|| tracker().dot(Utc::now())).flatten()
}

/// Settings → Codex Reset Watch → Tray Dot. Turning it on checks the forecast
/// at the next refresh.
#[tauri::command]
pub async fn set_codex_reset_dot(
    enabled: bool,
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::commands::AppState>,
) -> Result<(), String> {
    if ENABLED.swap(enabled, Ordering::SeqCst) != enabled {
        if enabled {
            crate::refresh::request_refresh(&state);
        }
        crate::commands::tray::apply_tray_title_now(&app, &state).await;
    }
    Ok(())
}

/// The popover is showing the forecast.
#[tauri::command]
pub async fn codex_reset_forecast_seen(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::commands::AppState>,
) -> Result<(), String> {
    let before = current();
    update(Tracker::seen);
    if current() != before {
        crate::commands::tray::apply_tray_title_now(&app, &state).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::RateLimitWindow;
    use chrono::Duration;

    fn now() -> DateTime<Utc> {
        "2026-12-26T06:00:00Z".parse().unwrap()
    }

    fn forecast(chance48h: u8) -> ResetWatch {
        ResetWatch {
            reset_chance24h_percent: chance48h / 2,
            reset_chance48h_percent: chance48h,
            confidence: "medium".into(),
            observed_at: now().to_rfc3339(),
            expires_at: (now() + Duration::minutes(30)).to_rfc3339(),
        }
    }

    fn codex(session: f64, weekly: f64, weekly_resets: DateTime<Utc>) -> ProviderRateLimits {
        let window = |id: &str, minutes, used, resets: DateTime<Utc>| {
            RateLimitWindow::new(id.into(), id.into(), used, Some(resets.to_rfc3339()))
                .with_minutes(Some(minutes))
        };
        ProviderRateLimits {
            provider: "codex".into(),
            plan_tier: None,
            windows: vec![
                window("primary", 300, session, now() + Duration::hours(2)),
                window("secondary", 10_080, weekly, weekly_resets),
            ],
            extra_usage: None,
            credits: None,
            stale: false,
            error: None,
            retry_after_seconds: None,
            cooldown_until: None,
            fetched_at: now().to_rfc3339(),
        }
    }

    #[test]
    fn a_likely_reset_is_red_until_seen_then_gray() {
        let mut t = Tracker::new();
        t.forecast(&forecast(LIKELY_PERCENT - 1));
        assert_eq!(t.dot(now()), None);
        t.seen();
        t.forecast(&forecast(LIKELY_PERCENT));
        assert_eq!(t.dot(now()), Some(ResetDot::New), "seen before it was one");
        t.seen();
        assert_eq!(t.dot(now()), Some(ResetDot::Seen));
        t.forecast(&forecast(90));
        assert_eq!(t.dot(now()), Some(ResetDot::Seen), "the same forecast");
    }

    #[test]
    fn a_chance_hovering_at_the_threshold_is_one_forecast() {
        let mut t = Tracker::new();
        t.forecast(&forecast(55));
        t.seen();
        t.forecast(&forecast(OVER_PERCENT));
        t.forecast(&forecast(55));
        assert_eq!(t.dot(now()), Some(ResetDot::Seen));
        t.forecast(&forecast(OVER_PERCENT - 1));
        assert_eq!(t.dot(now()), None);
        t.forecast(&forecast(55));
        assert_eq!(t.dot(now()), Some(ResetDot::New), "a new one");
    }

    #[test]
    fn an_early_reset_clears_the_dot_until_the_forecast_has_fallen() {
        let due = now() + Duration::days(3);
        let mut t = Tracker::new();
        t.forecast(&forecast(70));
        t.meters(&codex(50.0, 60.0, due), now());
        t.meters(&codex(0.0, 58.0, due), now());
        assert!(t.dot(now()).is_some(), "the session window's own reset");
        // With a new window, or with the reset time kept.
        t.meters(&codex(0.0, 1.0, due + Duration::days(4)), now());
        assert_eq!(t.dot(now()), None);
        t.forecast(&forecast(70));
        assert_eq!(t.dot(now()), None, "still high after the reset");
        t.forecast(&forecast(10));
        t.forecast(&forecast(70));
        assert_eq!(t.dot(now()), Some(ResetDot::New));
    }

    #[test]
    fn a_weekly_window_ending_on_time_is_not_the_forecast_reset() {
        let due = now() + Duration::hours(1);
        let mut t = Tracker::new();
        t.forecast(&forecast(70));
        t.meters(&codex(50.0, 60.0, due), now());
        let later = now() + Duration::hours(1);
        t.forecast(&ResetWatch {
            expires_at: (later + Duration::minutes(30)).to_rfc3339(),
            ..forecast(70)
        });
        t.meters(&codex(0.0, 0.0, due + Duration::days(7)), later);
        assert_eq!(t.dot(later), Some(ResetDot::New));
    }

    #[test]
    fn an_expired_forecast_draws_nothing_and_comes_back_as_it_was() {
        let mut t = Tracker::new();
        t.forecast(&forecast(70));
        t.seen();
        assert_eq!(t.dot(now() + Duration::minutes(30)), None);
        t.forecast(&forecast(70));
        assert_eq!(t.dot(now()), Some(ResetDot::Seen));
    }

    #[test]
    fn the_phase_survives_a_restart_and_a_damaged_file_reads_as_idle() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("dot.json");
        assert_eq!(load(&path), Phase::Idle);
        for phase in [Phase::New, Phase::Seen, Phase::Done] {
            save(&path, phase);
            assert_eq!(load(&path), phase);
        }
        std::fs::write(&path, "{").unwrap();
        assert_eq!(load(&path), Phase::Idle);
    }
}
