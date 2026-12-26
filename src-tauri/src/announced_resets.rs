//! The last early limit reset Google or Anthropic announced, from two
//! third-party trackers (opt-in). A meter back at full before its reset time
//! then has a reason beside it. Announcements only: nothing is predicted.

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

#[derive(Deserialize)]
struct Response {
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    latest_reset: Option<LatestReset>,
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
    reset: Option<AnnouncedReset>,
}

type Cache = Mutex<Option<Cached>>;

async fn latest(url: &str, cache: &Cache) -> Option<AnnouncedReset> {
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
            reset: response
                .and_then(|response| response.data.latest_reset)
                .map(AnnouncedReset::from),
        });
    }
    let reset = cache.as_ref()?.reset.clone()?;
    reset.is_current(Utc::now()).then_some(reset)
}

/// The last announced reset of `provider`, while it is worth showing. Asked by
/// the popover only with the setting on. Codex's comes with its forecast.
#[tauri::command]
pub async fn get_announced_reset(provider: String) -> Option<AnnouncedReset> {
    static CLAUDE: Cache = Mutex::const_new(None);
    static GEMINI: Cache = Mutex::const_new(None);
    match provider.as_str() {
        "claude" => latest(crate::ops::claude_announced_resets_url(), &CLAUDE).await,
        "gemini" => latest(crate::ops::gemini_announced_resets_url(), &GEMINI).await,
        "codex" => {
            let reset = AnnouncedReset {
                announced_at: crate::reset_watch::last_codex_reset().await?,
                claim_by: None,
            };
            reset.is_current(Utc::now()).then_some(reset)
        }
        _ => None,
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

    #[tokio::test]
    async fn a_failed_request_is_not_repeated_before_the_cache_expires() {
        let cache: Cache = Mutex::new(None);
        // Nothing listens on a port just released.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/status", listener.local_addr().unwrap());
        drop(listener);
        assert_eq!(latest(&url, &cache).await, None);
        let first = cache.lock().await.as_ref().unwrap().fetched_at;
        assert_eq!(latest(&url, &cache).await, None);
        assert_eq!(cache.lock().await.as_ref().unwrap().fetched_at, first);
    }
}
