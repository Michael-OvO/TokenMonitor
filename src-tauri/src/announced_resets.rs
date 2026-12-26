//! The last early limit reset Google or Anthropic announced, from two
//! third-party trackers (opt-in), and their odds of another. A meter back at
//! full before its reset time then has a reason beside it. No plan uses the odds.

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// How long an announced reset explains the meters beside it.
const SHOWN_DAYS: i64 = 7;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AnnouncedReset {
    pub announced_at: DateTime<Utc>,
    /// Set for a reset each user has to claim: the last moment to do so.
    pub claim_by: Option<DateTime<Utc>>,
}

/// The tracker's estimate that a reset is announced within the next `days`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ResetOdds {
    pub percent: u8,
    pub days: u8,
    #[serde(skip)]
    until: DateTime<Utc>,
}

/// What a tracker has to say about a provider now.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct ResetStatus {
    pub reset: Option<AnnouncedReset>,
    pub odds: Option<ResetOdds>,
}

#[derive(Deserialize)]
struct Response {
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    latest_reset: Option<LatestReset>,
    /// Not in the API's published schema, so read on its own: a change to it
    /// must not hide the reset.
    #[serde(default)]
    forecast: serde_json::Value,
}

#[derive(Deserialize)]
struct Forecast {
    claim: f64,
    days: f64,
    by: DateTime<Utc>,
}

impl ResetOdds {
    fn read(forecast: serde_json::Value) -> Option<Self> {
        let raw: Forecast = serde_json::from_value(forecast).ok()?;
        let days = raw.days.round();
        ((0.0..=1.0).contains(&raw.claim) && (1.0..=31.0).contains(&days)).then(|| Self {
            percent: (raw.claim * 100.0).round() as u8,
            days: days as u8,
            until: raw.by,
        })
    }
}

impl From<Data> for ResetStatus {
    fn from(data: Data) -> Self {
        Self {
            reset: data.latest_reset.map(AnnouncedReset::from),
            odds: ResetOdds::read(data.forecast),
        }
    }
}

impl ResetStatus {
    /// Only what still holds at `now`.
    fn current(self, now: DateTime<Utc>) -> Self {
        Self {
            reset: self.reset.filter(|reset| reset.is_current(now)),
            odds: self.odds.filter(|odds| now < odds.until),
        }
    }
}

#[derive(Deserialize)]
struct LatestReset {
    announced_at: DateTime<Utc>,
    reset_type: Option<String>,
    usable_until: Option<DateTime<Utc>>,
}

impl From<LatestReset> for AnnouncedReset {
    fn from(raw: LatestReset) -> Self {
        let banked = raw.reset_type.as_deref() == Some("banked");
        Self {
            announced_at: raw.announced_at,
            claim_by: raw.usable_until.filter(|_| banked),
        }
    }
}

impl AnnouncedReset {
    /// Whether it still says something: one to claim until its deadline, any
    /// other for [`SHOWN_DAYS`].
    fn is_current(&self, now: DateTime<Utc>) -> bool {
        self.announced_at <= now + ChronoDuration::minutes(5)
            && now
                < self
                    .claim_by
                    .unwrap_or(self.announced_at + ChronoDuration::days(SHOWN_DAYS))
    }
}

struct Cached {
    fetched_at: Instant,
    keep_for: Duration,
    status: ResetStatus,
}

type Cache = Mutex<Option<Cached>>;

async fn latest(url: &str, cache: &Cache) -> ResetStatus {
    let mut cache = cache.lock().await;
    if !cache
        .as_ref()
        .is_some_and(|cached| cached.fetched_at.elapsed() < cached.keep_for)
    {
        let (response, keep_for) = crate::reset_watch::get_json::<Response>(url)
            .await
            .unwrap_or_else(|error| {
                tracing::debug!("announced resets unavailable: {error}");
                (None, crate::reset_watch::CACHE_TTL)
            });
        *cache = Some(Cached {
            fetched_at: Instant::now(),
            keep_for,
            status: response
                .map(|response| response.data.into())
                .unwrap_or_default(),
        });
    }
    cache
        .as_ref()
        .map(|cached| cached.status.clone().current(Utc::now()))
        .unwrap_or_default()
}

/// The last announced reset of `provider`, while it is worth showing, and the
/// odds of another. Asked by the popover only with the setting on. Codex's
/// reset comes with its forecast, whose odds `get_codex_reset_watch` gives.
#[tauri::command]
pub async fn get_reset_status(provider: String) -> ResetStatus {
    static CLAUDE: Cache = Mutex::const_new(None);
    static GEMINI: Cache = Mutex::const_new(None);
    match provider.as_str() {
        "claude" => latest(crate::ops::claude_announced_resets_url(), &CLAUDE).await,
        "gemini" => latest(crate::ops::gemini_announced_resets_url(), &GEMINI).await,
        "codex" => {
            let reset = crate::reset_watch::last_codex_reset().await;
            ResetStatus {
                reset: reset.map(|announced_at| AnnouncedReset {
                    announced_at,
                    claim_by: None,
                }),
                odds: None,
            }
            .current(Utc::now())
        }
        _ => ResetStatus::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    fn parse(latest_reset: serde_json::Value) -> Option<AnnouncedReset> {
        serde_json::from_value::<Response>(
            serde_json::json!({"meta": {}, "data": {"latest_reset": latest_reset, "stats": {}}}),
        )
        .ok()?
        .data
        .latest_reset
        .map(AnnouncedReset::from)
    }

    /// Both captured from the live APIs on 2026-12-26, trimmed.
    #[test]
    fn a_full_reset_shows_for_a_week() {
        let reset = parse(serde_json::json!({
            "id": "2136233307503525904", "kind": "reset", "reset_type": "full", "scope": "all",
            "announced_at": "2026-12-24T22:51:24.000Z", "usable_until": null, "announced": true
        }))
        .unwrap();
        assert_eq!(reset.claim_by, None);
        assert!(reset.is_current(at("2026-12-31T22:51:23Z")));
        assert!(!reset.is_current(at("2026-12-31T22:51:24Z")));
        assert!(!reset.is_current(at("2026-12-24T22:00:00Z")), "future");
        let json = serde_json::to_value(&reset).unwrap();
        assert_eq!(json["announcedAt"], "2026-12-24T22:51:24Z");
        assert!(json["claimBy"].is_null());
    }

    #[test]
    fn a_banked_reset_shows_until_it_can_no_longer_be_claimed() {
        let reset = parse(serde_json::json!({
            "id": "anthropic-2026-12-21-holiday-reset", "kind": "reset", "reset_type": "banked",
            "announced_at": "2026-12-21T19:00:00.000Z",
            "usable_until": "2026-12-25T07:59:00.000Z", "announced": true
        }))
        .unwrap();
        assert_eq!(reset.claim_by, Some(at("2026-12-25T07:59:00Z")));
        assert!(reset.is_current(at("2026-12-25T07:58:00Z")));
        assert!(!reset.is_current(at("2026-12-25T07:59:00Z")));
    }

    #[test]
    fn no_reset_or_an_unreadable_one_shows_nothing() {
        assert_eq!(parse(serde_json::Value::Null), None);
        assert_eq!(parse(serde_json::json!({"announced_at": "soon"})), None);
    }

    /// The forecast as captured from the live API on 2026-12-26.
    #[test]
    fn odds_show_until_their_window_ends() {
        let status = |forecast: serde_json::Value| -> ResetStatus {
            serde_json::from_value::<Response>(serde_json::json!({"data": {
                "latest_reset": {"announced_at": "2026-12-24T22:51:24.000Z", "reset_type": "full"},
                "forecast": forecast
            }}))
            .unwrap()
            .data
            .into()
        };
        let live = |claim: f64, days: f64| {
            serde_json::json!({"claim": claim, "mode": "week", "days": days, "bound_days": 7,
                "by": "2027-01-02T09:51:20.128Z"})
        };
        let now = at("2026-12-26T09:52:00Z");
        let shown = status(live(0.29667467395046115, 7.0)).current(now);
        assert_eq!(
            serde_json::to_value(&shown).unwrap(),
            serde_json::json!({
                "reset": {"announcedAt": "2026-12-24T22:51:24Z", "claimBy": null},
                "odds": {"percent": 30, "days": 7}
            })
        );
        let later = status(live(0.3, 7.0)).current(at("2027-01-02T09:51:21Z"));
        assert_eq!(later, ResetStatus::default());

        for unusable in [
            serde_json::Value::Null,
            serde_json::json!({"claim": "high"}),
            live(1.2, 7.0),
            live(-0.1, 7.0),
            live(0.3, 0.2),
            live(0.3, 400.0),
        ] {
            let status = status(unusable.clone());
            assert_eq!(status.odds, None, "{unusable}");
            assert!(status.reset.is_some(), "{unusable} hides the reset");
        }
        let without: Response =
            serde_json::from_value(serde_json::json!({"data": {"latest_reset": null}})).unwrap();
        assert_eq!(ResetStatus::from(without.data), ResetStatus::default());
    }

    #[tokio::test]
    async fn a_failed_request_is_not_repeated_before_the_cache_expires() {
        let cache: Cache = Mutex::new(None);
        // Nothing listens on a port just released.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/status", listener.local_addr().unwrap());
        drop(listener);
        assert_eq!(latest(&url, &cache).await, ResetStatus::default());
        let first = cache.lock().await.as_ref().unwrap().fetched_at;
        assert_eq!(latest(&url, &cache).await, ResetStatus::default());
        assert_eq!(cache.lock().await.as_ref().unwrap().fetched_at, first);
    }
}
