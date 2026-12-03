//! Antigravity model quotas, asked of the running app.
//!
//! A running Antigravity writes `~/.gemini/antigravity/daemon/hub_*.json`
//! with its local server's port and CSRF token. `RetrieveUserQuotaSummary` on
//! that server returns the grouped 5-hour and weekly quota buckets (e.g.
//! Gemini Models, Claude and GPT models); `GetUserStatus` supplies the plan
//! tier and serves as a fallback for older servers without the summary RPC.
//! Nothing leaves the machine, and there are no credentials of our own to keep.
//!
//! ponytail: no reading while Antigravity is closed (the last one is kept).
//! The cloud endpoint would need Antigravity's OAuth token; add if wanted.

use crate::models::{ProviderRateLimits, RateLimitWindow};
use chrono::{DateTime, Local, Utc};
use serde::Deserialize;
use std::time::Duration;

use super::RateLimitFetchError;

/// Not a failure: the UI shows its idle summary for it.
pub(super) const NOT_RUNNING: &str = "Antigravity is not running";

const METADATA_BODY: &str =
    r#"{"metadata":{"ideName":"antigravity","extensionName":"antigravity","locale":"en"}}"#;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hub {
    http_port: u16,
    csrf_token: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct QuotaSummaryEnvelope {
    response: QuotaSummaryResponse,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct QuotaSummaryResponse {
    groups: Vec<QuotaGroup>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct QuotaGroup {
    display_name: String,
    buckets: Vec<QuotaBucket>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct QuotaBucket {
    bucket_id: String,
    display_name: String,
    window: String,
    remaining_fraction: Option<f64>,
    reset_time: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct StatusResponse {
    user_status: UserStatus,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct UserStatus {
    user_tier: Named,
    cascade_model_config_data: ModelConfigData,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Named {
    name: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct ModelConfigData {
    client_model_configs: Vec<ModelConfig>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct ModelConfig {
    label: String,
    quota_info: QuotaInfo,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct QuotaInfo {
    remaining_fraction: Option<f64>,
    reset_time: Option<String>,
}

/// "Gemini Models" → "Gemini"; "Claude and GPT models" → "Claude & GPT".
fn short_group_name(display_name: &str) -> String {
    let trimmed = display_name.trim();
    let without_models = trimmed
        .strip_suffix(" Models")
        .or_else(|| trimmed.strip_suffix(" models"))
        .unwrap_or(trimmed)
        .trim();
    without_models.replace(" and ", " & ")
}

fn bucket_window_minutes(window: &str) -> Option<u64> {
    let normalized = window.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "5h" => Some(300),
        "weekly" | "7d" => Some(10_080),
        "daily" | "24h" | "1d" => Some(1_440),
        other => {
            if let Some(hours) = other.strip_suffix('h').and_then(|n| n.parse::<u64>().ok()) {
                hours.checked_mul(60).filter(|&m| m > 0)
            } else if let Some(days) = other.strip_suffix('d').and_then(|n| n.parse::<u64>().ok()) {
                days.checked_mul(1_440).filter(|&m| m > 0)
            } else {
                None
            }
        }
    }
}

fn bucket_window_label(window: &str) -> Option<String> {
    let normalized = window.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "" => None,
        "5h" => Some("5h".to_string()),
        "weekly" | "7d" => Some("Weekly".to_string()),
        "daily" | "24h" | "1d" => Some("Daily".to_string()),
        other => Some(other.to_string()),
    }
}

fn format_bucket_label(group_name: &str, bucket: &QuotaBucket) -> String {
    let short_group = short_group_name(group_name);
    let win = bucket_window_label(&bucket.window);
    match (short_group.is_empty(), win) {
        (false, Some(w)) => format!("{short_group} ({w})"),
        (false, None) => short_group,
        (true, Some(w)) => w,
        (true, None) => bucket.display_name.trim().to_string(),
    }
}

fn slugify(value: &str) -> String {
    value
        .to_lowercase()
        .replace(|c: char| !c.is_ascii_alphanumeric(), "-")
}

fn build_antigravity_summary_rate_limits(
    summary: QuotaSummaryEnvelope,
    plan_tier: Option<String>,
) -> ProviderRateLimits {
    let mut grouped: Vec<(usize, f64, Vec<RateLimitWindow>)> = Vec::new();

    for (idx, group) in summary.response.groups.into_iter().enumerate() {
        let mut group_windows: Vec<RateLimitWindow> = Vec::new();
        for bucket in group.buckets {
            // Proto3 JSON omits zero fractions: a bucket with a reset time but
            // no remainingFraction is exhausted (0% remaining → 100% used).
            if bucket.remaining_fraction.is_none() && bucket.reset_time.is_none() {
                continue;
            }
            let label = format_bucket_label(&group.display_name, &bucket);
            if label.is_empty() {
                continue;
            }
            let utilization =
                (1.0 - bucket.remaining_fraction.unwrap_or(0.0)).clamp(0.0, 1.0) * 100.0;
            let window_id = if bucket.bucket_id.trim().is_empty() {
                slugify(&label)
            } else {
                bucket.bucket_id.trim().to_string()
            };
            let minutes = bucket_window_minutes(&bucket.window);
            group_windows.push(
                RateLimitWindow::new(window_id, label, utilization, bucket.reset_time)
                    .with_minutes(minutes),
            );
        }
        if group_windows.is_empty() {
            continue;
        }
        // Within a group: 5h first, then Weekly (matching Claude & Codex).
        group_windows.sort_by_key(|w| w.window_minutes.unwrap_or(u64::MAX));
        let max_util = group_windows
            .iter()
            .map(|w| w.utilization)
            .fold(0.0_f64, f64::max);
        grouped.push((idx, max_util, group_windows));
    }

    // Busiest group first; keep server order on ties so the tray shows the
    // busiest group's 5h window.
    grouped.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let windows = grouped.into_iter().flat_map(|(_, _, ws)| ws).collect();

    ProviderRateLimits {
        provider: "antigravity".to_string(),
        plan_tier,
        windows,
        extra_usage: None,
        credits: None,
        stale: false,
        error: None,
        retry_after_seconds: None,
        cooldown_until: None,
        fetched_at: Local::now().to_rfc3339(),
    }
}

/// "Gemini 4 Hydrogen (High)" → "Gemini 4 Hydrogen": the effort variants of
/// one model share its quota.
fn model_family(label: &str) -> &str {
    match label.rfind(" (") {
        Some(at) if label.ends_with(')') => &label[..at],
        _ => label,
    }
    .trim()
}

/// Fallback for older Antigravity servers that only expose `GetUserStatus`:
/// a started window ending within five hours is a five-hour one; a later reset
/// up to seven days out is a weekly one.
fn fallback_window_minutes(
    utilization: f64,
    resets_at: Option<&str>,
    now: DateTime<Utc>,
) -> Option<u64> {
    if utilization <= 0.0 {
        return None;
    }
    let reset = DateTime::parse_from_rfc3339(resets_at?).ok()?;
    let left = reset.signed_duration_since(now);
    if left <= chrono::Duration::zero() {
        None
    } else if left <= chrono::Duration::hours(5) {
        Some(300)
    } else if left <= chrono::Duration::days(7) {
        Some(10_080)
    } else {
        None
    }
}

fn build_antigravity_rate_limits(response: StatusResponse) -> ProviderRateLimits {
    let mut windows: Vec<RateLimitWindow> = Vec::new();
    for config in response
        .user_status
        .cascade_model_config_data
        .client_model_configs
    {
        let quota = config.quota_info;
        // An empty `quotaInfo` is a model without a quota. With a reset time
        // but no fraction, the fraction is zero (proto3 JSON omits zeros).
        if quota.remaining_fraction.is_none() && quota.reset_time.is_none() {
            continue;
        }
        let label = model_family(&config.label);
        if label.is_empty() {
            continue;
        }
        let utilization = (1.0 - quota.remaining_fraction.unwrap_or(0.0)).clamp(0.0, 1.0) * 100.0;
        match windows.iter_mut().find(|window| window.label == label) {
            Some(window) => window.utilization = window.utilization.max(utilization),
            None => windows.push(RateLimitWindow::new(
                slugify(label),
                label.to_string(),
                utilization,
                quota.reset_time,
            )),
        }
    }
    let now = Utc::now();
    for window in &mut windows {
        window.window_minutes =
            fallback_window_minutes(window.utilization, window.resets_at.as_deref(), now);
    }
    // Busiest first: the first window is the one the tray shows.
    windows.sort_by(|a, b| b.utilization.total_cmp(&a.utilization));

    ProviderRateLimits {
        provider: "antigravity".to_string(),
        plan_tier: response.user_status.user_tier.name,
        windows,
        extra_usage: None,
        credits: None,
        stale: false,
        error: None,
        retry_after_seconds: None,
        cooldown_until: None,
        fetched_at: Local::now().to_rfc3339(),
    }
}

/// Hub files, newest first. Dead processes leave theirs behind.
fn hubs() -> Vec<Hub> {
    let Some(dir) = crate::paths::antigravity_daemon_dir() else {
        return Vec::new();
    };
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("hub_") && name.ends_with(".json")
        })
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    files.sort_by_key(|file| std::cmp::Reverse(file.0));
    files
        .into_iter()
        .take(3)
        .filter_map(|(_, path)| serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok())
        .collect()
}

async fn post_rpc<T: for<'de> Deserialize<'de>>(
    client: &reqwest::Client,
    hub: &Hub,
    method: &str,
) -> Option<Result<T, String>> {
    let sent = client
        .post(format!(
            "http://127.0.0.1:{}/exa.language_server_pb.LanguageServerService/{method}",
            hub.http_port
        ))
        .header("Content-Type", "application/json")
        .header("Connect-Protocol-Version", "1")
        .header("X-Codeium-Csrf-Token", &hub.csrf_token)
        .body(METADATA_BODY)
        .send()
        .await;
    // A refused connection or a rejected token is a stale hub file.
    let response = sent.ok()?;
    if !response.status().is_success() {
        return None;
    }
    Some(response.json::<T>().await.map_err(|e| e.to_string()))
}

pub(super) async fn fetch_antigravity_rate_limits(
) -> Result<ProviderRateLimits, RateLimitFetchError> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| RateLimitFetchError::message(format!("HTTP client error: {e}")))?;

    for hub in hubs() {
        let (summary_res, status_res) = tokio::join!(
            post_rpc::<QuotaSummaryEnvelope>(&client, &hub, "RetrieveUserQuotaSummary"),
            post_rpc::<StatusResponse>(&client, &hub, "GetUserStatus"),
        );

        let status = match status_res {
            Some(Ok(s)) => Some(s),
            Some(Err(e)) => {
                tracing::debug!(error = %e, "Failed to parse Antigravity GetUserStatus");
                None
            }
            None => None,
        };
        let plan_tier = status
            .as_ref()
            .and_then(|s| s.user_status.user_tier.name.clone());

        if let Some(Ok(summary)) = summary_res {
            let limits = build_antigravity_summary_rate_limits(summary, plan_tier);
            if !limits.windows.is_empty() {
                return Ok(limits);
            }
        }
        if let Some(status) = status {
            return Ok(build_antigravity_rate_limits(status));
        }
    }
    Err(RateLimitFetchError::message(NOT_RUNNING))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn summary_builds_five_hour_and_weekly_windows_per_group() {
        let body = r#"{"response":{"groups":[
            {
                "displayName": "Gemini Models",
                "buckets": [
                    {"bucketId": "gemini-weekly", "displayName": "Weekly Limit Remaining", "window": "weekly", "remainingFraction": 0.22, "resetTime": "2025-01-07T18:00:00Z"},
                    {"bucketId": "gemini-5h", "displayName": "Five Hour Limit Remaining", "window": "5h", "remainingFraction": 0.34, "resetTime": "2025-01-02T02:00:00Z"}
                ]
            },
            {
                "displayName": "Claude and GPT models",
                "buckets": [
                    {"bucketId": "3p-weekly", "displayName": "Weekly Limit Remaining", "window": "weekly", "remainingFraction": 1},
                    {"bucketId": "3p-5h", "displayName": "Five Hour Limit Remaining", "window": "5h", "remainingFraction": 1}
                ]
            }
        ]}}"#;
        let limits = build_antigravity_summary_rate_limits(
            serde_json::from_str(body).unwrap(),
            Some("Google AI Pro".into()),
        );

        assert_eq!(limits.plan_tier.as_deref(), Some("Google AI Pro"));
        let seen: Vec<_> = limits
            .windows
            .iter()
            .map(|w| {
                (
                    w.window_id.as_str(),
                    w.label.as_str(),
                    w.utilization.round(),
                    w.window_minutes,
                )
            })
            .collect();
        assert_eq!(
            seen,
            vec![
                ("gemini-5h", "Gemini (5h)", 66.0, Some(300)),
                ("gemini-weekly", "Gemini (Weekly)", 78.0, Some(10_080)),
                ("3p-5h", "Claude & GPT (5h)", 0.0, Some(300)),
                ("3p-weekly", "Claude & GPT (Weekly)", 0.0, Some(10_080)),
            ]
        );
    }

    #[test]
    fn summary_puts_busiest_group_first_and_handles_exhausted_zero_omission() {
        let body = r#"{"response":{"groups":[
            {
                "displayName": "Gemini Models",
                "buckets": [
                    {"bucketId": "gemini-5h", "window": "5h", "remainingFraction": 0.9, "resetTime": "2026-12-04T02:00:00Z"}
                ]
            },
            {
                "displayName": "Claude and GPT models",
                "buckets": [
                    {"bucketId": "3p-weekly", "window": "weekly", "resetTime": "2026-12-09T00:00:00Z"},
                    {"bucketId": "3p-5h", "window": "5h", "remainingFraction": 0.5, "resetTime": "2026-12-04T02:00:00Z"}
                ]
            }
        ]}}"#;
        let limits =
            build_antigravity_summary_rate_limits(serde_json::from_str(body).unwrap(), None);
        let seen: Vec<_> = limits
            .windows
            .iter()
            .map(|w| (w.window_id.as_str(), w.utilization.round()))
            .collect();
        assert_eq!(
            seen,
            vec![("3p-5h", 50.0), ("3p-weekly", 100.0), ("gemini-5h", 10.0),]
        );
    }

    #[test]
    fn groups_effort_variants_and_sorts_busiest_first() {
        let body = r#"{"userStatus":{
            "userTier":{"name":"Google AI Pro"},
            "cascadeModelConfigData":{"clientModelConfigs":[
                {"label":"Gemini 4 Hydrogen (High)","quotaInfo":{"remainingFraction":0.9,"resetTime":"2026-11-13T04:00:00Z"}},
                {"label":"Gemini 4 Hydrogen (Low)","quotaInfo":{"remainingFraction":0.9,"resetTime":"2026-11-13T04:00:00Z"}},
                {"label":"Claude Sonnet 5","quotaInfo":{"resetTime":"2026-11-13T05:00:00Z"}},
                {"label":"Unmetered","quotaInfo":{}}
            ]}}}"#;
        let limits = build_antigravity_rate_limits(serde_json::from_str(body).unwrap());

        assert_eq!(limits.plan_tier.as_deref(), Some("Google AI Pro"));
        let seen: Vec<_> = limits
            .windows
            .iter()
            .map(|w| {
                (
                    w.window_id.as_str(),
                    w.label.as_str(),
                    w.utilization.round(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            vec![
                ("claude-sonnet-5", "Claude Sonnet 5", 100.0),
                ("gemini-4-hydrogen", "Gemini 4 Hydrogen", 10.0),
            ]
        );
    }

    #[test]
    fn fallback_infers_five_hour_and_weekly_windows() {
        let now = Utc.with_ymd_and_hms(2026, 12, 2, 20, 0, 0).unwrap();
        let reset_5h = Some("2026-12-03T00:00:00Z");
        assert_eq!(fallback_window_minutes(61.0, reset_5h, now), Some(300));
        // Expired reset has no inferred length.
        assert_eq!(
            fallback_window_minutes(61.0, Some("2026-12-02T19:00:00Z"), now),
            None
        );
        // Not started: its reset moves along with the clock.
        assert_eq!(fallback_window_minutes(0.0, reset_5h, now), None);
        // Between 5h and 7d: weekly limit.
        assert_eq!(
            fallback_window_minutes(61.0, Some("2026-12-05T00:00:00Z"), now),
            Some(10_080)
        );
        // More than 7 days away: unknown.
        assert_eq!(
            fallback_window_minutes(61.0, Some("2026-12-20T00:00:00Z"), now),
            None
        );
        assert_eq!(fallback_window_minutes(61.0, None, now), None);
    }
}
