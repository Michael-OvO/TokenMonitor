//! Reader for the JSONL event file the statusline script appends to.
//!
//! The file grows with every prompt the user fires in CC, so we trim it on
//! read whenever it crosses a soft size budget. The reader is read-only from
//! the caller's perspective — `latest_active_session()` returns the most
//! recently observed session info or `None` when the file is empty / missing.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, BufRead, BufReader, Seek, SeekFrom, Write};
use std::path::Path;

/// Soft cap on the events file. When exceeded on read we keep only the last
/// `RETAIN_TAIL_LINES` lines. CC fires the statusline on every prompt; a 1 MB
/// budget holds tens of thousands of events, more than any sensible debug
/// window.
const SOFT_SIZE_LIMIT_BYTES: u64 = 1_024 * 1_024;
const RETAIN_TAIL_LINES: usize = 200;
/// How much of the file's end a read looks at first: a few dozen events.
const TAIL_BYTES: u64 = 64 * 1024;

/// One envelope appended by the statusline script. We deliberately avoid
/// strict typing on `payload` so a CC version bump that adds new fields
/// doesn't break parsing — we only read the fields we care about.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatuslineEvent {
    /// RFC3339 UTC timestamp of when the script ran.
    pub ts: String,
    /// Raw JSON object Claude Code wrote on stdin.
    pub payload: serde_json::Value,
}

/// One rate-limit window pulled out of `payload.rate_limits` — Claude Code
/// already computes utilization% and reset time server-side and ships them
/// in the statusline JSON, so we just relay them.
#[derive(Debug, Clone, Copy)]
pub struct StatuslineWindow {
    pub used_percentage: f64,
    /// Unix epoch seconds. Convert to RFC3339 with `DateTime::from_timestamp`.
    pub resets_at_unix: i64,
}

/// Named rate-limit window from `payload.rate_limits.<id>`.
#[derive(Debug, Clone)]
pub struct NamedStatuslineWindow {
    pub window_id: String,
    pub window: StatuslineWindow,
}

/// What the rest of the app cares about: which session and model is currently
/// active, when we last heard from CC, where its transcript lives, and the
/// server-side rate-limit windows CC bundled with the statusline event.
///
/// `transcript_path`, `model_id`, and `cwd` aren't consumed by the rate-limit
/// pipeline yet.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct LatestActiveSession {
    /// CC session UUID (`payload.session_id`).
    pub session_id: Option<String>,
    /// Path to the session's JSONL transcript (`payload.transcript_path`).
    pub transcript_path: Option<String>,
    /// Currently selected model id (`payload.model.id`).
    pub model_id: Option<String>,
    /// User-facing model name (`payload.model.display_name`).
    pub model_display_name: Option<String>,
    /// Working directory when the prompt fired (`payload.cwd`).
    pub cwd: Option<String>,
    /// Timestamp the script wrote — i.e. when CC last fired its prompt hook.
    pub last_seen: DateTime<Utc>,
    /// When `windows` were last refreshed: the first event at which this
    /// session's `cost.total_api_duration_ms` reached its current value, i.e.
    /// its last API call. Claude Code re-renders the statusline of an idle
    /// session hourly with the meters of its last response, which can be days
    /// old, so `last_seen` says nothing about them. `None` when no earlier
    /// event of the session shows a different counter (age unknown); equal to
    /// `last_seen` for Claude Code builds without the counter.
    pub windows_at: Option<DateTime<Utc>>,
    /// All windows from `payload.rate_limits` that look like utilization
    /// meters. Count and ids track whatever Claude Code ships.
    pub windows: Vec<NamedStatuslineWindow>,
}

impl LatestActiveSession {
    /// Whether the rate-limit windows were refreshed within `freshness`: the
    /// session made an API call that recently, not merely re-rendered.
    pub fn is_fresh(&self, freshness: Duration, now: DateTime<Utc>) -> bool {
        self.windows_at.is_some_and(|at| now - at <= freshness)
    }
}

/// Read the events file and return the most recent envelope's session info.
/// Returns `Ok(None)` when the file doesn't exist or contains no parseable
/// lines — a brand-new install before CC has fired — and, without reading it,
/// when the file was last written before `not_before`: no event in it can be
/// newer than that write.
pub fn latest_active_session(
    events_file: &Path,
    not_before: DateTime<Utc>,
) -> io::Result<Option<LatestActiveSession>> {
    let meta = match fs::metadata(events_file) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if meta
        .modified()
        .is_ok_and(|mtime| DateTime::<Utc>::from(mtime) < not_before)
    {
        return Ok(None);
    }

    // Events are appended in order, so the newest is in the tail. The cut
    // first line fails to parse and is skipped; a tail with no whole event
    // (one oversized line), or one that does not reach back to the latest
    // session's last API call, falls back to reading everything.
    let mut file = fs::File::open(events_file)?;
    let mut found = None;
    if meta.len() > TAIL_BYTES {
        file.seek(SeekFrom::Start(meta.len() - TAIL_BYTES))?;
        found = latest_event(BufReader::new(&file)).filter(|(_, at)| at.is_some());
    }
    if found.is_none() {
        file.rewind()?;
        found = latest_event(BufReader::new(&file));
    }

    Ok(found.map(|(latest, windows_at)| {
        let payload = &latest.event.payload;
        LatestActiveSession {
            session_id: latest.session_id.clone(),
            transcript_path: string_field(payload, "transcript_path"),
            model_id: payload
                .get("model")
                .and_then(|m| m.get("id"))
                .and_then(|v| v.as_str())
                .map(str::to_string),
            model_display_name: payload
                .get("model")
                .and_then(|m| m.get("display_name"))
                .and_then(|v| v.as_str())
                .map(str::to_string),
            cwd: string_field(payload, "cwd"),
            last_seen: latest.ts,
            windows_at,
            windows: extract_rate_limit_windows(payload),
        }
    }))
}

struct ParsedEvent {
    ts: DateTime<Utc>,
    session_id: Option<String>,
    /// `payload.cost.total_api_duration_ms`: grows only when the session
    /// talks to the API, which is also when its meters are refreshed.
    api_ms: Option<f64>,
    event: StatuslineEvent,
}

/// The newest event, and when its rate-limit windows were last refreshed
/// (see `LatestActiveSession::windows_at`).
fn latest_event(reader: impl BufRead) -> Option<(ParsedEvent, Option<DateTime<Utc>>)> {
    let mut events: Vec<ParsedEvent> = Vec::new();
    for line in reader.lines() {
        let Ok(line) = line else { continue };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(event) = serde_json::from_str::<StatuslineEvent>(trimmed) else {
            continue;
        };
        let Ok(ts) = DateTime::parse_from_rfc3339(&event.ts) else {
            continue;
        };
        events.push(ParsedEvent {
            ts: ts.with_timezone(&Utc),
            session_id: string_field(&event.payload, "session_id"),
            api_ms: event
                .payload
                .get("cost")
                .and_then(|c| c.get("total_api_duration_ms"))
                .and_then(|v| v.as_f64()),
            event,
        });
    }
    // Stable sort: of equal timestamps the later line wins, as before.
    events.sort_by_key(|e| e.ts);
    let latest = events.pop()?;
    let Some(api_ms) = latest.api_ms else {
        // A Claude Code build without the counter: trust the event time.
        let ts = latest.ts;
        return Some((latest, Some(ts)));
    };
    let mut windows_at = latest.ts;
    let mut resolved = None;
    for earlier in events.iter().rev() {
        if earlier.session_id != latest.session_id {
            continue;
        }
        match earlier.api_ms {
            Some(ms) if ms == api_ms => windows_at = earlier.ts,
            _ => {
                resolved = Some(windows_at);
                break;
            }
        }
    }
    Some((latest, resolved))
}

fn string_field(payload: &serde_json::Value, key: &str) -> Option<String> {
    payload
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

/// Pull every `payload.rate_limits.<id>.{used_percentage, resets_at}` meter
/// out of the CC envelope. Absent on older CC versions; the caller falls
/// back to OAuth / other sources in that case.
fn extract_rate_limit_windows(payload: &serde_json::Value) -> Vec<NamedStatuslineWindow> {
    let Some(obj) = payload.get("rate_limits").and_then(|v| v.as_object()) else {
        return Vec::new();
    };

    // Prefer Claude's common ordering when present; append any new keys after.
    const PREFERRED: &[&str] = &[
        "five_hour",
        "seven_day",
        "seven_day_sonnet",
        "seven_day_opus",
        "seven_day_fable",
        "seven_day_overage_included",
        "seven_day_oauth_apps",
        "seven_day_cowork",
    ];

    let mut windows = Vec::new();
    let mut consumed = std::collections::HashSet::new();

    for id in PREFERRED {
        let Some(value) = obj.get(*id) else {
            continue;
        };
        let Some(window) = parse_statusline_window(value) else {
            continue;
        };
        consumed.insert(*id);
        windows.push(NamedStatuslineWindow {
            window_id: (*id).to_string(),
            window,
        });
    }

    let mut extras: Vec<(&String, StatuslineWindow)> = obj
        .iter()
        .filter(|(key, _)| !consumed.contains(key.as_str()))
        .filter_map(|(key, value)| Some((key, parse_statusline_window(value)?)))
        .collect();
    extras.sort_by(|a, b| a.0.cmp(b.0));

    for (id, window) in extras {
        windows.push(NamedStatuslineWindow {
            window_id: id.clone(),
            window,
        });
    }

    windows
}

fn parse_statusline_window(window: &serde_json::Value) -> Option<StatuslineWindow> {
    let used_percentage = window
        .get("used_percentage")
        .and_then(|v| v.as_f64())
        .or_else(|| {
            window
                .get("used_percentage")
                .and_then(|v| v.as_u64())
                .map(|n| n as f64)
        })
        .or_else(|| window.get("utilization").and_then(|v| v.as_f64()))?;
    let resets_at_unix = window.get("resets_at").and_then(|v| v.as_i64())?;
    Some(StatuslineWindow {
        used_percentage,
        resets_at_unix,
    })
}

/// Trim the events file in place when it grows past `SOFT_SIZE_LIMIT_BYTES`.
/// Keeps only the last `RETAIN_TAIL_LINES` lines so live tailing still has
/// some history. Errors are swallowed — retention is best-effort and a
/// failed trim shouldn't break a rate-limit refresh.
pub fn maybe_trim(events_file: &Path) {
    let Ok(meta) = fs::metadata(events_file) else {
        return;
    };
    if meta.len() <= SOFT_SIZE_LIMIT_BYTES {
        return;
    }

    let Ok(file) = fs::File::open(events_file) else {
        return;
    };
    // Read all lines into memory. The soft cap is 1 MB so this is fine; if we
    // ever raise the cap, swap to a tail-seek strategy.
    let lines: Vec<String> = BufReader::new(file).lines().map_while(Result::ok).collect();

    let kept = if lines.len() > RETAIN_TAIL_LINES {
        &lines[lines.len() - RETAIN_TAIL_LINES..]
    } else {
        &lines[..]
    };

    // Write back via a sibling temp + rename so a concurrent appender from
    // the statusline script doesn't see a half-truncated file.
    let tmp = events_file.with_extension("jsonl.tmp");
    let Ok(mut out) = fs::File::create(&tmp) else {
        return;
    };
    for line in kept {
        if writeln!(out, "{line}").is_err() {
            return;
        }
    }
    let _ = fs::rename(&tmp, events_file);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    /// The latest session, however old the file.
    fn latest(path: &Path) -> Option<LatestActiveSession> {
        latest_active_session(path, DateTime::<Utc>::MIN_UTC).unwrap()
    }

    fn write_events(dir: &Path, events: &[&str]) -> std::path::PathBuf {
        let path = dir.join("events.jsonl");
        let mut file = fs::File::create(&path).unwrap();
        for e in events {
            writeln!(file, "{e}").unwrap();
        }
        path
    }

    #[test]
    fn returns_none_when_file_missing() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("missing.jsonl");
        assert!(latest(&path).is_none());
    }

    #[test]
    fn picks_latest_by_timestamp() {
        let dir = tempdir().unwrap();
        let path = write_events(
            dir.path(),
            &[
                r#"{"ts":"2026-04-29T10:00:00Z","payload":{"session_id":"old","model":{"id":"opus-4-7"}}}"#,
                r#"{"ts":"2026-04-29T11:00:00Z","payload":{"session_id":"new","model":{"id":"sonnet-4-6"}}}"#,
            ],
        );
        let session = latest(&path).unwrap();
        assert_eq!(session.session_id.as_deref(), Some("new"));
        assert_eq!(session.model_id.as_deref(), Some("sonnet-4-6"));
    }

    #[test]
    fn skips_malformed_lines() {
        let dir = tempdir().unwrap();
        let path = write_events(
            dir.path(),
            &[
                "not-json-at-all",
                r#"{"ts":"bad-timestamp","payload":{}}"#,
                r#"{"ts":"2026-04-29T10:00:00Z","payload":{"session_id":"good"}}"#,
            ],
        );
        let session = latest(&path).unwrap();
        assert_eq!(session.session_id.as_deref(), Some("good"));
    }

    #[test]
    fn reads_the_tail_and_skips_a_file_written_before_the_bound() {
        let dir = tempdir().unwrap();
        let filler = format!(
            r#"{{"ts":"2026-04-29T10:00:00Z","payload":{{"session_id":"old","pad":"{}"}}}}"#,
            "x".repeat(TAIL_BYTES as usize)
        );
        let newest = r#"{"ts":"2026-04-29T11:00:00Z","payload":{"session_id":"new"}}"#;
        let path = write_events(dir.path(), &[&filler, newest]);
        let session = latest(&path);
        assert_eq!(session.unwrap().session_id.as_deref(), Some("new"));

        // A single event longer than the tail is found by the full read.
        let path = write_events(dir.path(), &[&filler]);
        let session = latest(&path);
        assert_eq!(session.unwrap().session_id.as_deref(), Some("old"));

        let later = Utc::now() + Duration::hours(1);
        assert!(latest_active_session(&path, later).unwrap().is_none());
    }

    #[test]
    fn freshness_check() {
        let now = Utc::now();
        let session = LatestActiveSession {
            session_id: None,
            transcript_path: None,
            model_id: None,
            model_display_name: None,
            cwd: None,
            last_seen: now,
            windows_at: Some(now - Duration::minutes(2)),
            windows: Vec::new(),
        };
        assert!(session.is_fresh(Duration::minutes(5), now));
        assert!(!session.is_fresh(Duration::minutes(1), now));
        let unknown = LatestActiveSession {
            windows_at: None,
            ..session
        };
        assert!(!unknown.is_fresh(Duration::minutes(5), now));
    }

    fn event(ts: &str, session: &str, api_ms: u64, seven_day: u64) -> String {
        format!(
            r#"{{"ts":"{ts}","payload":{{"session_id":"{session}","cost":{{"total_api_duration_ms":{api_ms}}},"rate_limits":{{"seven_day":{{"used_percentage":{seven_day},"resets_at":1796976000}}}}}}}}"#
        )
    }

    #[test]
    fn windows_date_from_the_sessions_last_api_call() {
        let dir = tempdir().unwrap();
        let path = write_events(
            dir.path(),
            &[
                &event("2026-12-06T08:00:00Z", "idle", 100, 10),
                &event("2026-12-06T08:45:00Z", "idle", 200, 15),
                &event("2026-12-06T09:00:00Z", "busy", 900, 50),
                &event("2026-12-06T09:45:00Z", "idle", 200, 15),
                // Re-render of the idle session, hours later: same counter.
                &event("2026-12-07T18:42:00Z", "idle", 200, 15),
            ],
        );
        let session = latest(&path).unwrap();
        assert_eq!(session.session_id.as_deref(), Some("idle"));
        assert_eq!(
            session.windows_at,
            Some("2026-12-06T08:45:00Z".parse().unwrap())
        );
        let now: DateTime<Utc> = "2026-12-07T18:43:00Z".parse().unwrap();
        assert!(!session.is_fresh(Duration::minutes(10), now));
    }

    #[test]
    fn windows_are_fresh_right_after_an_api_call() {
        let dir = tempdir().unwrap();
        let path = write_events(
            dir.path(),
            &[
                &event("2026-12-07T18:00:00Z", "s", 100, 50),
                &event("2026-12-07T18:40:00Z", "s", 300, 53),
            ],
        );
        let session = latest(&path).unwrap();
        let at: DateTime<Utc> = "2026-12-07T18:40:00Z".parse().unwrap();
        assert_eq!(session.windows_at, Some(at));
        assert!(session.is_fresh(Duration::minutes(10), at + Duration::minutes(1)));
    }

    #[test]
    fn windows_age_is_unknown_without_an_earlier_counter() {
        let dir = tempdir().unwrap();
        let path = write_events(dir.path(), &[&event("2026-12-07T18:40:00Z", "s", 300, 53)]);
        assert_eq!(latest(&path).unwrap().windows_at, None);
    }

    #[test]
    fn windows_without_a_counter_date_from_the_event() {
        let dir = tempdir().unwrap();
        let path = write_events(
            dir.path(),
            &[r#"{"ts":"2026-04-29T11:00:00Z","payload":{"session_id":"s1"}}"#],
        );
        assert_eq!(
            latest(&path).unwrap().windows_at,
            Some("2026-04-29T11:00:00Z".parse().unwrap())
        );
    }

    #[test]
    fn extracts_rate_limit_windows_from_payload() {
        let dir = tempdir().unwrap();
        let path = write_events(
            dir.path(),
            &[
                r#"{"ts":"2026-04-29T11:00:00Z","payload":{"session_id":"s1","rate_limits":{"five_hour":{"used_percentage":6,"resets_at":1777516200},"seven_day":{"used_percentage":21,"resets_at":1777622400}}}}"#,
            ],
        );
        let session = latest(&path).unwrap();
        assert_eq!(session.windows.len(), 2);
        assert_eq!(session.windows[0].window_id, "five_hour");
        assert_eq!(session.windows[0].window.used_percentage, 6.0);
        assert_eq!(session.windows[0].window.resets_at_unix, 1_777_516_200);
        assert_eq!(session.windows[1].window_id, "seven_day");
        assert_eq!(session.windows[1].window.used_percentage, 21.0);
        assert_eq!(session.windows[1].window.resets_at_unix, 1_777_622_400);
    }

    #[test]
    fn extracts_unknown_rate_limit_windows() {
        let dir = tempdir().unwrap();
        let path = write_events(
            dir.path(),
            &[
                r#"{"ts":"2026-04-29T11:00:00Z","payload":{"session_id":"s1","rate_limits":{"seven_day":{"used_percentage":21,"resets_at":1777622400},"bonus_pool":{"used_percentage":5,"resets_at":1777700000}}}}"#,
            ],
        );
        let session = latest(&path).unwrap();
        assert_eq!(session.windows.len(), 2);
        assert_eq!(session.windows[0].window_id, "seven_day");
        assert_eq!(session.windows[1].window_id, "bonus_pool");
        assert_eq!(session.windows[1].window.used_percentage, 5.0);
    }

    #[test]
    fn missing_rate_limits_field_yields_none() {
        let dir = tempdir().unwrap();
        let path = write_events(
            dir.path(),
            &[r#"{"ts":"2026-04-29T11:00:00Z","payload":{"session_id":"s1"}}"#],
        );
        let session = latest(&path).unwrap();
        assert!(session.windows.is_empty());
    }

    #[test]
    fn trim_no_op_when_under_limit() {
        let dir = tempdir().unwrap();
        let path = write_events(
            dir.path(),
            &[r#"{"ts":"2026-01-01T00:00:00Z","payload":{}}"#],
        );
        let before = fs::read_to_string(&path).unwrap();
        maybe_trim(&path);
        let after = fs::read_to_string(&path).unwrap();
        assert_eq!(before, after);
    }
}
