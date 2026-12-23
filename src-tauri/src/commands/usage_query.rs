use super::period::*;
use super::{
    maybe_capture_query_debug, merge_usage_source, merge_usage_warning, parse_usage_selection,
    set_last_usage_debug, AppState, UsageDebugReport,
};
use crate::models::*;
#[cfg(test)]
use crate::stats::change::ParsedChangeEvent;
use crate::stats::change::{aggregate_change_stats, aggregate_model_change_summary};
use crate::usage::integrations::{
    all_usage_integrations, UsageIntegrationId, UsageIntegrationSelection,
    ALL_USAGE_INTEGRATIONS_ID,
};
use crate::usage::parser::{LogAppends, ParsedEntry, UsageParser};
#[cfg(test)]
use chrono::Datelike;
use chrono::{NaiveDate, Timelike};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::{Emitter, Manager, State};

// Tied to PRICING_VERSION so a rates bump invalidates persisted usage payloads.
const USAGE_PAYLOAD_CACHE_VERSION: &str = crate::usage::pricing::PRICING_VERSION;

/// Fetch the Cursor range an open view lacks, in the background. The one
/// publish outside the refresh cycle: a widening fetch adds only days before
/// what the cache covered, so today's numbers and the tray stay as published,
/// and only a fetch that changed the cache clears the views built without
/// its data and emits `data-updated` for the open view to fill in. A first
/// fetch, which also brings today's data, requests a refresh so the tray
/// catches up.
pub(crate) fn spawn_cursor_remote_fetch_if_needed(
    app: &tauri::AppHandle,
    state: &AppState,
    since: Option<NaiveDate>,
) {
    if !state.parser.needs_cursor_remote_fetch(since)
        || state.cursor_remote_fetch_inflight.load(Ordering::SeqCst)
    {
        return;
    }

    let app_handle = app.clone();
    tokio::spawn(async move {
        let state = app_handle.state::<AppState>();
        // Only a first fetch brings today's data; the cycle that ran while it
        // was in flight could not fetch and published a day cost without it.
        let today_uncovered = state
            .parser
            .cursor_remote_uncovered(Some(chrono::Local::now().date_naive()));
        let fetched = fetch_cursor_remote_now(&state, since).await;
        if fetched == CursorFetch::Unchanged {
            return;
        }
        // The store bumped the Cursor generation before these clears, so a
        // view still computing from the old data will not be cached after
        // them (get_usage_data_inner). Drop the persisted views it changed
        // too, so the refetch recomputes with the fresh remote data; disk
        // first, so a disk hit in flight cannot copy one back into memory.
        let stale = |key: &str| view_built_on_changed_cursor_data(key, fetched);
        state.clear_payload_disk_cache_where(stale).await;
        state
            .parser
            .clear_payload_cache_where(stale, &[UsageIntegrationId::Cursor]);
        let generation = state.refresh.generation.load(Ordering::SeqCst);
        let _ = app_handle.emit("data-updated", generation);
        if today_uncovered {
            crate::refresh::request_refresh(&state);
        }
    });
}

/// What a Cursor remote fetch changed in the cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorFetch {
    /// Nothing: it failed, was superseded, or found the same data.
    Unchanged,
    /// It widened the cache: only days before this one, the first it had
    /// covered, were added.
    AddedBefore(NaiveDate),
    /// Any of the data.
    Changed,
}

/// A view payload's key (a `usage-view:` or `full:` key in memory, or its
/// file name on disk, where `:` and `+` are `_`), read back: the
/// integrations it counts, its period, and the first day it covers. `None`
/// for a key of another shape.
fn parse_view_key(key: &str) -> Option<(Vec<UsageIntegrationId>, &str, Option<NaiveDate>)> {
    let mut parts = key.split(|c: char| !(c.is_alphanumeric() || c == '-'));
    if !matches!(parts.next(), Some("usage-view" | "full")) {
        return None;
    }
    parts.next(); // USAGE_PAYLOAD_CACHE_VERSION
    let mut counts = Vec::new();
    loop {
        match parts.next()? {
            ALL_USAGE_INTEGRATIONS_ID => counts.extend(all_usage_integrations()),
            period @ ("5h" | "day" | "week" | "month" | "year") => {
                parts.next(); // the offset
                let start = parts
                    .next()
                    .and_then(|date| NaiveDate::parse_from_str(date, "%Y%m%d").ok());
                return Some((counts, period, start));
            }
            part => counts.extend(UsageIntegrationId::parse(part)),
        }
    }
}

/// Whether the view payload at `key` (see [`parse_view_key`]) may hold
/// Cursor data `fetched` changed: one counting Cursor, and for a widening,
/// starting before the days it had. A key of another shape counts as stale.
fn view_built_on_changed_cursor_data(key: &str, fetched: CursorFetch) -> bool {
    let Some((counts, _, start)) = parse_view_key(key) else {
        return true;
    };
    counts.contains(&UsageIntegrationId::Cursor)
        && match fetched {
            CursorFetch::Unchanged => false,
            CursorFetch::AddedBefore(covered) => start.is_none_or(|start| start < covered),
            CursorFetch::Changed => true,
        }
}

/// Whether the view payload at `key` (see [`parse_view_key`]) may hold rows
/// `appends` added: one counting an integration they came from, over a
/// period reaching the first day they may be dated. A key of another shape
/// counts as stale.
pub(crate) fn view_built_on_appended_logs(key: &str, appends: &LogAppends) -> bool {
    let Some((counts, period, start)) = parse_view_key(key) else {
        return true;
    };
    // The most days a period spans from its first; a 5h window can cross
    // midnight.
    let days = match period {
        "day" => 1,
        "5h" => 2,
        "week" => 7,
        "month" => 31,
        _ => 366,
    };
    counts.iter().any(|id| appends.integrations.contains(id))
        && start.is_none_or(|start| appends.since < start + chrono::Days::new(days))
}

/// Fetch Cursor's remote usage since `since` and merge it into the cache.
/// Returns what the stored data changed; the store bumps the Cursor
/// generation, so the caller's clears that follow drop every view built from
/// the old data. Returns `Unchanged` without fetching while another fetch is
/// in flight.
///
/// A failed fetch records a cooldown on the parser (see
/// `UsageParser::note_cursor_remote_failure`) so a persistently failing remote
/// is retried at most once per cooldown instead of on every refresh.
///
/// A fetch still running when the Cursor data is cleared (the account may
/// have changed) lands neither its entries nor its failure: both belong to
/// the credentials it began with.
pub(crate) async fn fetch_cursor_remote_now(
    state: &AppState,
    since: Option<NaiveDate>,
) -> CursorFetch {
    let Some(_inflight) = crate::refresh::InFlight::claim(&state.cursor_remote_fetch_inflight)
    else {
        return CursorFetch::Unchanged;
    };
    let parser = &state.parser;
    // Before the credentials are read, so a clear after it supersedes them.
    let generation = parser.cursor_remote_generation();
    // After it: a clear since would drop the store this describes. Only this
    // fetch, in flight alone, may store until then.
    let widening_from = parser.cursor_widening_from(since);
    tracing::debug!("[cursor-async] Starting Cursor remote fetch since={since:?}");
    let result = tokio::task::spawn_blocking(move || {
        crate::usage::cursor_parser::fetch_cursor_remote_entries(since)
    })
    .await;
    let failed = |error: String| {
        tracing::warn!("[cursor-async] {error}");
        // Mark the failure so `needs_cursor_remote_fetch` goes quiet for a
        // cooldown window: a failure produced no new data, and retrying at
        // once would only fail again.
        parser.note_cursor_remote_failure_if_current(generation);
        CursorFetch::Unchanged
    };
    match result {
        Ok(Ok(Some(fetched))) => {
            let count = fetched.entries.len();
            match parser.store_cursor_remote_if_current(
                fetched.entries,
                fetched.covered_since,
                generation,
            ) {
                Some(changed) => {
                    tracing::debug!(
                        "[cursor-async] Fetch complete: {count} entries, changed={changed}"
                    );
                    match (changed, widening_from) {
                        (false, _) => CursorFetch::Unchanged,
                        (true, Some(covered)) => CursorFetch::AddedBefore(covered),
                        (true, None) => CursorFetch::Changed,
                    }
                }
                None => {
                    tracing::info!(
                        "[cursor-async] Dropped {count} entries: the Cursor data was cleared while fetching"
                    );
                    CursorFetch::Unchanged
                }
            }
        }
        Ok(Ok(None)) => {
            tracing::debug!("[cursor-async] No cursor auth configured");
            CursorFetch::Unchanged
        }
        Ok(Err(e)) => failed(format!("Cursor remote fetch failed: {e}")),
        Err(e) => failed(format!("Cursor remote task panicked: {e}")),
    }
}

#[cfg(test)]
fn bucket_span(sort_key: &str) -> Option<(NaiveDate, NaiveDate)> {
    let bucket_start = parse_bucket_start_date(sort_key).ok()?;
    let bucket_end = if NaiveDate::parse_from_str(sort_key, "%Y-%m-%d").is_ok() {
        bucket_start + chrono::Duration::days(1)
    } else {
        first_of_next_month(bucket_start.year(), bucket_start.month())?
    };
    Some((bucket_start, bucket_end))
}

/// A bucket stays when its span overlaps `[start, end)`. A `YYYY-MM` bar is
/// the whole month, so a rolling year that opens mid-month keeps that month.
#[cfg(test)]
fn filter_buckets_to_range(payload: &mut UsagePayload, start: NaiveDate, end: NaiveDate) {
    payload.chart_buckets.retain(|bucket| {
        bucket_span(&bucket.sort_key)
            .is_some_and(|(bucket_start, bucket_end)| bucket_start < end && bucket_end > start)
    });

    payload.total_cost = payload.chart_buckets.iter().map(|b| b.total).sum();
    payload.total_tokens = payload
        .chart_buckets
        .iter()
        .flat_map(|b| &b.segments)
        .map(|s| s.tokens)
        .sum();
    payload.session_count = payload
        .chart_buckets
        .iter()
        .filter(|b| b.total > 0.0)
        .count() as u32;

    // Rebuild model_breakdown from retained buckets
    let mut model_map: HashMap<String, (String, f64, u64, bool)> = HashMap::new();
    for bucket in &payload.chart_buckets {
        for seg in &bucket.segments {
            let entry =
                model_map
                    .entry(seg.model_key.clone())
                    .or_insert((seg.model.clone(), 0.0, 0, true));
            entry.1 += seg.cost;
            entry.2 += seg.tokens;
            entry.3 &= seg.pricing_available;
        }
    }
    payload.model_breakdown = model_map
        .into_iter()
        .map(
            |(key, (name, cost, tokens, pricing_available))| ModelSummary {
                display_name: name,
                model_key: key,
                cost,
                tokens,
                pricing_available,
                change_stats: None,
            },
        )
        .collect();

    // Recalculate input/output/cache tokens (populated later from raw entries)
    payload.input_tokens = 0;
    payload.output_tokens = 0;
    payload.cache_read_tokens = 0;
    payload.cache_write_5m_tokens = 0;
    payload.cache_write_1h_tokens = 0;
    payload.web_search_requests = 0;
}

fn parser_payload_for_period(
    parser: &UsageParser,
    provider: &str,
    period: &str,
    bounds: &PeriodBounds,
) -> Result<UsagePayload, String> {
    parser_payload_for_period_with(parser, provider, period, bounds, true)
}

/// [`parser_payload_for_period`]; without `check_earlier`, the payload's
/// `has_earlier_data` is left `false` (it can cost a parse of every log).
fn parser_payload_for_period_with(
    parser: &UsageParser,
    provider: &str,
    period: &str,
    bounds: &PeriodBounds,
    check_earlier: bool,
) -> Result<UsagePayload, String> {
    if !matches!(period, "5h" | "day" | "week" | "month" | "year") {
        return Err(format!("Unknown period: {period}"));
    }
    let mut payload = if period == "5h" {
        parser.get_time_range(provider, bounds.range_start, bounds.range_end)
    } else {
        parser.get_period_range_with(
            provider,
            bounds.range_start,
            bounds.range_end,
            period,
            check_earlier,
        )
    };
    payload.period_label = bounds.period_label.clone();
    payload.period_range = bounds.period_range;

    Ok(payload)
}

/// The `items` inside the period: the loaded slice itself when all are (a
/// current period), else a filtered copy.
fn in_bounds<T: Clone>(items: &[T], inside: impl Fn(&T) -> bool) -> Cow<'_, [T]> {
    if items.iter().all(&inside) {
        Cow::Borrowed(items)
    } else {
        Cow::Owned(items.iter().filter(|item| inside(item)).cloned().collect())
    }
}

fn attach_local_stats(
    parser: &UsageParser,
    payload: &mut UsagePayload,
    provider: &str,
    period: &str,
    bounds: &PeriodBounds,
) {
    // Each integration's rows, read in place through references: combining
    // the providers' loads would copy every row.
    let parts = parser.load_entry_parts(provider, Some(bounds.start));
    let keep = |all: bool, entry: &ParsedEntry| {
        all || crate::usage::integrations::provider_matches_model(provider, &entry.model)
    };
    let entries: Vec<&ParsedEntry> = parts
        .iter()
        .flat_map(|(part, all)| part.entries.iter().filter(move |e| keep(*all, e)))
        .filter(|entry| bounds.contains_timestamp(entry.timestamp))
        .collect();
    let change_events = match parts.as_slice() {
        [(part, _)] => in_bounds(&part.change_events, |event| {
            bounds.contains_timestamp(event.timestamp)
        }),
        _ => Cow::Owned(
            parts
                .iter()
                .flat_map(|(part, _)| part.change_events.iter())
                .filter(|event| bounds.contains_timestamp(event.timestamp))
                .cloned()
                .collect(),
        ),
    };
    // Session-level stats read the live rows: the archive rows that stand in
    // for completed hours carry no session, which would fold every earlier
    // hour into one session that never edited and never ran a subagent.
    let session_entries: Cow<[&ParsedEntry]> = if parts
        .iter()
        .all(|(part, _)| part.archived_live_entries.is_empty())
        && !entries
            .iter()
            .any(|e| crate::usage::archive::is_archive_session_key(&e.session_key))
    {
        Cow::Borrowed(&entries)
    } else {
        Cow::Owned(
            parts
                .iter()
                .flat_map(|(part, all)| part.session_entries().filter(move |e| keep(*all, e)))
                .filter(|entry| bounds.contains_timestamp(entry.timestamp))
                .collect(),
        )
    };
    let session_entries: &[&ParsedEntry] = &session_entries;

    payload.change_stats = aggregate_change_stats(
        &change_events,
        session_entries,
        payload.total_cost,
        payload.total_tokens,
    );
    for model in &mut payload.model_breakdown {
        model.change_stats = aggregate_model_change_summary(&change_events, &model.model_key);
    }

    if payload.usage_source == UsageSource::Parser {
        payload.input_tokens = entries.iter().map(|entry| entry.input_tokens).sum();
        payload.output_tokens = entries.iter().map(|entry| entry.output_tokens).sum();
        payload.cache_read_tokens = entries.iter().map(|e| e.cache_read_tokens).sum();
        payload.cache_write_5m_tokens = entries.iter().map(|e| e.cache_creation_5m_tokens).sum();
        payload.cache_write_1h_tokens = entries.iter().map(|e| e.cache_creation_1h_tokens).sum();
        payload.web_search_requests = entries.iter().map(|e| e.web_search_requests).sum();
    }

    // Without a working directory the project breakdown is always absent.
    // Don't price and group every session or open an unrelated title index.
    payload.project_stats = if session_entries
        .iter()
        .any(|e| e.session_meta.as_ref().is_some_and(|m| m.cwd.is_some()))
    {
        let codex_titles = session_entries
            .iter()
            .any(|e| e.session_key.starts_with("codex:"))
            .then(crate::paths::codex_session_index_file)
            .flatten()
            .map(|index| crate::stats::project::read_codex_titles(&index))
            .unwrap_or_default();
        crate::stats::project::aggregate_project_stats(session_entries, &codex_titles)
    } else {
        None
    };
    // The Claude view only: rows counted like the projects above (live rows,
    // same model filter and period), each with the log root it came from.
    payload.profile_stats = match parts.as_slice() {
        [(part, all)] if provider == "claude" => {
            part.session_entries_with_roots().and_then(|rows| {
                crate::stats::profile::aggregate_profile_stats(
                    &part.claude_roots,
                    rows.filter(|(e, _)| keep(*all, e) && bounds.contains_timestamp(e.timestamp)),
                )
            })
        }
        _ => None,
    };
    // Every row, archived hours included, so the bars sum to the same local
    // total as the model chart. An archived hour whose log rows are still on
    // disk is charted from them by project; the rest of it is "No project".
    payload.project_chart_buckets = payload.project_stats.is_some().then(|| {
        use crate::stats::project::{archived_hour_chart_rows, ChartRow};
        use crate::usage::archive::is_archive_session_key;
        let keep = &keep;
        let in_period = move |all: bool, e: &ParsedEntry| {
            keep(all, e) && bounds.contains_timestamp(e.timestamp)
        };
        let mut archived = Vec::new();
        for (part, all) in &parts {
            if !part.archived_live_entries.is_empty() {
                archived_hour_chart_rows(
                    part.entries
                        .iter()
                        .filter(|e| in_period(*all, e) && is_archive_session_key(&e.session_key)),
                    part.archived_live_entries.iter().filter(|e| keep(*all, e)),
                    &mut archived,
                );
            }
        }
        // Integrations with log rows behind their archive rows chart those
        // instead (in `archived`); the rest chart their rows as they are.
        let rows = parts.iter().flat_map(|(part, all)| {
            let swapped = !part.archived_live_entries.is_empty();
            part.entries
                .iter()
                .filter(move |e| {
                    in_period(*all, e) && !(swapped && is_archive_session_key(&e.session_key))
                })
                .map(ChartRow::from)
        });
        crate::stats::project::project_chart_buckets(rows.chain(archived), period)
    });

    payload.subagent_stats = crate::stats::subagent::aggregate_subagent_stats(
        session_entries,
        &change_events,
        payload.total_cost,
    );
}

/// Shared by `usage-view:` and `full:` so both miss after midnight. Today's
/// hourly chart runs to the current hour, so its tags carry the hour: a view
/// no change dropped is still redrawn each hour. The 5h tags also carry the
/// official reset (a same-day roll), to the minute so the sources' jitter
/// around it does not count. A reset still ahead pins the window, which then
/// moves only with the data, whose change drops the view; the burn rate,
/// which runs on the clock, is brought up to date at each hit
/// ([`rebase_burn_rate`]). Otherwise the window rolls with the clock, and
/// the refresh `generation` makes it one recompute per sample.
fn usage_cache_tags_with_reset(
    period: &str,
    offset: i32,
    generation: u64,
    five_hour_reset: Option<chrono::DateTime<chrono::Local>>,
) -> String {
    usage_cache_tags_for_mode(
        period,
        offset,
        generation,
        five_hour_reset,
        period_config().1,
    )
}

fn usage_cache_tags_for_mode(
    period: &str,
    offset: i32,
    generation: u64,
    five_hour_reset: Option<chrono::DateTime<chrono::Local>>,
    rolling: bool,
) -> String {
    let mut date_tag = resolve_period_bounds_with_reset(period, offset, five_hour_reset)
        .map(|b| b.start.format("%Y%m%d").to_string())
        .unwrap_or_default();
    if period != "5h" {
        // Separate the new semantics from old persisted views (v3: the project
        // chart splits archived hours by project; v4: Claude cost by log
        // root). Rolling windows move even with unchanged logs, including
        // while browsing history.
        date_tag.push_str(":period-v4");
        if rolling {
            return format!("{date_tag}:rolling:g{generation}");
        }
        date_tag.push_str(&format!(
            ":todate:{}",
            chrono::Local::now().format("%Y%m%d")
        ));
    }
    if period == "day" && offset == 0 {
        return format!("{date_tag}:h{}", chrono::Local::now().hour());
    }
    if period != "5h" {
        return date_tag;
    }
    let reset_tag = five_hour_reset
        .map(|r| format!(":r{}", (r.timestamp() + 30).div_euclid(60) * 60))
        .unwrap_or_default();
    if five_hour_reset.is_some_and(|r| r > chrono::Local::now()) {
        return format!("{date_tag}{reset_tag}");
    }
    format!("{date_tag}{reset_tag}:g{generation}")
}

/// A 5h view's burn rate and projection over its window from
/// `window_start` to now: a view reused from an earlier sample is brought up
/// to now. Views without a live block have none.
fn rebase_burn_rate(payload: &mut UsagePayload, window_start: chrono::DateTime<chrono::Local>) {
    if let Some(block) = payload.active_block.as_mut() {
        let elapsed = chrono::Local::now() - window_start;
        let hours = elapsed.num_milliseconds().max(1) as f64 / 3_600_000.0;
        block.burn_rate_per_hour = block.cost / hours;
        block.projected_cost = block.burn_rate_per_hour * 5.0;
    }
}

fn final_usage_cache_key_with_reset(
    provider: &str,
    period: &str,
    offset: i32,
    generation: u64,
    five_hour_reset: Option<chrono::DateTime<chrono::Local>>,
) -> String {
    format!(
        "usage-view:{USAGE_PAYLOAD_CACHE_VERSION}:{provider}:{period}:{offset}:{}",
        usage_cache_tags_with_reset(period, offset, generation, five_hour_reset)
    )
}

fn full_usage_cache_key_with_reset(
    provider: &str,
    period: &str,
    offset: i32,
    generation: u64,
    five_hour_reset: Option<chrono::DateTime<chrono::Local>>,
) -> String {
    format!(
        "full:{USAGE_PAYLOAD_CACHE_VERSION}:{provider}:{period}:{offset}:{}",
        usage_cache_tags_with_reset(period, offset, generation, five_hour_reset)
    )
}

async fn finalize_usage_payload(
    state: &AppState,
    provider: &str,
    period: &str,
    offset: i32,
    mut payload: UsagePayload,
) -> UsagePayload {
    let (device_breakdown, device_chart_buckets, included) = tokio::join!(
        crate::usage::device_aggregation::build_device_breakdown_for_payload(
            state, provider, period, offset,
        ),
        crate::usage::device_aggregation::build_device_time_chart_buckets(
            state, provider, period, offset,
        ),
        crate::usage::device_aggregation::build_included_devices_payload(
            state, provider, period, offset,
        ),
    );

    tracing::debug!(
        "[DEVICE] finalize_usage_payload: provider={provider} period={period} offset={offset}"
    );
    tracing::debug!(
        "[DEVICE] local payload before merge: total_cost={:.2}, total_tokens={}",
        payload.total_cost,
        payload.total_tokens,
    );
    if let Some(ref bd) = device_breakdown {
        for d in bd {
            tracing::debug!(
                "[DEVICE] breakdown: device={} cost={:.2} is_local={} include_in_stats={}",
                d.device,
                d.total_cost,
                d.is_local,
                d.include_in_stats,
            );
        }
    } else {
        tracing::debug!("[DEVICE] device_breakdown = None");
    }
    tracing::debug!(
        "[DEVICE] build_included_devices_payload returned: {:?}",
        included.as_ref().map(|p| format!(
            "total_cost={:.2} models={}",
            p.total_cost,
            p.model_breakdown.len()
        )),
    );

    payload.device_breakdown = device_breakdown;
    payload.device_chart_buckets = device_chart_buckets;

    if let Some(included) = included {
        payload = merge_payloads(payload, included);
    }

    tracing::debug!(
        "[DEVICE] final merged payload: total_cost={:.2}, total_tokens={}",
        payload.total_cost,
        payload.total_tokens,
    );

    payload
}

fn get_provider_chart_data(
    parser: &UsageParser,
    provider: &str,
    period: &str,
    offset: i32,
    five_hour_reset: Option<chrono::DateTime<chrono::Local>>,
) -> Result<UsagePayload, String> {
    let bounds = resolve_period_bounds_with_reset(period, offset, five_hour_reset)?;
    parser_payload_for_period(parser, provider, period, &bounds)
}

#[cfg(test)]
pub(crate) fn get_provider_data(
    parser: &UsageParser,
    provider: &str,
    period: &str,
    offset: i32,
) -> Result<UsagePayload, String> {
    get_provider_data_for_interval(parser, provider, period, offset, 0, None)
}

/// A provider's totals and chart alone, for a caller that shows neither
/// `has_earlier_data` nor the local stats (the tray cost, the calendar): the
/// full payload when one is cached, else a payload computed without them and
/// cached under its own key, never the `full:` one a view would trust.
pub(crate) fn get_provider_totals(
    parser: &UsageParser,
    provider: &str,
    period: &str,
    offset: i32,
) -> Result<UsagePayload, String> {
    let bounds = resolve_period_bounds_with_reset(period, offset, None)?;
    let full_key = full_usage_cache_key_with_reset(provider, period, offset, 0, None);
    let totals_key = format!("totals:{full_key}");
    for key in [&full_key, &totals_key] {
        if let Some(mut cached) = parser.check_cache(key) {
            rebase_burn_rate(&mut cached, bounds.range_start);
            return Ok(cached);
        }
    }
    let snapshot = parser.snapshot_generation();
    let payload = parser_payload_for_period_with(parser, provider, period, &bounds, false)?;
    parser.store_cache_at_generation(&totals_key, payload.clone(), snapshot);
    Ok(payload)
}

/// Same cache keys and expiry as the calendar, without copying a dashboard
/// or recalculating its burn rate on a hit. Use the normal builder on a miss.
pub(crate) fn provider_day_cost(parser: &UsageParser, provider: &str) -> Result<f64, String> {
    let key = full_usage_cache_key_with_reset(provider, "day", 0, 0, None);
    if let Some(cost) = parser
        .cached_payload_field(&key, |p| p.total_cost)
        .or_else(|| parser.cached_payload_field(&format!("totals:{key}"), |p| p.total_cost))
    {
        return Ok(cost);
    }
    get_provider_totals(parser, provider, "day", 0).map(|p| p.total_cost)
}

fn get_provider_data_for_interval(
    parser: &UsageParser,
    provider: &str,
    period: &str,
    offset: i32,
    generation: u64,
    five_hour_reset: Option<chrono::DateTime<chrono::Local>>,
) -> Result<UsagePayload, String> {
    let bounds = resolve_period_bounds_with_reset(period, offset, five_hour_reset)?;
    let cache_key =
        full_usage_cache_key_with_reset(provider, period, offset, generation, five_hour_reset);
    if let Some(mut cached) = parser.check_cache(&cache_key) {
        rebase_burn_rate(&mut cached, bounds.range_start);
        return Ok(cached);
    }

    // Same rule as the final store in `get_usage_data_inner`: a later view
    // compute would trust this entry, so it must not hold a superseded
    // Cursor snapshot.
    let snapshot = parser.snapshot_generation();
    let mut payload = parser_payload_for_period(parser, provider, period, &bounds)?;
    attach_local_stats(parser, &mut payload, provider, period, &bounds);

    parser.store_cache_at_generation(&cache_key, payload.clone(), snapshot);

    Ok(payload)
}

fn add_scope_usage(
    into: &mut crate::stats::subagent::ScopeUsageSummary,
    from: &crate::stats::subagent::ScopeUsageSummary,
) {
    into.cost += from.cost;
    into.tokens += from.tokens;
    into.input_tokens += from.input_tokens;
    into.output_tokens += from.output_tokens;
    into.cache_read_tokens += from.cache_read_tokens;
    into.cache_write_5m_tokens += from.cache_write_5m_tokens;
    into.cache_write_1h_tokens += from.cache_write_1h_tokens;
}

fn merge_payloads(mut c: UsagePayload, x: UsagePayload) -> UsagePayload {
    let mut bucket_map: BTreeMap<String, ChartBucket> = BTreeMap::new();
    let c_buckets = std::mem::take(&mut c.chart_buckets);
    for b in c_buckets.into_iter().chain(x.chart_buckets) {
        let entry = bucket_map
            .entry(b.sort_key.clone())
            .or_insert_with(|| ChartBucket {
                label: b.label,
                sort_key: b.sort_key,
                total: 0.0,
                segments: vec![],
            });
        entry.total += b.total;
        entry.segments.extend(b.segments);
    }

    let mut model_map: HashMap<String, ModelSummary> = HashMap::new();
    let c_models = std::mem::take(&mut c.model_breakdown);
    for model in c_models.into_iter().chain(x.model_breakdown) {
        let entry = model_map
            .entry(model.model_key.clone())
            .or_insert_with(|| ModelSummary {
                display_name: model.display_name,
                model_key: model.model_key,
                cost: 0.0,
                tokens: 0,
                pricing_available: true,
                change_stats: None,
            });
        entry.cost += model.cost;
        entry.tokens += model.tokens;
        entry.pricing_available &= model.pricing_available;
    }

    c.total_cost += x.total_cost;
    c.total_tokens += x.total_tokens;
    c.input_tokens += x.input_tokens;
    c.output_tokens += x.output_tokens;
    c.cache_read_tokens += x.cache_read_tokens;
    c.cache_write_5m_tokens += x.cache_write_5m_tokens;
    c.cache_write_1h_tokens += x.cache_write_1h_tokens;
    c.web_search_requests += x.web_search_requests;

    if let Some(ref mut c_stats) = c.subagent_stats {
        if let Some(x_stats) = x.subagent_stats {
            add_scope_usage(&mut c_stats.main, &x_stats.main);
            add_scope_usage(&mut c_stats.subagents, &x_stats.subagents);
        } else {
            // Remote devices carry no agent scope: their usage counts as main.
            c_stats.main.cost += x.total_cost;
            c_stats.main.tokens += x.total_tokens;
            c_stats.main.input_tokens += x.input_tokens;
            c_stats.main.output_tokens += x.output_tokens;
            c_stats.main.cache_read_tokens += x.cache_read_tokens;
            c_stats.main.cache_write_5m_tokens += x.cache_write_5m_tokens;
            c_stats.main.cache_write_1h_tokens += x.cache_write_1h_tokens;
        }
        // Both shares are of the merged total, not of the local one.
        for scope in [&mut c_stats.main, &mut c_stats.subagents] {
            scope.pct_of_total_cost = if c.total_cost > 0.0 {
                scope.cost / c.total_cost * 100.0
            } else {
                0.0
            };
        }
    } else {
        c.subagent_stats = x.subagent_stats;
    }

    c.chart_buckets = bucket_map.into_values().collect();
    c.session_count = c.chart_buckets.iter().filter(|b| b.total > 0.0).count() as u32;
    c.model_breakdown = model_map.into_values().collect();
    c.model_breakdown.sort_by(|a, b| {
        b.cost
            .partial_cmp(&a.cost)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.display_name.cmp(&b.display_name))
    });
    c.active_block = merge_active_blocks(c.active_block, x.active_block);
    c.five_hour_cost += x.five_hour_cost;
    c.from_cache = c.from_cache && x.from_cache;
    c.usage_source = merge_usage_source(c.usage_source, x.usage_source);
    c.usage_warning = merge_usage_warning(c.usage_warning, x.usage_warning);
    c.has_earlier_data = c.has_earlier_data || x.has_earlier_data;
    c
}

fn merge_active_blocks(
    left: Option<ActiveBlock>,
    right: Option<ActiveBlock>,
) -> Option<ActiveBlock> {
    match (
        left.filter(|block| block.is_active),
        right.filter(|block| block.is_active),
    ) {
        (None, None) => None,
        (Some(block), None) | (None, Some(block)) => Some(block),
        (Some(a), Some(b)) => Some(ActiveBlock {
            cost: a.cost + b.cost,
            burn_rate_per_hour: a.burn_rate_per_hour + b.burn_rate_per_hour,
            projected_cost: a.projected_cost + b.projected_cost,
            is_active: true,
        }),
    }
}

#[cfg(test)]
pub(crate) fn load_change_events_for_period(
    parser: &UsageParser,
    provider: &str,
    period: &str,
    offset: i32,
) -> Vec<ParsedChangeEvent> {
    let Ok(bounds) = resolve_period_bounds(period, offset) else {
        return Vec::new();
    };

    let (_entries, mut change_events, _reports) = parser.load_entries(provider, Some(bounds.start));
    change_events.retain(|event| bounds.contains_timestamp(event.timestamp));
    change_events
}

/// The models in `provider`'s local entries over all time, first seen
/// first. A full load of every log, so it is kept until the next sample that
/// finds a change (or any payload clear).
fn local_known_models(parser: &UsageParser, provider: &str) -> Arc<[KnownModel]> {
    let version = parser.data_version(provider);
    if let Some(models) = parser.known_models_at(provider, version) {
        return models;
    }
    let (entries, _, _) = parser.load_entries(provider, None);
    let mut models = BTreeMap::<String, KnownModel>::new();
    for entry in entries {
        let model = crate::models::known_model_from_raw(&entry.model);
        models.entry(model.model_key.clone()).or_insert(model);
    }
    let models: Arc<[KnownModel]> = models.into_values().collect();
    parser.store_known_models(provider, version, models.clone());
    models
}

#[tauri::command]
pub async fn get_known_models(
    provider: String,
    state: State<'_, AppState>,
) -> Result<Vec<KnownModel>, String> {
    parse_usage_selection(&provider)?;
    if !state.usage_access_enabled() {
        return Ok(Vec::new());
    }
    let _gate = state.compute.lock().await;

    let mut models = BTreeMap::<String, KnownModel>::new();
    for model in local_known_models(&state.parser, &provider).iter() {
        models
            .entry(model.model_key.clone())
            .or_insert_with(|| model.clone());
    }

    // Also include models discovered from SSH remote caches.
    if crate::usage::device_aggregation::provider_includes_remote_ssh_usage(&provider) {
        let cache_guard = state.ssh_cache.read().await;
        if let Some(mgr) = cache_guard.as_ref() {
            let hosts = state.ssh_hosts.read().await;
            for cfg in hosts.iter().filter(|c| c.enabled) {
                if let Ok(records) = mgr.load_cached_records_shared(&cfg.alias) {
                    for record in records.iter() {
                        if record.model.starts_with('<') {
                            continue;
                        }
                        if !crate::usage::device_aggregation::compact_record_matches_provider(
                            record, &provider,
                        ) {
                            continue;
                        }
                        let model = crate::models::known_model_from_raw(&record.model);
                        models.entry(model.model_key.clone()).or_insert(model);
                    }
                }
            }
        }
    }

    Ok(models.into_values().collect())
}

#[tauri::command]
pub async fn get_usage_data(
    app: tauri::AppHandle,
    provider: String,
    period: String,
    offset: i32,
    background: Option<bool>,
    state: State<'_, AppState>,
) -> Result<UsagePayload, String> {
    if background != Some(true) {
        // The refresh recomputes this view every cycle, so keep only a scope
        // that parses, in its canonical spelling.
        if let Ok(selection) = parse_usage_selection(&provider) {
            if let Ok(mut view) = state.refresh.active_view.lock() {
                *view = Some((selection.to_string(), period.clone(), offset));
            }
        }
    }
    get_usage_data_inner(Some(&app), &state, &provider, &period, offset).await
}

pub(crate) async fn get_usage_data_inner(
    app: Option<&tauri::AppHandle>,
    state: &AppState,
    provider: &str,
    period: &str,
    offset: i32,
) -> Result<UsagePayload, String> {
    let _ipc_t0 = std::time::Instant::now();
    tracing::debug!(
        "[PROFILE] get_usage_data: provider={provider} period={period} offset={offset}"
    );
    if !state.usage_access_enabled() {
        return Ok(UsagePayload {
            usage_warning: Some(String::from("Usage access has not been enabled yet.")),
            ..UsagePayload::default()
        });
    }
    tracing::debug!(
        "[PROFILE] get_usage_data: access-check = {:?}",
        _ipc_t0.elapsed()
    );

    let parser = &state.parser;
    let selection = parse_usage_selection(provider)?;
    // Canonical spelling (sorted, de-duplicated) so every cache key, disk
    // entry and debug report for the same set of integrations lines up no
    // matter how the caller spelled the scope.
    let canonical_provider = selection.to_string();
    let provider = canonical_provider.as_str();
    let five_hour_reset = if period == "5h" {
        let cached = state.cached_rate_limits.read().await;
        official_five_hour_reset(provider, cached.as_ref())
    } else {
        None
    };
    let generation = state.refresh.generation.load(Ordering::SeqCst);
    let final_cache_key =
        final_usage_cache_key_with_reset(provider, period, offset, generation, five_hour_reset);
    // A rolling 5h key carries the refresh generation (see
    // usage_cache_tags_with_reset), so every refresh mints a fresh key. The
    // disk cache has no TTL and the generation restarts at launch, so
    // persisted 5h entries would pile up and could even be re-served by a
    // later session. Keep 5h in memory only.
    let use_disk_cache = period != "5h";
    if let Some(hit) = serve_memory_hit(
        app,
        state,
        &final_cache_key,
        provider,
        period,
        offset,
        five_hour_reset,
    )
    .await
    {
        return Ok(hit);
    }

    // Disk cache fallback: return stale data instantly, caller refreshes in background.
    if use_disk_cache {
        if let Some(ref disk_cache) = *state.payload_disk_cache.read().await {
            if let Some(mut cached) = disk_cache.load(&final_cache_key) {
                // Ignore payloads persisted while async cursor data was still
                // pending: the disk cache has no TTL, so serving a `cursor_loading`
                // payload would show empty cursor usage forever (and the disk hit
                // returns before the background-fetch spawn below, so it can never
                // self-heal). Treat it as a miss to recompute + re-trigger fetch.
                if cached.cursor_loading {
                    tracing::info!(
                    "[DEVICE] get_usage_data DISK CACHE SKIP (incomplete/cursor_loading): key={final_cache_key}"
                );
                } else {
                    tracing::debug!(
                    "[DEVICE] get_usage_data HIT DISK CACHE: key={final_cache_key} total_cost={:.2}",
                    cached.total_cost,
                );
                    // The first sample dropped what the previous session
                    // left, and every sample since the views its changes
                    // reached: after it, a disk hit is this session's compute
                    // of data the current sample holds, only evicted from
                    // memory by its TTL.
                    cached.from_cache = last_sample(state).is_none();
                    parser.store_cache(&final_cache_key, cached.clone());
                    stamp_published(state, &mut cached);
                    return Ok(cached);
                }
            }
        }
    }

    // One heavy job at a time, in arrival order. Re-check once admitted: an
    // identical miss queued ahead of this one has just stored the payload.
    let _gate = state.compute.lock().await;
    if let Some(hit) = serve_memory_hit(
        app,
        state,
        &final_cache_key,
        provider,
        period,
        offset,
        five_hour_reset,
    )
    .await
    {
        return Ok(hit);
    }
    tracing::debug!("[DEVICE] get_usage_data CACHE MISS: key={final_cache_key}");
    tracing::debug!(
        "[PROFILE] get_usage_data: cache-miss (memory+disk), starting full parse. elapsed={:?}",
        _ipc_t0.elapsed()
    );

    // Read before anything touches the Cursor cache; the stores below drop
    // the payload if a Cursor fetch or a change of the Claude roots came
    // meanwhile.
    let snapshot = parser.snapshot_generation();
    let mut payload = match &selection {
        UsageIntegrationSelection::Single(integration_id) => {
            let mut payload = get_provider_data_for_interval(
                parser,
                provider,
                period,
                offset,
                generation,
                five_hour_reset,
            )?;
            payload.provider_detected =
                Some(integration_id.detect_roots().iter().any(|r| r.exists()));
            set_last_usage_debug(
                state,
                UsageDebugReport {
                    request_kind: String::from("usage"),
                    requested_provider: integration_id.as_str().to_string(),
                    period: Some(period.to_string()),
                    offset: Some(offset),
                    year: None,
                    month: None,
                    queries: maybe_capture_query_debug(parser, &payload)?
                        .into_iter()
                        .collect(),
                },
            )
            .await;
            // An inner `full:` hit is still this session's compute, not a
            // copy restored from disk.
            payload.from_cache = false;

            finalize_usage_payload(state, provider, period, offset, payload).await
        }
        UsageIntegrationSelection::All | UsageIntegrationSelection::Subset(_) => {
            // `All` and `Subset` share the merge path: iterate the selection's ids.
            let bounds = resolve_period_bounds_with_reset(period, offset, five_hour_reset)?;
            let mut merged: Option<UsagePayload> = None;
            let mut queries = Vec::new();

            for integration_id in selection.integration_ids() {
                let mut payload = get_provider_chart_data(
                    parser,
                    integration_id.as_str(),
                    period,
                    offset,
                    five_hour_reset,
                )?;
                if let Some(warning) = payload.usage_warning.take() {
                    payload.usage_warning =
                        Some(format!("{}: {warning}", integration_id.display_name()));
                }
                if let Some(query) = maybe_capture_query_debug(parser, &payload)? {
                    queries.push(query);
                }
                merged = Some(match merged {
                    Some(current) => merge_payloads(current, payload),
                    None => payload,
                });
            }

            let mut merged = merged.unwrap_or_default();

            set_last_usage_debug(
                state,
                UsageDebugReport {
                    request_kind: String::from("usage"),
                    requested_provider: provider.to_string(),
                    period: Some(period.to_string()),
                    offset: Some(offset),
                    year: None,
                    month: None,
                    queries,
                },
            )
            .await;

            // Aggregate stats once from the selected providers' entries.
            attach_local_stats(parser, &mut merged, provider, period, &bounds);

            finalize_usage_payload(state, provider, period, offset, merged).await
        }
    };
    tracing::debug!(
        "[PROFILE] get_usage_data: payload-built = {:?}",
        _ipc_t0.elapsed()
    );

    // Check if cursor remote data needs async fetching. The cache is range-aware:
    // a fetch is only needed when it doesn't already cover this period's `since`.
    // Its age does not matter here; the periodic refresh keeps it fresh.
    let cursor_included = selection.includes_cursor();
    let cursor_since = resolve_period_bounds_with_reset(period, offset, five_hour_reset)
        .ok()
        .map(|b| b.start);
    let cursor_uncovered = cursor_included && parser.cursor_remote_uncovered(cursor_since);
    // A fetch that just failed sits in its retry cooldown: nothing will be
    // spawned now, but the remote data is still unsettled. Keep the payload
    // marked incomplete so the TTL-less disk cache below can't preserve a
    // cursor-less payload past the outage.
    let cursor_remote_unsettled =
        cursor_uncovered || (cursor_included && parser.cursor_remote_failure_cooldown_active());
    if cursor_remote_unsettled {
        payload.cursor_loading = true;
    }

    // A Cursor fetch that changed the remote data during the compute left
    // this payload built from the old snapshot. Its completion clears the
    // caches and emits `data-updated`, so cache nothing (memory or disk)
    // and let that refetch recompute.
    let cached = parser.store_cache_at_generation(&final_cache_key, payload.clone(), snapshot);

    // Persist to disk for next cold start (fire-and-forget). Never persist an
    // incomplete payload: a `cursor_loading` payload is missing its async
    // remote data, and the TTL-less disk cache would serve it forever.
    if cached && use_disk_cache && !payload.cursor_loading {
        if let Some(ref disk_cache) = *state.payload_disk_cache.read().await {
            disk_cache.save(&final_cache_key, &payload);
            // The change may also land during the save, after its completion
            // already cleared the disk prefix: undo the save ourselves.
            if parser.snapshot_generation() != snapshot {
                disk_cache.remove(&final_cache_key);
            }
        }
    }

    // Spawn background Cursor remote fetch if needed.
    if cursor_uncovered {
        if let Some(app_ref) = app {
            spawn_cursor_remote_fetch_if_needed(app_ref, state, cursor_since);
        }
    }

    // The one INFO line per compute; the steps above log at debug.
    tracing::info!(
        "[PROFILE] get_usage_data: TOTAL = {:?} (provider={provider} period={period} offset={offset})",
        _ipc_t0.elapsed()
    );
    stamp_published(state, &mut payload);
    Ok(payload)
}

async fn serve_memory_hit(
    app: Option<&tauri::AppHandle>,
    state: &AppState,
    key: &str,
    provider: &str,
    period: &str,
    offset: i32,
    five_hour_reset: Option<chrono::DateTime<chrono::Local>>,
) -> Option<UsagePayload> {
    let parser = &state.parser;
    let mut cached = parser.check_cache_as_stored(key)?;
    stamp_published(state, &mut cached);
    if cached.active_block.is_some() {
        if let Ok(bounds) = resolve_period_bounds_with_reset(period, offset, five_hour_reset) {
            rebase_burn_rate(&mut cached, bounds.range_start);
        }
    }
    tracing::debug!(
        "[DEVICE] get_usage_data HIT MEMORY CACHE: key={key} total_cost={:.2}",
        cached.total_cost,
    );
    set_last_usage_debug(
        state,
        UsageDebugReport {
            request_kind: String::from("usage"),
            requested_provider: provider.to_string(),
            period: Some(period.to_string()),
            offset: Some(offset),
            year: None,
            month: None,
            queries: vec![],
        },
    )
    .await;
    // A payload cached while its Cursor range was uncovered may have had
    // its fetch spawn dropped (another fetch was in flight, and that one
    // need not emit). Retry here, or the hit keeps serving it Cursor-less.
    if let Some(app_ref) = app.filter(|_| cached.cursor_loading) {
        let cursor_since = resolve_period_bounds_with_reset(period, offset, five_hour_reset)
            .ok()
            .map(|b| b.start);
        if parser.cursor_remote_uncovered(cursor_since) {
            spawn_cursor_remote_fetch_if_needed(app_ref, state, cursor_since);
        }
    }
    Some(cached)
}

/// Dates a payload by the sample it was computed from, so every view of one
/// sample shows the same time. A copy restored from disk keeps its own.
fn stamp_published(state: &AppState, payload: &mut UsagePayload) {
    if payload.from_cache {
        return;
    }
    if let Some(sample) = last_sample(state) {
        payload.last_updated = sample.to_rfc3339();
    }
}

fn last_sample(state: &AppState) -> Option<chrono::DateTime<chrono::Local>> {
    state.refresh.last_sample.lock().ok().and_then(|s| *s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::integrations::{all_usage_integrations, ALL_USAGE_INTEGRATIONS_ID};
    use crate::usage::parser::UsageParser;
    use crate::usage::ssh_remote::{SshCacheManager, SshHostConfig};
    use chrono::{Local, Timelike};
    use std::fs;
    use std::path::Path;
    use std::sync::Arc;
    use tempfile::TempDir;

    fn usage_cache_tags(period: &str, offset: i32, generation: u64) -> String {
        usage_cache_tags_with_reset(period, offset, generation, None)
    }

    fn final_usage_cache_key(provider: &str, period: &str, offset: i32, generation: u64) -> String {
        final_usage_cache_key_with_reset(provider, period, offset, generation, None)
    }

    fn full_usage_cache_key(provider: &str, period: &str, offset: i32, generation: u64) -> String {
        full_usage_cache_key_with_reset(provider, period, offset, generation, None)
    }

    /// A widening adds Cursor days only before those the cache had: views
    /// starting on or after them, and those without Cursor, stay cached.
    #[test]
    fn a_widening_clears_only_the_cursor_views_that_start_before_it() {
        let stale = view_built_on_changed_cursor_data;
        let start = resolve_period_bounds("month", -1).unwrap().start;
        let next_day = start + chrono::Duration::days(1);
        let view = final_usage_cache_key("claude+cursor", "month", -1, 0);
        let on_disk = view.replace([':', '+'], "_");
        for key in [&view, &on_disk] {
            assert!(stale(key, CursorFetch::AddedBefore(next_day)), "{key}");
            assert!(!stale(key, CursorFetch::AddedBefore(start)), "{key}");
            assert!(stale(key, CursorFetch::Changed), "{key}");
        }
        assert!(stale(
            &full_usage_cache_key("all", "5h", 0, 7),
            CursorFetch::Changed
        ));
        assert!(!stale(
            &final_usage_cache_key("claude", "month", -1, 0),
            CursorFetch::Changed
        ));
    }

    fn bucket(label: &str, sort_key: &str, total: f64) -> ChartBucket {
        ChartBucket {
            label: label.to_string(),
            sort_key: sort_key.to_string(),
            total,
            segments: vec![],
        }
    }

    fn model(display_name: &str, model_key: &str, cost: f64, tokens: u64) -> ModelSummary {
        ModelSummary {
            display_name: display_name.to_string(),
            model_key: model_key.to_string(),
            cost,
            tokens,
            pricing_available: true,
            change_stats: None,
        }
    }

    fn payload_with_buckets(chart_buckets: Vec<ChartBucket>) -> UsagePayload {
        UsagePayload {
            total_cost: chart_buckets.iter().map(|bucket| bucket.total).sum(),
            session_count: chart_buckets.len() as u32,
            chart_buckets,
            ..UsagePayload::default()
        }
    }

    fn write_file(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn local_timestamp(date: NaiveDate, hour: u32) -> String {
        date.and_hms_opt(hour, 0, 0)
            .unwrap()
            .and_local_timezone(Local)
            .unwrap()
            .to_rfc3339()
    }

    fn claude_assistant_entry(
        ts: &str,
        model: &str,
        input_tokens: u64,
        output_tokens: u64,
    ) -> String {
        format!(
            r#"{{"type":"assistant","timestamp":"{ts}","message":{{"model":"{model}","usage":{{"input_tokens":{input_tokens},"output_tokens":{output_tokens}}},"stop_reason":"end_turn"}}}}"#
        )
    }

    fn codex_token_count_entry(
        ts: &str,
        model: &str,
        input_tokens: u64,
        output_tokens: u64,
    ) -> String {
        format!(
            r#"{{"type":"turn_context","payload":{{"cwd":"/tmp/demo","model":"{model}"}}}}
{{"type":"event_msg","timestamp":"{ts}","payload":{{"type":"token_count","info":{{"last_token_usage":{{"input_tokens":{input_tokens},"output_tokens":{output_tokens},"reasoning_output_tokens":0,"cached_input_tokens":0}}}}}}}}"#
        )
    }

    fn remote_record(ts: &str, model: &str, input_tokens: u64, output_tokens: u64) -> String {
        format!(
            r#"{{"ts":"{ts}","m":"{model}","in":{input_tokens},"out":{output_tokens},"c5":0,"cr":0}}"#
        )
    }

    async fn build_state_with_remote_claude_data() -> (AppState, TempDir, TempDir, TempDir) {
        let claude_dir = TempDir::new().unwrap();
        let codex_dir = TempDir::new().unwrap();
        let app_data_dir = TempDir::new().unwrap();
        let now = Local::now();
        let timestamp = now.to_rfc3339();

        write_file(
            &claude_dir.path().join("session.jsonl"),
            &claude_assistant_entry(&timestamp, "claude-sonnet-4-6-20260301", 1_000, 500),
        );

        let codex_day_dir = codex_dir
            .path()
            .join(now.format("%Y").to_string())
            .join(now.format("%m").to_string())
            .join(now.format("%d").to_string());
        write_file(
            &codex_day_dir.join("session.jsonl"),
            &codex_token_count_entry(&timestamp, "gpt-5.4", 800, 200),
        );

        let mut state = AppState::new();
        state
            .usage_access_enabled
            .store(true, std::sync::atomic::Ordering::SeqCst);
        state.parser = Arc::new(UsageParser::with_dirs(
            claude_dir.path().to_path_buf(),
            codex_dir.path().to_path_buf(),
        ));
        *state.ssh_hosts.write().await = vec![SshHostConfig {
            alias: String::from("remote-a"),
            enabled: true,
            include_in_stats: true,
        }];
        *state.ssh_cache.write().await = Some(SshCacheManager::new(app_data_dir.path()));
        write_file(
            &app_data_dir
                .path()
                .join("remote-cache")
                .join("remote-a")
                .join("usage.jsonl"),
            &remote_record(&timestamp, "claude-sonnet-4-6-20260301", 2_000, 1_000),
        );

        (state, claude_dir, codex_dir, app_data_dir)
    }

    #[tokio::test]
    async fn source_change_must_invalidate_disk_cache_so_per_provider_view_refreshes() {
        // Regression for DBG-010: the no-TTL payload disk cache re-served a
        // stale per-provider payload after the in-memory cache was cleared,
        // freezing the Claude/Codex tabs for the day while the `all` view kept
        // refreshing (its disk entries are cleared by the cursor/SSH paths).
        let claude_dir = TempDir::new().unwrap();
        let codex_dir = TempDir::new().unwrap();
        let app_data_dir = TempDir::new().unwrap();
        let now = Local::now();

        write_file(
            &claude_dir.path().join("session.jsonl"),
            &claude_assistant_entry(&now.to_rfc3339(), "claude-sonnet-4-6-20260301", 1_000, 500),
        );

        let mut state = AppState::new();
        state
            .usage_access_enabled
            .store(true, std::sync::atomic::Ordering::SeqCst);
        state.parser = Arc::new(UsageParser::with_dirs(
            claude_dir.path().to_path_buf(),
            codex_dir.path().to_path_buf(),
        ));
        *state.payload_disk_cache.write().await = Some(
            crate::usage::payload_disk_cache::PayloadDiskCache::new(app_data_dir.path()),
        );

        // Real computation: establishes the true cost and persists it to disk.
        let real = get_usage_data_inner(None, &state, "claude", "day", 0)
            .await
            .unwrap();
        assert!(
            real.total_cost > 0.0,
            "fixture should produce nonzero claude usage"
        );

        // Plant a stale payload on disk under the same key — as if it had been
        // written earlier in the day, before more usage was logged — then clear
        // ONLY the in-memory cache, exactly what the refresh loops used to do.
        let key = final_usage_cache_key("claude", "day", 0, 0);
        let stale = UsagePayload {
            total_cost: 999_999.0,
            ..UsagePayload::default()
        };
        state
            .payload_disk_cache
            .read()
            .await
            .as_ref()
            .unwrap()
            .save(&key, &stale);
        state.parser.clear_payload_cache();

        // Bug reproduction: a memory-only invalidation re-serves the stale disk
        // entry instead of recomputing.
        let stale_served = get_usage_data_inner(None, &state, "claude", "day", 0)
            .await
            .unwrap();
        assert_eq!(
            stale_served.total_cost, 999_999.0,
            "guard: the disk cache short-circuits recompute on a memory miss"
        );

        // The fix: clearing the disk cache (what the refresh loops now do on a
        // source change) forces a recompute that reflects the real logs again.
        state.parser.clear_payload_cache();
        state.clear_payload_disk_cache().await;
        let fresh = get_usage_data_inner(None, &state, "claude", "day", 0)
            .await
            .unwrap();
        assert_eq!(
            fresh.total_cost, real.total_cost,
            "after disk invalidation the per-provider view recomputes fresh"
        );
        assert!(
            (fresh.total_cost - 999_999.0).abs() > 1.0,
            "the stale payload must not survive disk invalidation"
        );
    }

    #[tokio::test]
    async fn memory_hit_is_not_labelled_cached() {
        let claude_dir = TempDir::new().unwrap();
        let codex_dir = TempDir::new().unwrap();
        let app_data_dir = TempDir::new().unwrap();
        write_file(
            &claude_dir.path().join("session.jsonl"),
            &claude_assistant_entry(
                &Local::now().to_rfc3339(),
                "claude-sonnet-4-6-20260301",
                1_000,
                500,
            ),
        );

        let mut state = AppState::new();
        state
            .usage_access_enabled
            .store(true, std::sync::atomic::Ordering::SeqCst);
        state.parser = Arc::new(UsageParser::with_dirs(
            claude_dir.path().to_path_buf(),
            codex_dir.path().to_path_buf(),
        ));
        *state.payload_disk_cache.write().await = Some(
            crate::usage::payload_disk_cache::PayloadDiskCache::new(app_data_dir.path()),
        );
        let sample = Local::now() - chrono::Duration::hours(3);
        *state.refresh.last_sample.lock().unwrap() = Some(sample);
        let published = sample.to_rfc3339();

        let computed = get_usage_data_inner(None, &state, "claude", "day", 0)
            .await
            .unwrap();
        assert!(!computed.from_cache);
        assert_eq!(computed.last_updated, published);

        let hit = get_usage_data_inner(None, &state, "claude", "day", 0)
            .await
            .unwrap();
        let debug = state.last_usage_debug.read().await.clone().unwrap();
        assert!(
            debug.queries.is_empty(),
            "guard: the second request is a hit"
        );
        assert!(
            !hit.from_cache,
            "a memory hit of this session's compute is not 'cached'"
        );
        assert_eq!(hit.last_updated, published);

        // Mark the disk copy, so a read of it can be told from a recompute.
        let key = final_usage_cache_key("claude", "day", 0, 0);
        let marked = UsagePayload {
            total_cost: 999_999.0,
            last_updated: Local::now().to_rfc3339(),
            ..computed.clone()
        };
        state
            .payload_disk_cache
            .read()
            .await
            .as_ref()
            .unwrap()
            .save(&key, &marked);

        // After a sample, the disk holds only this session's computes: the
        // first sample dropped what the previous one left. A view the payload
        // TTL evicted from memory comes back from disk as current.
        state.parser.clear_payload_cache();
        let evicted = get_usage_data_inner(None, &state, "claude", "day", 0)
            .await
            .unwrap();
        assert_eq!(evicted.total_cost, 999_999.0, "guard: a disk hit");
        assert!(
            !evicted.from_cache,
            "a disk hit after a sample is not 'cached'"
        );
        assert_eq!(evicted.last_updated, published);

        // Before the first sample a disk hit is the previous session's copy:
        // it keeps its label and its own time, in memory too.
        *state.refresh.last_sample.lock().unwrap() = None;
        state.parser.clear_payload_cache();
        let disk = get_usage_data_inner(None, &state, "claude", "day", 0)
            .await
            .unwrap();
        assert_eq!(disk.total_cost, 999_999.0, "guard: a disk hit");
        assert!(disk.from_cache);
        let disk_copy_hit = get_usage_data_inner(None, &state, "claude", "day", 0)
            .await
            .unwrap();
        assert!(disk_copy_hit.from_cache);
        assert_ne!(disk_copy_hit.last_updated, published);
    }

    #[tokio::test]
    async fn gate_serialises_and_coalesces_identical_misses() {
        let claude_dir = TempDir::new().unwrap();
        let codex_dir = TempDir::new().unwrap();
        write_file(
            &claude_dir.path().join("session.jsonl"),
            &claude_assistant_entry(
                &Local::now().to_rfc3339(),
                "claude-sonnet-4-6-20260301",
                1_000,
                500,
            ),
        );
        let mut state = AppState::new();
        state
            .usage_access_enabled
            .store(true, std::sync::atomic::Ordering::SeqCst);
        state.parser = Arc::new(UsageParser::with_dirs(
            claude_dir.path().to_path_buf(),
            codex_dir.path().to_path_buf(),
        ));
        let st = Arc::new(state);

        // A multi-integration scope has no inner `full:` cache, so a second
        // compute would record query debug; a hit records none.
        let scope = "claude+codex";
        let gate = st.compute.lock().await;
        let spawn_miss = || {
            let st = Arc::clone(&st);
            tokio::spawn(async move { get_usage_data_inner(None, &st, scope, "day", 0).await })
        };
        let first = spawn_miss();
        let second = spawn_miss();
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        assert!(
            !first.is_finished() && !second.is_finished(),
            "a miss waits while another job holds the gate"
        );

        drop(gate);
        let first = first.await.unwrap().unwrap();
        let second = second.await.unwrap().unwrap();
        assert!(first.total_cost > 0.0, "fixture should produce usage");
        let debug = st.last_usage_debug.read().await.clone().unwrap();
        assert!(
            debug.queries.is_empty(),
            "the queued identical miss is served by the first compute"
        );
        assert!(!first.from_cache && !second.from_cache);
        assert_eq!(first.total_cost, second.total_cost);
        assert_eq!(first.last_updated, second.last_updated);
    }

    #[tokio::test]
    async fn get_usage_data_inner_returns_empty_until_usage_access_is_enabled() {
        let claude_dir = TempDir::new().unwrap();
        let codex_dir = TempDir::new().unwrap();
        let now = Local::now();
        let timestamp = now.to_rfc3339();

        write_file(
            &claude_dir.path().join("session.jsonl"),
            &claude_assistant_entry(&timestamp, "claude-sonnet-4-6-20260301", 1_000, 500),
        );

        let mut state = AppState::new();
        state.parser = Arc::new(UsageParser::with_dirs(
            claude_dir.path().to_path_buf(),
            codex_dir.path().to_path_buf(),
        ));

        let payload = get_usage_data_inner(None, &state, "all", "day", 0)
            .await
            .unwrap();

        assert_eq!(
            payload.usage_warning.as_deref(),
            Some("Usage access has not been enabled yet.")
        );
        assert_eq!(payload.total_cost, 0.0);
        assert_eq!(payload.total_tokens, 0);
        assert!(payload.chart_buckets.is_empty());
        assert!(payload.model_breakdown.is_empty());
    }

    #[test]
    fn merge_payloads_orders_by_sort_key_and_merges_duplicate_buckets() {
        let left = payload_with_buckets(vec![
            bucket("Mar 2", "2026-03-02", 1.0),
            bucket("Mar 12", "2026-03-12", 3.0),
        ]);
        let right = payload_with_buckets(vec![
            bucket("Mar 10", "2026-03-10", 2.0),
            bucket("Mar 12", "2026-03-12", 4.0),
        ]);

        let merged = merge_payloads(left, right);
        let labels: Vec<&str> = merged
            .chart_buckets
            .iter()
            .map(|bucket| bucket.label.as_str())
            .collect();

        assert_eq!(labels, vec!["Mar 2", "Mar 10", "Mar 12"]);
        assert_eq!(merged.chart_buckets[2].total, 7.0);
        assert_eq!(merged.session_count, 3);
    }

    #[test]
    fn merge_payloads_combines_model_breakdowns_and_active_blocks() {
        let left = UsagePayload {
            total_cost: 3.0,
            total_tokens: 30,
            session_count: 1,
            input_tokens: 20,
            output_tokens: 10,
            chart_buckets: vec![bucket("9am", "2026-03-15T09:00:00-04:00", 3.0)],
            model_breakdown: vec![model("Fallback", "unknown", 3.0, 30)],
            active_block: Some(ActiveBlock {
                cost: 3.0,
                burn_rate_per_hour: 6.0,
                projected_cost: 15.0,
                is_active: true,
            }),
            five_hour_cost: 3.0,
            from_cache: true,
            ..UsagePayload::default()
        };
        let right = UsagePayload {
            total_cost: 2.0,
            total_tokens: 20,
            session_count: 1,
            input_tokens: 10,
            output_tokens: 10,
            chart_buckets: vec![bucket("9am", "2026-03-15T09:05:00-04:00", 2.0)],
            model_breakdown: vec![model("Fallback", "unknown", 2.0, 20)],
            active_block: Some(ActiveBlock {
                cost: 2.0,
                burn_rate_per_hour: 4.0,
                projected_cost: 10.0,
                is_active: true,
            }),
            five_hour_cost: 2.0,
            ..UsagePayload::default()
        };

        let merged = merge_payloads(left, right);
        let block = merged.active_block.expect("expected merged active block");

        assert_eq!(merged.model_breakdown.len(), 1);
        assert_eq!(merged.model_breakdown[0].cost, 5.0);
        assert_eq!(merged.model_breakdown[0].tokens, 50);
        assert_eq!(block.cost, 5.0);
        assert_eq!(block.burn_rate_per_hour, 10.0);
        assert_eq!(block.projected_cost, 25.0);
        assert_eq!(merged.five_hour_cost, 5.0);
        assert!(!merged.from_cache);
    }

    #[test]
    fn merging_a_remote_payload_updates_agent_tokens_and_shares() {
        use crate::stats::subagent::{ScopeUsageSummary, SubagentStats};
        let scope = |cost: f64, tokens: u64, pct: f64| ScopeUsageSummary {
            cost,
            tokens,
            input_tokens: tokens,
            output_tokens: 0,
            cache_write_5m_tokens: 0,
            cache_write_1h_tokens: 0,
            cache_read_tokens: 0,
            session_count: 1,
            pct_of_total_cost: pct,
            top_models: vec![],
            added_lines: 0,
            removed_lines: 0,
        };
        let local = UsagePayload {
            total_cost: 4.0,
            total_tokens: 400,
            subagent_stats: Some(SubagentStats {
                main: scope(3.0, 300, 75.0),
                subagents: scope(1.0, 100, 25.0),
            }),
            ..UsagePayload::default()
        };
        let remote = UsagePayload {
            total_cost: 6.0,
            total_tokens: 600,
            input_tokens: 50,
            output_tokens: 50,
            cache_read_tokens: 500,
            ..UsagePayload::default()
        };

        let merged = merge_payloads(local, remote);
        let stats = merged.subagent_stats.unwrap();
        assert_eq!(stats.main.tokens, 900);
        assert_eq!(stats.main.cache_read_tokens, 500);
        assert_eq!(
            stats.main.tokens + stats.subagents.tokens,
            merged.total_tokens
        );
        assert!((stats.main.pct_of_total_cost - 90.0).abs() < 1e-9);
        assert!((stats.subagents.pct_of_total_cost - 10.0).abs() < 1e-9);
    }

    #[test]
    fn merge_payloads_marks_mixed_sources_and_combines_warnings() {
        let left = UsagePayload {
            usage_source: UsageSource::Mixed,
            usage_warning: Some(String::from("Claude: fallback one")),
            ..UsagePayload::default()
        };
        let right = UsagePayload {
            usage_source: UsageSource::Parser,
            usage_warning: Some(String::from("Codex: fallback two")),
            ..UsagePayload::default()
        };

        let merged = merge_payloads(left, right);
        assert_eq!(merged.usage_source, UsageSource::Mixed);
        assert_eq!(
            merged.usage_warning.as_deref(),
            Some("Claude: fallback one\nCodex: fallback two")
        );
    }

    #[test]
    fn filter_buckets_to_range_supports_monthly_sort_keys() {
        let mut payload = payload_with_buckets(vec![
            bucket("Dec", "2025-12", 1.0),
            bucket("Jan", "2026-01", 2.0),
            bucket("Feb", "2026-02", 3.0),
        ]);

        filter_buckets_to_range(
            &mut payload,
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 2, 1).unwrap(),
        );

        assert_eq!(payload.chart_buckets.len(), 1);
        assert_eq!(payload.chart_buckets[0].label, "Jan");
        assert_eq!(payload.total_cost, 2.0);
    }

    #[test]
    fn filter_buckets_to_range_keeps_months_that_overlap_the_window() {
        let mut payload = payload_with_buckets(vec![
            bucket("Oct 1", "2025-10-01", 9.0),
            bucket("Oct", "2025-10", 1.5),
            bucket("Nov", "2025-11", 2.5),
        ]);

        filter_buckets_to_range(
            &mut payload,
            NaiveDate::from_ymd_opt(2025, 10, 6).unwrap(),
            NaiveDate::from_ymd_opt(2026, 10, 6).unwrap(),
        );

        let keys: Vec<_> = payload
            .chart_buckets
            .iter()
            .map(|bucket| bucket.sort_key.as_str())
            .collect();
        assert_eq!(keys, vec!["2025-10", "2025-11"]);
        assert_eq!(payload.total_cost, 4.0);
    }

    #[test]
    fn year_period_filters_to_target_year_only() {
        let claude_dir = TempDir::new().unwrap();
        let codex_dir = TempDir::new().unwrap();
        let project_dir = claude_dir.path().join("test-project");
        fs::create_dir_all(&project_dir).unwrap();

        let current_year = Local::now().year();
        let previous_year = current_year - 1;
        let prior_entry = format!(
            r#"{{"type":"assistant","timestamp":"{previous_year}-06-15T10:00:00-04:00","message":{{"model":"claude-opus-4-6","usage":{{"input_tokens":1000,"output_tokens":500}},"stop_reason":"end_turn"}}}}"#
        );
        let current_entry = format!(
            r#"{{"type":"assistant","timestamp":"{current_year}-03-10T10:00:00-04:00","message":{{"model":"claude-sonnet-4-6","usage":{{"input_tokens":1000,"output_tokens":500}},"stop_reason":"end_turn"}}}}"#
        );
        write_file(
            &project_dir.join("session.jsonl"),
            &format!("{prior_entry}\n{current_entry}"),
        );

        let parser = UsageParser::with_dirs(
            claude_dir.path().to_path_buf(),
            codex_dir.path().to_path_buf(),
        );
        let payload = get_provider_data(&parser, "claude", "year", -1).unwrap();

        assert_eq!(payload.period_label, previous_year.to_string());
        assert_eq!(payload.chart_buckets.len(), 1);
        assert_eq!(
            payload.chart_buckets[0].sort_key,
            format!("{previous_year}-06")
        );
        assert_eq!(payload.model_breakdown.len(), 1);
        assert_eq!(payload.model_breakdown[0].model_key, "opus-4-6");
    }

    #[test]
    fn codex_5h_uses_blocks_payload_shape() {
        let claude_dir = TempDir::new().unwrap();
        let codex_dir = TempDir::new().unwrap();
        let now = Local::now();
        let day_dir = codex_dir
            .path()
            .join(now.format("%Y").to_string())
            .join(now.format("%m").to_string())
            .join(now.format("%d").to_string());
        fs::create_dir_all(&day_dir).unwrap();

        let content = format!(
            r#"{{"type":"event_msg","timestamp":"{}","payload":{{"type":"token_count","info":{{"last_token_usage":{{"input_tokens":1000,"output_tokens":500,"reasoning_output_tokens":100,"cached_input_tokens":50}}}}}}}}"#,
            now.to_rfc3339()
        );
        write_file(&day_dir.join("session.jsonl"), &content);

        let parser = UsageParser::with_dirs(
            claude_dir.path().to_path_buf(),
            codex_dir.path().to_path_buf(),
        );
        let payload = get_provider_data(&parser, "codex", "5h", 0).unwrap();

        assert_eq!(
            payload
                .chart_buckets
                .iter()
                .filter(|b| b.total > 0.0)
                .count(),
            1
        );
        assert!(
            payload.active_block.is_some(),
            "codex 5h should treat the current window as live"
        );
        assert!(
            payload.five_hour_cost > 0.0,
            "block payloads should populate 5h cost"
        );
        assert_eq!(payload.usage_source, UsageSource::Parser);
        assert!(
            payload.usage_warning.is_none(),
            "codex 5h should not have a warning when using local parser directly"
        );
    }

    #[test]
    fn five_h_includes_cross_midnight_usage_inside_official_window() {
        let claude_dir = TempDir::new().unwrap();
        let now = Local::now();
        let reset = now + chrono::Duration::hours(1);
        let start = reset - chrono::Duration::hours(5);
        let inside = start + chrono::Duration::minutes(10);
        let outside = start - chrono::Duration::minutes(10);
        let content = format!(
            r#"{{"type":"assistant","timestamp":"{outside}","message":{{"model":"claude-sonnet-4-6-20260301","usage":{{"input_tokens":1000,"output_tokens":500}},"stop_reason":"end_turn"}}}}
{{"type":"assistant","timestamp":"{inside}","message":{{"model":"claude-sonnet-4-6-20260301","usage":{{"input_tokens":2000,"output_tokens":1000}},"stop_reason":"end_turn"}}}}"#,
            outside = outside.to_rfc3339(),
            inside = inside.to_rfc3339(),
        );
        write_file(&claude_dir.path().join("session.jsonl"), &content);

        let parser = UsageParser::with_claude_dir(claude_dir.path().to_path_buf());
        let payload =
            get_provider_data_for_interval(&parser, "claude", "5h", 0, 0, Some(reset)).unwrap();

        assert_eq!(payload.input_tokens, 2000);
        assert!(payload.total_cost > 0.0);
        assert!((payload.five_hour_cost - payload.total_cost).abs() < f64::EPSILON);
    }

    #[test]
    fn claude_day_view_falls_back_to_parser_with_warning() {
        let dir = TempDir::new().unwrap();
        let now = Local::now();
        // Noon anchor: `now - 1h` crosses into yesterday near midnight.
        let ts = now
            .date_naive()
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_local_timezone(Local)
            .unwrap()
            .to_rfc3339();
        let content = format!(
            r#"{{"type":"assistant","timestamp":"{ts}","message":{{"model":"claude-sonnet-4-6-20260301","usage":{{"input_tokens":1000,"output_tokens":500}},"stop_reason":"end_turn"}}}}"#,
        );
        write_file(&dir.path().join("session.jsonl"), &content);

        let parser = UsageParser::with_claude_dir(dir.path().to_path_buf());
        let payload = get_provider_data(&parser, "claude", "day", 0).unwrap();

        assert_eq!(payload.usage_source, UsageSource::Parser);
        assert!(
            payload.usage_warning.is_none(),
            "day view should not have a warning when using local parser directly"
        );
    }

    #[test]
    fn get_provider_data_uses_full_request_cache() {
        let dir = TempDir::new().unwrap();
        let now = Local::now();
        // Noon anchor: `now - 1h` crosses into yesterday near midnight.
        let ts = now
            .date_naive()
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_local_timezone(Local)
            .unwrap()
            .to_rfc3339();
        let content = format!(
            r#"{{"type":"assistant","timestamp":"{ts}","message":{{"model":"claude-sonnet-4-6-20260301","usage":{{"input_tokens":1000,"output_tokens":500}},"stop_reason":"end_turn"}}}}"#,
        );
        write_file(&dir.path().join("session.jsonl"), &content);

        let parser = UsageParser::with_claude_dir(dir.path().to_path_buf());

        let first = get_provider_data(&parser, "claude", "day", 0).unwrap();
        assert!(!first.from_cache, "first request should be computed");

        let second = get_provider_data(&parser, "claude", "day", 0).unwrap();
        assert!(
            second.from_cache,
            "second request should hit the full cache"
        );
    }

    #[test]
    fn known_models_are_kept_until_a_sweep_finds_a_change() {
        let dir = TempDir::new().unwrap();
        let line = |model: &str| {
            format!(
                r#"{{"type":"assistant","timestamp":"2026-03-05T12:00:00+00:00","message":{{"model":"{model}","usage":{{"input_tokens":1,"output_tokens":1}},"stop_reason":"end_turn"}}}}"#,
            )
        };
        write_file(
            &dir.path().join("a.jsonl"),
            &line("claude-sonnet-4-6-20260301"),
        );
        let parser = UsageParser::with_claude_dir(dir.path().to_path_buf());
        let keys = |models: &[KnownModel]| {
            models
                .iter()
                .map(|m| m.model_key.clone())
                .collect::<Vec<_>>()
        };
        let first = local_known_models(&parser, "claude");
        assert_eq!(first.len(), 1);

        // Not seen until a sweep finds the change: the list is reused.
        write_file(
            &dir.path().join("a.jsonl"),
            &format!(
                "{}
{}",
                line("claude-sonnet-4-6-20260301"),
                line("claude-opus-4-6-20260301")
            ),
        );
        let again = local_known_models(&parser, "claude");
        assert!(Arc::ptr_eq(&first, &again), "served from the cache");

        assert!(parser.invalidate_if_changed(), "guard: the sweep sees it");
        let after = local_known_models(&parser, "claude");
        assert_eq!(after.len(), 2, "recomputed: {:?}", keys(&after));
    }

    #[test]
    fn provider_totals_skip_the_extras_and_never_fill_the_full_key() {
        let dir = TempDir::new().unwrap();
        // Already past, yet today: the current day ends now.
        let now = Local::now();
        let midnight = now
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .and_then(|t| t.and_local_timezone(Local).earliest())
            .unwrap();
        let ts = (now - chrono::Duration::seconds(1))
            .max(midnight)
            .to_rfc3339();
        let line = |ts: &str| {
            format!(
                r#"{{"type":"assistant","timestamp":"{ts}","message":{{"model":"claude-sonnet-4-6-20260301","usage":{{"input_tokens":1000,"output_tokens":500}},"stop_reason":"end_turn"}}}}"#,
            )
        };
        write_file(&dir.path().join("session.jsonl"), &line(&ts));
        write_file(
            &dir.path().join("older.jsonl"),
            &line("2026-01-05T12:00:00+00:00"),
        );
        let parser = UsageParser::with_claude_dir(dir.path().to_path_buf());

        let totals = get_provider_totals(&parser, "claude", "day", 0).unwrap();
        assert!(
            totals.total_cost > 0.0,
            "guard: the fixture has usage today"
        );
        assert!(!totals.has_earlier_data, "not computed for the totals");
        assert!(totals.change_stats.is_none(), "no local stats");
        assert!(
            get_provider_totals(&parser, "claude", "day", 0)
                .unwrap()
                .from_cache
        );

        let full = get_provider_data(&parser, "claude", "day", 0).unwrap();
        assert!(
            !full.from_cache,
            "the totals did not stand in for the full payload"
        );
        assert!(full.has_earlier_data);
        assert!((full.total_cost - totals.total_cost).abs() < 1e-9);
    }

    #[test]
    fn period_mode_cache_keys_separate_modes_and_rolling_generations() {
        for period in ["day", "week", "month", "year"] {
            for offset in [0, -1] {
                let to_date = usage_cache_tags_for_mode(period, offset, 1, None, false);
                let rolling = usage_cache_tags_for_mode(period, offset, 1, None, true);
                assert_ne!(to_date, rolling);
                assert_ne!(
                    rolling,
                    usage_cache_tags_for_mode(period, offset, 2, None, true)
                );
            }
        }
        assert_eq!(
            usage_cache_tags_for_mode("5h", 0, 1, None, false),
            usage_cache_tags_for_mode("5h", 0, 1, None, true)
        );
    }

    #[test]
    fn five_hour_key_follows_generation_and_official_reset() {
        // A rolling 5h window moves with the clock, so it is recomputed once
        // per refresh (generation); any 5h view whenever the official window
        // rolls (reset): the date alone misses a same-day roll.
        let reset_a = Local::now() + chrono::Duration::hours(1);
        let reset_b = reset_a + chrono::Duration::minutes(1);
        let key = |period: &str, generation: u64, reset: Option<chrono::DateTime<Local>>| {
            final_usage_cache_key_with_reset("claude", period, 0, generation, reset)
        };

        assert_ne!(
            key("5h", 1, None),
            key("5h", 2, None),
            "a rolling 5h key must change with the generation"
        );
        let passed = Local::now() - chrono::Duration::minutes(1);
        assert_ne!(key("5h", 1, Some(passed)), key("5h", 2, Some(passed)));
        assert_eq!(
            key("5h", 1, Some(reset_a)),
            key("5h", 2, Some(reset_a)),
            "a reset still ahead pins the window: one view across samples"
        );
        assert_ne!(
            key("5h", 1, Some(reset_a)),
            key("5h", 1, Some(reset_b)),
            "5h key must change with the official reset"
        );
        // 08:49:59.8 from one source, 08:50:00.2 from another.
        let minute = reset_a.with_second(0).unwrap().with_nanosecond(0).unwrap();
        let jitter = chrono::Duration::milliseconds(200);
        assert_eq!(
            key("5h", 1, Some(minute - jitter)),
            key("5h", 1, Some(minute + jitter)),
            "to the minute"
        );

        // Today's hourly chart runs to the current hour; past days stay put.
        let hour_tag = format!(":h{}", Local::now().hour());
        assert!(key("day", 1, None).ends_with(&hour_tag));
        assert!(!final_usage_cache_key("claude", "day", -1, 1).contains(":h"));

        // Day-granular periods keep reusable keys, disk entries included.
        for period in ["day", "week", "month", "year"] {
            assert_eq!(
                key(period, 1, None),
                key(period, 2, Some(reset_a)),
                "{period} key must ignore the generation and the reset"
            );
        }

        // Inner `full:` keys must carry the same tags, or an outer miss after a
        // new generation / reset would still hit a stale inner entry.
        for (generation, reset) in [(1, None), (2, Some(reset_a))] {
            let tags = usage_cache_tags_with_reset("5h", 0, generation, reset);
            assert!(key("5h", generation, reset).ends_with(&tags));
            assert!(
                full_usage_cache_key_with_reset("claude", "5h", 0, generation, reset)
                    .ends_with(&tags)
            );
        }
        let day_tags = usage_cache_tags("day", 0, 1);
        assert!(full_usage_cache_key("claude", "day", 0, 2).ends_with(&day_tags));
        assert!(final_usage_cache_key("claude", "day", 0, 2).ends_with(&day_tags));
    }

    #[test]
    fn a_reused_five_hour_view_brings_its_burn_rate_up_to_now() {
        let mut payload = UsagePayload {
            active_block: Some(ActiveBlock {
                cost: 10.0,
                burn_rate_per_hour: 10.0,
                projected_cost: 50.0,
                is_active: true,
            }),
            ..UsagePayload::default()
        };
        rebase_burn_rate(&mut payload, Local::now() - chrono::Duration::hours(2));
        let block = payload.active_block.unwrap();
        assert!((block.burn_rate_per_hour - 5.0).abs() < 0.01, "{block:?}");
        assert!((block.projected_cost - 25.0).abs() < 0.05);
    }

    /// Lines appended today drop the views that count their integration and
    /// reach today; the other providers' and the earlier periods' stay.
    #[test]
    fn an_append_clears_only_the_views_it_can_reach() {
        let appends = LogAppends {
            integrations: vec![UsageIntegrationId::Claude],
            since: Local::now().date_naive(),
        };
        let stale = |key: String| {
            let on_disk = key.replace([':', '+'], "_");
            let stale = view_built_on_appended_logs(&key, &appends);
            assert_eq!(view_built_on_appended_logs(&on_disk, &appends), stale);
            stale
        };
        assert!(stale(final_usage_cache_key("claude", "day", 0, 0)));
        assert!(stale(final_usage_cache_key("all", "month", 0, 0)));
        assert!(stale(final_usage_cache_key("claude+kimi", "5h", 0, 3)));
        assert!(stale(full_usage_cache_key("claude", "year", 0, 0)));
        assert!(!stale(final_usage_cache_key("codex", "day", 0, 0)));
        assert!(!stale(final_usage_cache_key("cursor+kimi", "week", 0, 0)));
        assert!(!stale(final_usage_cache_key("claude", "day", -1, 0)));
        assert!(!stale(final_usage_cache_key("all", "month", -2, 0)));
        assert!(stale("sentinel".to_string()), "an unknown shape is dropped");
    }

    #[test]
    fn usage_payload_cache_version_follows_pricing_table() {
        assert_eq!(
            USAGE_PAYLOAD_CACHE_VERSION,
            crate::usage::pricing::PRICING_VERSION
        );
        let key = final_usage_cache_key("all", "day", 0, 0);
        assert!(
            key.contains(USAGE_PAYLOAD_CACHE_VERSION),
            "disk cache key must include pricing version, got {key}"
        );
    }

    #[test]
    fn view_keys_carry_the_chart_semantics_tag() {
        // Bumped when a view's content changes for unchanged logs (v3: the
        // project chart splits archived hours by project; v4: Claude cost by
        // log root), so persisted views built before it are not served.
        let key = final_usage_cache_key("claude", "month", -1, 0);
        assert!(key.contains(":period-v4"), "got {key}");
        let (ids, period, _) = parse_view_key(&key).expect("parses");
        assert_eq!(period, "month");
        assert_eq!(ids, vec![UsageIntegrationId::Claude]);
        assert!(!final_usage_cache_key("claude", "5h", 0, 0).contains(":period-v"));
    }

    fn claude_entry_in_project(cwd: &str, ts: &str, request: &str, input_tokens: u64) -> String {
        format!(
            r#"{{"type":"assistant","cwd":"{cwd}","sessionId":"s-{request}","timestamp":"{ts}","requestId":"{request}","message":{{"id":"{request}","model":"claude-sonnet-4-5","role":"assistant","content":[],"usage":{{"input_tokens":{input_tokens},"output_tokens":10}}}}}}"#
        )
    }

    #[test]
    fn project_chart_matches_the_model_chart_across_the_archive_frontier() {
        // Yesterday, whole: no midnight, month-start or time-zone edge.
        let day = Local::now().date_naive() - chrono::Duration::days(1);
        let logs = TempDir::new().unwrap();
        let app_data = TempDir::new().unwrap();
        let alpha = logs.path().join("alpha.jsonl");
        let beta = logs.path().join("beta.jsonl");
        let line = |cwd: &str, hour: u32, request: &str, tokens: u64| {
            claude_entry_in_project(cwd, &local_timestamp(day, hour), request, tokens)
        };
        write_file(
            &alpha,
            &[
                line("/nonexistent/alpha", 10, "a10", 1000),
                line("/nonexistent/alpha", 11, "a11", 2000),
                line("/nonexistent/alpha", 12, "a12", 3000),
            ]
            .join("\n"),
        );
        let beta_10 = line("/nonexistent/beta", 10, "b10", 4000);
        write_file(
            &beta,
            &[beta_10.clone(), line("/nonexistent/beta", 11, "b11", 5000)].join("\n"),
        );

        // Archive hours 10 and 11 from the logs as they are, then delete
        // beta's 11:00 row: that share of hour 11 is left only in the archive.
        let parser = UsageParser::with_claude_dir(logs.path().to_path_buf());
        let entries: Vec<ParsedEntry> = parser
            .load_entry_parts("claude", None)
            .iter()
            .flat_map(|(part, _)| part.entries.iter().cloned())
            .collect();
        let archive = crate::usage::archive::ArchiveManager::new(app_data.path());
        assert!(archive.archive_completed_hours(&entries, "local:claude", "claude", day, 12) > 0);
        write_file(&beta, &beta_10);

        let parser = UsageParser::with_claude_dir(logs.path().to_path_buf());
        parser.set_archive(crate::usage::archive::ArchiveManager::new(app_data.path()));
        let payload = get_provider_data(&parser, "claude", "day", -1).unwrap();
        let projects = payload
            .project_chart_buckets
            .as_ref()
            .expect("logs carry a working directory");

        // Bar by bar, the project chart adds up to the model chart (which
        // also pads the empty hours).
        let mut drawn = 0;
        for bar in &payload.chart_buckets {
            let tokens: u64 = bar.segments.iter().map(|s| s.tokens).sum();
            match projects.iter().find(|p| p.sort_key == bar.sort_key) {
                Some(project) => {
                    drawn += 1;
                    let project_tokens: u64 = project.segments.iter().map(|s| s.tokens).sum();
                    assert!((project.total - bar.total).abs() < 1e-9, "{}", bar.sort_key);
                    assert_eq!(project_tokens, tokens, "{}", bar.sort_key);
                }
                None => assert_eq!((bar.total, tokens), (0.0, 0), "{}", bar.sort_key),
            }
        }
        assert_eq!(drawn, projects.len());
        assert_eq!(drawn, 3);
        let project_total: f64 = projects.iter().map(|p| p.total).sum();
        let project_tokens: u64 = projects
            .iter()
            .flat_map(|p| &p.segments)
            .map(|s| s.tokens)
            .sum();
        assert!((project_total - payload.total_cost).abs() < 1e-9);
        assert_eq!(project_tokens, payload.total_tokens);

        // The archived hours are split by project; only the deleted row is
        // "No project".
        let hour = |h: u32| -> HashMap<&str, u64> {
            let key = crate::usage::device_aggregation::bucket_key_for_local(
                &day.and_hms_opt(h, 0, 0)
                    .unwrap()
                    .and_local_timezone(Local)
                    .unwrap(),
                "day",
            );
            projects
                .iter()
                .find(|p| p.sort_key == key)
                .map(|p| {
                    p.segments
                        .iter()
                        .map(|s| (s.model.as_str(), s.tokens))
                        .collect()
                })
                .unwrap_or_default()
        };
        assert_eq!(hour(10), HashMap::from([("alpha", 1010), ("beta", 4010)]));
        assert_eq!(
            hour(11),
            HashMap::from([("alpha", 2010), ("No project", 5010)])
        );
        assert_eq!(hour(12), HashMap::from([("alpha", 3010)]));
    }

    #[test]
    fn claude_view_breaks_cost_down_by_root_across_the_archive_frontier() {
        use crate::usage::integrations::{ClaudeRoot, ClaudeRootKind};
        // Yesterday, whole: no midnight, month-start or time-zone edge.
        let day = Local::now().date_naive() - chrono::Duration::days(1);
        let today = day + chrono::Duration::days(1);
        let (a, b) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let codex = TempDir::new().unwrap();
        let app_data = TempDir::new().unwrap();
        let line = |model: &str, date: NaiveDate, hour: u32, request: &str, tokens: u64| {
            claude_entry_in_project(
                "/nonexistent/p",
                &local_timestamp(date, hour),
                request,
                tokens,
            )
            .replace("claude-sonnet-4-5", model)
        };
        let sonnet = "claude-sonnet-4-5";
        write_file(
            &a.path().join("a.jsonl"),
            &[
                line(sonnet, day, 10, "a10", 1000),
                line(sonnet, day, 11, "a11", 2000),
                line(sonnet, day, 12, "a12", 3000),
            ]
            .join(
                "
",
            ),
        );
        write_file(
            &b.path().join("b.jsonl"),
            &[
                line(sonnet, day, 10, "b10", 4000),
                line(sonnet, day, 11, "b11", 5000),
                // Another provider's model through Claude Code: out of the tab.
                line("kimi-for-coding", day, 12, "b12", 6000),
                // Outside the period.
                line(sonnet, today, 1, "b-today", 7000),
            ]
            .join(
                "
",
            ),
        );
        let roots = || {
            vec![
                ClaudeRoot::new(a.path().to_path_buf(), ClaudeRootKind::Root),
                ClaudeRoot::new(b.path().to_path_buf(), ClaudeRootKind::Root),
            ]
        };

        // Archive hours 10 and 11: their log rows then stand behind archive rows.
        let parser = UsageParser::with_claude_roots(roots(), codex.path().to_path_buf());
        let entries: Vec<ParsedEntry> = parser
            .load_entry_parts("claude", None)
            .iter()
            .flat_map(|(part, _)| part.entries.iter().cloned())
            .collect();
        let archive = crate::usage::archive::ArchiveManager::new(app_data.path());
        assert!(archive.archive_completed_hours(&entries, "local:claude", "claude", day, 12) > 0);

        let parser = UsageParser::with_claude_roots(roots(), codex.path().to_path_buf());
        parser.set_archive(crate::usage::archive::ArchiveManager::new(app_data.path()));
        let payload = get_provider_data(&parser, "claude", "day", -1).unwrap();
        let profiles = payload.profile_stats.expect("two roots have usage");
        let summary: Vec<(String, u64, u32)> = profiles
            .iter()
            .map(|p| (p.paths.concat(), p.tokens, p.session_count))
            .collect();
        let dir = |d: &TempDir| d.path().to_string_lossy().into_owned();
        // Each line adds 10 output tokens; b costs more, so it comes first.
        assert_eq!(summary, [(dir(&b), 9020, 2), (dir(&a), 6030, 3)]);
        assert!(profiles.iter().all(|p| p.kind == ClaudeRootKind::Root));

        // Other views have no profile breakdown. (`all` takes the same
        // several-integrations path as `claude+codex`.)
        for provider in ["codex", "claude+codex"] {
            let payload = get_provider_data(&parser, provider, "day", -1).unwrap();
            assert!(payload.profile_stats.is_none(), "{provider}");
        }
    }

    fn fold_state(
        app: &std::path::Path,
        codex: &std::path::Path,
        roots: Vec<crate::usage::integrations::ClaudeRoot>,
    ) -> crate::commands::AppState {
        let mut state = crate::commands::AppState::new();
        state.parser =
            std::sync::Arc::new(UsageParser::with_claude_roots(roots, codex.to_path_buf()));
        state
            .parser
            .set_archive(crate::usage::archive::ArchiveManager::new(app));
        state
    }

    fn fold_root(p: &std::path::Path) -> crate::usage::integrations::ClaudeRoot {
        crate::usage::integrations::ClaudeRoot::new(
            p.to_path_buf(),
            crate::usage::integrations::ClaudeRootKind::Root,
        )
    }

    fn fold_horizon(day: chrono::NaiveDate) -> chrono::DateTime<Local> {
        day.and_hms_opt(12, 30, 0)
            .unwrap()
            .and_local_timezone(Local)
            .unwrap()
    }

    fn fold_line(day: chrono::NaiveDate, h: u32, r: &str, t: u64) -> String {
        claude_entry_in_project("/nonexistent/p", &local_timestamp(day, h), r, t)
    }

    fn fold_total(state: &crate::commands::AppState) -> u64 {
        get_provider_data(&state.parser, "claude", "day", -1)
            .unwrap()
            .total_tokens
    }

    #[test]
    fn a_renamed_claude_root_is_not_folded_again() {
        let day = Local::now().date_naive() - chrono::Duration::days(1);
        let (d, codex, app) = (
            TempDir::new().unwrap(),
            TempDir::new().unwrap(),
            TempDir::new().unwrap(),
        );
        let (a, b, b2) = (
            d.path().join("a/projects"),
            d.path().join("b/projects"),
            d.path().join("b2/projects"),
        );
        for x in [&a, &b] {
            std::fs::create_dir_all(x).unwrap();
        }
        write_file(&a.join("a.jsonl"), &fold_line(day, 10, "a10", 1000));
        write_file(&b.join("b.jsonl"), &fold_line(day, 10, "b10", 4000));
        let state = fold_state(app.path(), codex.path(), vec![fold_root(&a), fold_root(&b)]);
        crate::archive_local_usage(&state, fold_horizon(day));
        let before = fold_total(&state);
        std::fs::rename(d.path().join("b"), d.path().join("b2")).unwrap();
        state.parser.set_claude_roots(vec![fold_root(&a)]);
        crate::reconcile_claude_roots(&state).unwrap();
        state
            .parser
            .set_claude_roots(vec![fold_root(&a), fold_root(&b2)]);
        crate::reconcile_claude_roots(&state).unwrap();
        assert_eq!(before, fold_total(&state));
    }

    #[test]
    #[cfg(unix)]
    fn a_claude_root_reached_by_another_path_is_not_folded_again() {
        let day = Local::now().date_naive() - chrono::Duration::days(1);
        let (d, codex, app) = (
            TempDir::new().unwrap(),
            TempDir::new().unwrap(),
            TempDir::new().unwrap(),
        );
        let (a, b, l) = (
            d.path().join("a/projects"),
            d.path().join("b/projects"),
            d.path().join("link/projects"),
        );
        for x in [&a, &b] {
            std::fs::create_dir_all(x).unwrap();
        }
        std::os::unix::fs::symlink(d.path().join("b"), d.path().join("link")).unwrap();
        write_file(&a.join("a.jsonl"), &fold_line(day, 10, "a10", 1000));
        write_file(&b.join("b.jsonl"), &fold_line(day, 10, "b10", 4000));
        let state = fold_state(app.path(), codex.path(), vec![fold_root(&a), fold_root(&l)]);
        crate::archive_local_usage(&state, fold_horizon(day));
        let before = fold_total(&state);
        state
            .parser
            .set_claude_roots(vec![fold_root(&a), fold_root(&b)]);
        crate::reconcile_claude_roots(&state).unwrap();
        assert_eq!(before, fold_total(&state));
    }

    #[test]
    #[cfg(unix)]
    fn a_claude_root_that_cannot_be_read_is_folded_once_it_can() {
        use std::os::unix::fs::PermissionsExt;
        let day = Local::now().date_naive() - chrono::Duration::days(1);
        let (d, codex, app) = (
            TempDir::new().unwrap(),
            TempDir::new().unwrap(),
            TempDir::new().unwrap(),
        );
        let (a, b) = (d.path().join("a/projects"), d.path().join("b/projects"));
        for x in [&a, &b] {
            std::fs::create_dir_all(x).unwrap();
        }
        write_file(&a.join("a.jsonl"), &fold_line(day, 10, "a10", 1000));
        write_file(&b.join("b.jsonl"), &fold_line(day, 10, "b10", 4000));
        let state = fold_state(app.path(), codex.path(), vec![fold_root(&a)]);
        crate::archive_local_usage(&state, fold_horizon(day));
        std::fs::set_permissions(&b, std::fs::Permissions::from_mode(0o000)).unwrap();
        state
            .parser
            .set_claude_roots(vec![fold_root(&a), fold_root(&b)]);
        crate::reconcile_claude_roots(&state).unwrap();
        std::fs::set_permissions(&b, std::fs::Permissions::from_mode(0o755)).unwrap();
        // relaunch
        let state = fold_state(app.path(), codex.path(), vec![fold_root(&a), fold_root(&b)]);
        crate::reconcile_claude_roots(&state).unwrap();
        assert_eq!(fold_total(&state), 1010 + 4010);
    }

    #[test]
    fn a_claude_root_added_later_has_its_archived_hours_folded_in_once() {
        use crate::usage::integrations::{ClaudeRoot, ClaudeRootKind};
        let day = Local::now().date_naive() - chrono::Duration::days(1);
        let (a, b) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let codex = TempDir::new().unwrap();
        let app_data = TempDir::new().unwrap();
        let line = |hour: u32, request: &str, tokens: u64| {
            claude_entry_in_project(
                "/nonexistent/p",
                &local_timestamp(day, hour),
                request,
                tokens,
            )
        };
        write_file(
            &a.path().join("a.jsonl"),
            &[line(10, "a10", 1000), line(11, "a11", 2000)].join("\n"),
        );
        write_file(
            &b.path().join("b.jsonl"),
            &[
                line(10, "b10", 4000),
                line(11, "b11", 5000),
                line(12, "b12", 6000),
                // The same request as a's: counted once, as a's.
                line(10, "a10", 1000),
            ]
            .join("\n"),
        );
        let root = |dir: &TempDir| ClaudeRoot::new(dir.path().to_path_buf(), ClaudeRootKind::Root);
        let mut state = crate::commands::AppState::new();
        state.parser = std::sync::Arc::new(UsageParser::with_claude_roots(
            vec![root(&a)],
            codex.path().to_path_buf(),
        ));
        state
            .parser
            .set_archive(crate::usage::archive::ArchiveManager::new(app_data.path()));
        let archive = state.parser.archive().unwrap();
        let total = |state: &crate::commands::AppState| {
            get_provider_data(&state.parser, "claude", "day", -1)
                .unwrap()
                .total_tokens
        };
        // Each line adds 10 output tokens.
        let (a_all, b_own) = (3020, 15030);

        // The first check takes a as held; then hours 10 and 11 are archived.
        assert_eq!(crate::reconcile_claude_roots(&state), Ok(false));
        let rows: Vec<ParsedEntry> = state
            .parser
            .load_entry_parts("claude", None)
            .iter()
            .flat_map(|(part, _)| part.entries.iter().cloned())
            .collect();
        assert!(archive.archive_completed_hours(&rows, "local:claude", "claude", day, 12) > 0);
        assert_eq!(total(&state), a_all);

        // b added: its archived hours (10, 11) were lost to the archive rows.
        assert!(state.parser.set_claude_roots(vec![root(&a), root(&b)]));
        assert_eq!(
            total(&state),
            a_all + 6010,
            "only b's live hour 12 counts yet"
        );
        let (snapshot, version) = (
            state.parser.snapshot_generation(),
            state.parser.data_version("claude"),
        );
        assert_eq!(crate::reconcile_claude_roots(&state), Ok(true));
        // Nothing built before the fold may be cached after it.
        assert_ne!(state.parser.snapshot_generation(), snapshot);
        assert_ne!(state.parser.data_version("claude"), version);
        assert_eq!(total(&state), a_all + b_own);
        // The project chart takes the folded hours from their log rows as a
        // whole: nothing left as "No project", nothing scaled down.
        let payload = get_provider_data(&state.parser, "claude", "day", -1).unwrap();
        let segments: Vec<_> = payload
            .project_chart_buckets
            .as_ref()
            .expect("logs carry a working directory")
            .iter()
            .flat_map(|bar| &bar.segments)
            .collect();
        assert_eq!(
            segments.iter().map(|s| s.tokens).sum::<u64>(),
            a_all + b_own
        );
        assert!(
            segments.iter().all(|s| s.model != "No project"),
            "{segments:?}"
        );
        // Once only.
        assert_eq!(crate::reconcile_claude_roots(&state), Ok(false));
        assert_eq!(total(&state), a_all + b_own);
        let frontier = archive.frontier("local:claude").unwrap();
        assert_eq!(
            (frontier.date, frontier.hour),
            (day, 11),
            "a fold never moves the frontier"
        );

        // b removed: the archive keeps its folded hours, not its live hour 12.
        assert!(state.parser.set_claude_roots(vec![root(&a)]));
        assert_eq!(crate::reconcile_claude_roots(&state), Ok(false));
        assert_eq!(total(&state), a_all + b_own - 6010);
        // Hour 12 is archived without b (a logged nothing that hour).
        let idle_12 = ParsedEntry {
            timestamp: local_timestamp(day, 12).parse().unwrap(),
            input_tokens: 0,
            output_tokens: 0,
            ..rows[0].clone()
        };
        archive.archive_completed_hours(&[idle_12], "local:claude", "claude", day, 13);
        assert_eq!(archive.frontier("local:claude").unwrap().hour, 12);

        // b back: only hour 12, archived without it, is folded.
        assert!(state.parser.set_claude_roots(vec![root(&a), root(&b)]));
        assert_eq!(crate::reconcile_claude_roots(&state), Ok(true));
        assert_eq!(total(&state), a_all + b_own);
    }

    #[test]
    fn the_periodic_archive_folds_an_added_root_even_with_nothing_new_to_archive() {
        use crate::usage::integrations::{ClaudeRoot, ClaudeRootKind};
        let day = Local::now().date_naive() - chrono::Duration::days(1);
        let (a, b) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let codex = TempDir::new().unwrap();
        let app_data = TempDir::new().unwrap();
        let line = |hour: u32, request: &str, tokens: u64| {
            claude_entry_in_project(
                "/nonexistent/p",
                &local_timestamp(day, hour),
                request,
                tokens,
            )
        };
        write_file(&a.path().join("a.jsonl"), &line(10, "a10", 1000));
        write_file(&b.path().join("b.jsonl"), &line(10, "b10", 4000));
        let root = |dir: &TempDir| ClaudeRoot::new(dir.path().to_path_buf(), ClaudeRootKind::Root);
        let mut state = crate::commands::AppState::new();
        state.parser = std::sync::Arc::new(UsageParser::with_claude_roots(
            vec![root(&a)],
            codex.path().to_path_buf(),
        ));
        state
            .parser
            .set_archive(crate::usage::archive::ArchiveManager::new(app_data.path()));
        let horizon = day
            .and_hms_opt(11, 30, 0)
            .unwrap()
            .and_local_timezone(Local)
            .unwrap();
        crate::archive_local_usage(&state, horizon);
        let archive = state.parser.archive().unwrap();
        assert_eq!(archive.frontier("local:claude").unwrap().hour, 10);

        // Hour 10 is archived already: the archive is up to date for 11:30.
        assert!(state.parser.set_claude_roots(vec![root(&a), root(&b)]));
        crate::archive_local_usage(&state, horizon);
        let keys = [root(&a).key(), root(&b).key()];
        assert_eq!(archive.plan_claude_roots(&keys), Ok(None), "b was folded");
        let total = get_provider_data(&state.parser, "claude", "day", -1)
            .unwrap()
            .total_tokens;
        assert_eq!(total, 1010 + 4010);
    }

    #[test]
    fn project_chart_keeps_each_integrations_archive_inside_a_mid_hour_period() {
        // Claude keeps its logs behind its archive rows; Codex's logs are
        // gone, so its archive rows stand alone. The period starts and ends
        // inside archived hours.
        let day = Local::now().date_naive() - chrono::Duration::days(1);
        let at = |h: u32, m: u32| {
            day.and_hms_opt(h, m, 0)
                .unwrap()
                .and_local_timezone(Local)
                .unwrap()
        };
        let claude = TempDir::new().unwrap();
        let codex = TempDir::new().unwrap();
        let app_data = TempDir::new().unwrap();
        let alpha = |h: u32, m: u32, request: &str, tokens: u64| {
            claude_entry_in_project(
                "/nonexistent/alpha",
                &at(h, m).to_rfc3339(),
                request,
                tokens,
            )
        };
        write_file(
            &claude.path().join("alpha.jsonl"),
            &[
                alpha(10, 10, "a1", 1000),
                alpha(10, 50, "a2", 2000),
                alpha(11, 10, "a3", 3000),
                alpha(11, 50, "a4", 4000),
                alpha(12, 10, "a5", 5000),
            ]
            .join("\n"),
        );
        let codex_log = codex
            .path()
            .join(day.format("%Y").to_string())
            .join(day.format("%m").to_string())
            .join(day.format("%d").to_string())
            .join("session.jsonl");
        write_file(
            &codex_log,
            &[
                codex_token_count_entry(&at(10, 20).to_rfc3339(), "gpt-5.4", 600, 0),
                codex_token_count_entry(&at(11, 20).to_rfc3339(), "gpt-5.4", 700, 0),
            ]
            .join("\n"),
        );

        let parser =
            UsageParser::with_dirs(claude.path().to_path_buf(), codex.path().to_path_buf());
        let archive = crate::usage::archive::ArchiveManager::new(app_data.path());
        for (provider, source) in [("claude", "local:claude"), ("codex", "local:codex")] {
            let entries: Vec<ParsedEntry> = parser
                .load_entry_parts(provider, None)
                .iter()
                .flat_map(|(part, _)| part.entries.iter().cloned())
                .collect();
            assert!(archive.archive_completed_hours(&entries, source, provider, day, 12) > 0);
        }
        fs::remove_file(&codex_log).unwrap();

        let parser =
            UsageParser::with_dirs(claude.path().to_path_buf(), codex.path().to_path_buf());
        parser.set_archive(crate::usage::archive::ArchiveManager::new(app_data.path()));
        let bounds = PeriodBounds::from_range(at(10, 30), at(11, 30), String::new());
        let mut payload = UsagePayload::default();
        attach_local_stats(&parser, &mut payload, "claude+codex", "day", &bounds);

        // What the model chart counts: the rows in the period, the 11:00
        // archive rows whole and the 10:00 ones not at all.
        let in_period: Vec<ParsedEntry> = parser
            .load_entry_parts("claude+codex", Some(bounds.start))
            .iter()
            .flat_map(|(part, _)| part.entries.iter().cloned())
            .filter(|e| bounds.contains_timestamp(e.timestamp))
            .collect();
        let codex_tokens: u64 = in_period
            .iter()
            .filter(|e| e.model.starts_with("gpt"))
            .map(|e| e.total_tokens())
            .sum();
        assert!(
            codex_tokens > 0,
            "Codex's 11:00 archive row is in the period"
        );
        let segments: Vec<_> = payload
            .project_chart_buckets
            .as_ref()
            .expect("Claude logs carry a working directory")
            .iter()
            .flat_map(|b| &b.segments)
            .collect();
        let cost: f64 = segments.iter().map(|s| s.cost).sum();
        let tokens: u64 = segments.iter().map(|s| s.tokens).sum();
        let model_cost: f64 = in_period.iter().map(|e| e.cost_usd()).sum();
        assert!((cost - model_cost).abs() < 1e-9);
        assert_eq!(
            tokens,
            in_period.iter().map(|e| e.total_tokens()).sum::<u64>()
        );
        // Claude's whole 11:00 hour comes from its logs, the half after the
        // period's end included; Codex's archive row stays "No project".
        let tokens_of = |name: &str| -> u64 {
            segments
                .iter()
                .filter(|s| s.model == name)
                .map(|s| s.tokens)
                .sum()
        };
        assert_eq!(tokens_of("alpha"), 3010 + 4010);
        assert_eq!(tokens_of("No project"), codex_tokens);
    }

    #[test]
    fn inner_full_cache_misses_stale_date_and_5h_bucket() {
        let dir = TempDir::new().unwrap();
        let parser = UsageParser::with_claude_dir(dir.path().to_path_buf());
        let stale = UsagePayload {
            total_cost: 99.0,
            ..UsagePayload::default()
        };

        // Pre-fix inner key (no date_tag): must not be served as "today".
        parser.store_cache(
            &format!("full:{USAGE_PAYLOAD_CACHE_VERSION}:claude:day:0"),
            stale.clone(),
        );
        let day = get_provider_data(&parser, "claude", "day", 0).unwrap();
        assert!(
            !day.from_cache,
            "full: key without date_tag must miss after a date rollover"
        );
        assert_ne!(day.total_cost, 99.0);

        // A 5h entry from an earlier refresh generation must not be reused.
        parser.store_cache(&full_usage_cache_key("claude", "5h", 0, 1), stale);
        let five = get_provider_data_for_interval(&parser, "claude", "5h", 0, 2, None).unwrap();
        assert!(
            !five.from_cache,
            "full: key from an earlier 5h generation must miss"
        );
        assert_ne!(five.total_cost, 99.0);
    }

    #[test]
    fn clearing_usage_view_cache_keeps_provider_cache_entries() {
        let dir = TempDir::new().unwrap();
        let parser = UsageParser::with_claude_dir(dir.path().to_path_buf());
        let full_key = full_usage_cache_key("claude", "day", 0, 0);
        let final_key = final_usage_cache_key("claude", "day", 0, 0);

        parser.store_cache(&full_key, UsagePayload::default());
        parser.store_cache(&final_key, UsagePayload::default());

        parser.clear_payload_cache_prefix("usage-view:");

        assert!(
            parser.check_cache(&full_key).is_some(),
            "provider cache should survive usage-view invalidation"
        );
        assert!(
            parser.check_cache(&final_key).is_none(),
            "usage-view cache should be removed by prefix invalidation"
        );
    }

    #[test]
    fn a_multi_provider_load_reuses_each_providers_cached_load() {
        let dir = TempDir::new().unwrap();
        let (claude_dir, codex_dir) = (dir.path().join("claude"), dir.path().join("codex"));
        fs::create_dir_all(&codex_dir).unwrap();
        let today = Local::now().date_naive();
        // Anchor the fixture to the day being queried rather than to `now`:
        // a `now - 1h` timestamp falls on the previous day between 00:00 and
        // 01:00 local time, and the `since = today` filter would drop it.
        let ts = local_timestamp(today, 10);
        let content = format!(
            r#"{{"type":"assistant","timestamp":"{ts}","message":{{"model":"claude-sonnet-4-6-20260301","usage":{{"input_tokens":2000,"output_tokens":800}},"stop_reason":"end_turn"}}}}"#,
        );
        let session = claude_dir.join("session.jsonl");
        write_file(&session, &content);
        let parser = UsageParser::with_dirs(claude_dir, codex_dir);

        // The Claude chart of a `claude+codex` view loads first.
        let claude = parser.load_entries_cached("claude", Some(today));
        assert_eq!(claude.entries.len(), 1);
        fs::remove_file(&session).unwrap();

        // The view's stats take that load as it was, not the logs again.
        let merged = parser.load_entries_cached("claude+codex", Some(today));
        assert_eq!(merged.entries.len(), 1);
        assert_eq!(merged.reports.len(), 2, "one report per integration");
    }

    #[test]
    fn change_stats_populated_on_provider_payload() {
        // Create a Claude session with an Edit tool_use
        let dir = TempDir::new().unwrap();
        let target_date = Local::now().date_naive() - chrono::Duration::days(1);
        let ts = local_timestamp(target_date, 10);
        let content = format!(
            r#"{{"type":"assistant","timestamp":"{ts}","requestId":"req_1","message":{{"id":"msg_1","model":"claude-opus-4-6-20260301","role":"assistant","content":[{{"type":"tool_use","id":"tu_1","name":"Edit","input":{{"file_path":"src/main.rs","old_string":"fn old()","new_string":"fn new()\nfn extra()"}}}}],"usage":{{"input_tokens":100,"output_tokens":50}}}}}}"#,
        );
        write_file(&dir.path().join("session.jsonl"), &content);

        let parser = UsageParser::with_claude_dir(dir.path().to_path_buf());
        let payload = get_provider_data(&parser, "claude", "day", -1).unwrap();

        assert!(
            payload.change_stats.is_some(),
            "change_stats should be populated when there are edit events"
        );
        let stats = payload.change_stats.unwrap();
        assert_eq!(stats.added_lines, 2);
        assert_eq!(stats.removed_lines, 1);
        assert_eq!(stats.net_lines, 1);
        assert_eq!(stats.files_touched, 1);
        assert_eq!(stats.change_events, 1);
    }

    #[test]
    fn change_stats_none_when_no_edits() {
        let dir = TempDir::new().unwrap();
        let target_date = Local::now().date_naive() - chrono::Duration::days(1);
        let ts = local_timestamp(target_date, 10);
        let content = format!(
            r#"{{"type":"assistant","timestamp":"{ts}","message":{{"model":"claude-opus-4-6-20260301","usage":{{"input_tokens":100,"output_tokens":50}}}}}}"#,
        );
        write_file(&dir.path().join("session.jsonl"), &content);

        let parser = UsageParser::with_claude_dir(dir.path().to_path_buf());
        let payload = get_provider_data(&parser, "claude", "day", -1).unwrap();
        assert!(
            payload.change_stats.is_none(),
            "change_stats should be None when there are no edit events"
        );
    }

    #[test]
    fn model_change_stats_populated_per_model() {
        let dir = TempDir::new().unwrap();
        let target_date = Local::now().date_naive() - chrono::Duration::days(1);
        let ts1 = local_timestamp(target_date, 10);
        let ts2 = local_timestamp(target_date, 11);
        let content = format!(
            r#"{{"type":"assistant","timestamp":"{ts1}","requestId":"req_1","message":{{"id":"msg_1","model":"claude-opus-4-6-20260301","role":"assistant","content":[{{"type":"tool_use","id":"tu_1","name":"Edit","input":{{"file_path":"src/a.rs","old_string":"a","new_string":"b\nc"}}}}],"usage":{{"input_tokens":100,"output_tokens":50}}}}}}
{{"type":"assistant","timestamp":"{ts2}","requestId":"req_2","message":{{"id":"msg_2","model":"claude-sonnet-4-6-20260301","role":"assistant","content":[{{"type":"tool_use","id":"tu_2","name":"Edit","input":{{"file_path":"src/b.rs","old_string":"x","new_string":"y"}}}}],"usage":{{"input_tokens":200,"output_tokens":100}}}}}}"#,
        );
        write_file(&dir.path().join("session.jsonl"), &content);

        let parser = UsageParser::with_claude_dir(dir.path().to_path_buf());
        let payload = get_provider_data(&parser, "claude", "day", -1).unwrap();

        let opus = payload
            .model_breakdown
            .iter()
            .find(|m| m.model_key == "opus-4-6");
        assert!(opus.is_some(), "should have opus-4-6 in model breakdown");
        let opus_stats = opus.unwrap().change_stats.as_ref().unwrap();
        assert_eq!(opus_stats.added_lines, 2);
        assert_eq!(opus_stats.removed_lines, 1);

        let sonnet = payload
            .model_breakdown
            .iter()
            .find(|m| m.model_key == "sonnet-4-6");
        assert!(
            sonnet.is_some(),
            "should have sonnet-4-6 in model breakdown"
        );
        let sonnet_stats = sonnet.unwrap().change_stats.as_ref().unwrap();
        assert_eq!(sonnet_stats.added_lines, 1);
        assert_eq!(sonnet_stats.removed_lines, 1);
    }

    #[test]
    fn historical_day_payload_filters_usage_and_change_stats_to_target_date() {
        let dir = TempDir::new().unwrap();
        let today = Local::now().date_naive();
        let target_date = today - chrono::Duration::days(2);
        let later_date = target_date + chrono::Duration::days(1);
        let target_ts = local_timestamp(target_date, 9);
        let later_ts = local_timestamp(later_date, 9);
        let content = format!(
            r#"{{"type":"assistant","timestamp":"{target_ts}","requestId":"req_1","message":{{"id":"msg_1","model":"claude-sonnet-4-6-20260301","role":"assistant","content":[{{"type":"tool_use","id":"tu_1","name":"Edit","input":{{"file_path":"src/target.rs","old_string":"old","new_string":"new\nextra"}}}}],"usage":{{"input_tokens":100,"output_tokens":50}}}}}}
{{"type":"assistant","timestamp":"{later_ts}","requestId":"req_2","message":{{"id":"msg_2","model":"claude-sonnet-4-6-20260301","role":"assistant","content":[{{"type":"tool_use","id":"tu_2","name":"Edit","input":{{"file_path":"src/later.rs","old_string":"x","new_string":"y\nz\nw"}}}}],"usage":{{"input_tokens":200,"output_tokens":100}}}}}}"#,
        );
        write_file(&dir.path().join("session.jsonl"), &content);

        let parser = UsageParser::with_claude_dir(dir.path().to_path_buf());
        let payload = get_provider_data(&parser, "claude", "day", -2).unwrap();

        assert_eq!(
            payload.total_tokens, 150,
            "later-day usage should be excluded"
        );
        let stats = payload.change_stats.unwrap();
        assert_eq!(stats.added_lines, 2);
        assert_eq!(stats.removed_lines, 1);
        assert_eq!(stats.files_touched, 1);
        assert_eq!(stats.change_events, 1);
    }

    #[test]
    fn month_payload_preserves_input_output_tokens_after_range_filtering() {
        let dir = TempDir::new().unwrap();
        // Last month, a complete one: the current month ends now, so a fixed
        // hour of its first day is in the future for a run before it.
        let today = Local::now().date_naive();
        let later_month = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap();
        let current_month = later_month.pred_opt().unwrap().with_day(1).unwrap();
        let current_ts = local_timestamp(current_month, 11);
        let later_ts = local_timestamp(later_month, 11);
        let content = format!(
            r#"{{"type":"assistant","timestamp":"{current_ts}","message":{{"model":"claude-sonnet-4-6-20260301","usage":{{"input_tokens":123,"output_tokens":45}},"stop_reason":"end_turn"}}}}
{{"type":"assistant","timestamp":"{later_ts}","message":{{"model":"claude-sonnet-4-6-20260301","usage":{{"input_tokens":999,"output_tokens":888}},"stop_reason":"end_turn"}}}}"#,
        );
        write_file(&dir.path().join("session.jsonl"), &content);

        let parser = UsageParser::with_claude_dir(dir.path().to_path_buf());
        let payload = get_provider_data(&parser, "claude", "month", -1).unwrap();

        assert_eq!(payload.input_tokens, 123);
        assert_eq!(payload.output_tokens, 45);
        assert_eq!(payload.total_tokens, 168);
    }

    #[test]
    fn load_change_events_for_period_filters_later_months_for_all_provider() {
        let claude_dir = TempDir::new().unwrap();
        let codex_dir = TempDir::new().unwrap();

        // Last month, a complete one (see above).
        let today = Local::now().date_naive();
        let later_month = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap();
        let target_month = later_month.pred_opt().unwrap().with_day(1).unwrap();

        let claude_ts = local_timestamp(target_month, 10);
        let claude_content = format!(
            r#"{{"type":"assistant","timestamp":"{claude_ts}","requestId":"req_1","message":{{"id":"msg_1","model":"claude-opus-4-6-20260301","role":"assistant","content":[{{"type":"tool_use","id":"tu_1","name":"Edit","input":{{"file_path":"src/in_range.rs","old_string":"a","new_string":"b\nc"}}}}],"usage":{{"input_tokens":100,"output_tokens":50}}}}}}"#,
        );
        write_file(&claude_dir.path().join("session.jsonl"), &claude_content);

        let codex_session_dir = codex_dir
            .path()
            .join(later_month.format("%Y").to_string())
            .join(later_month.format("%m").to_string())
            .join(later_month.format("%d").to_string());
        fs::create_dir_all(&codex_session_dir).unwrap();
        let codex_ts = local_timestamp(later_month, 10);
        let codex_content = format!(
            r#"{{"type":"turn_context","payload":{{"cwd":"/tmp/demo","model":"gpt-5.4"}}}}
{{"type":"response_item","timestamp":"{codex_ts}","payload":{{"type":"custom_tool_call","status":"completed","name":"apply_patch","input":"*** Begin Patch\n*** Update File: src/out_of_range.rs\n@@\n-old\n+new\n+extra"}}}}"#,
        );
        write_file(&codex_session_dir.join("session.jsonl"), &codex_content);

        let parser = UsageParser::with_dirs(
            claude_dir.path().to_path_buf(),
            codex_dir.path().to_path_buf(),
        );
        let change_events = load_change_events_for_period(&parser, "all", "month", -1);

        assert_eq!(
            change_events.len(),
            1,
            "later-month edits should be excluded"
        );
        assert_eq!(change_events[0].provider, "claude");
        assert_eq!(change_events[0].path, "src/in_range.rs");
    }

    #[tokio::test]
    async fn get_usage_data_inner_merges_remote_usage_into_all_metrics_and_models() {
        let (state, _claude_dir, _codex_dir, _app_data_dir) =
            build_state_with_remote_claude_data().await;

        let baseline = get_provider_data(&state.parser, "all", "day", 0).unwrap();
        let payload = get_usage_data_inner(None, &state, "all", "day", 0)
            .await
            .unwrap();

        assert!(payload.total_cost > baseline.total_cost);
        assert_eq!(payload.total_tokens, baseline.total_tokens + 3_000);
        assert_eq!(payload.input_tokens, baseline.input_tokens + 2_000);
        assert_eq!(payload.output_tokens, baseline.output_tokens + 1_000);

        let baseline_sonnet = baseline
            .model_breakdown
            .iter()
            .find(|model| model.model_key == "sonnet-4-6")
            .expect("baseline all payload should include local Claude sonnet usage");
        let merged_sonnet = payload
            .model_breakdown
            .iter()
            .find(|model| model.model_key == "sonnet-4-6")
            .expect("final all payload should include merged sonnet usage");
        assert!(merged_sonnet.cost > baseline_sonnet.cost);
        assert_eq!(merged_sonnet.tokens, baseline_sonnet.tokens + 3_000);
    }

    #[tokio::test]
    async fn get_usage_data_inner_merges_remote_usage_into_claude_metrics_and_models() {
        let (state, _claude_dir, _codex_dir, _app_data_dir) =
            build_state_with_remote_claude_data().await;

        let baseline = get_provider_data(&state.parser, "claude", "day", 0).unwrap();
        let payload = get_usage_data_inner(None, &state, "claude", "day", 0)
            .await
            .unwrap();

        assert!(payload.total_cost > baseline.total_cost);
        assert_eq!(payload.total_tokens, baseline.total_tokens + 3_000);
        assert_eq!(payload.input_tokens, baseline.input_tokens + 2_000);
        assert_eq!(payload.output_tokens, baseline.output_tokens + 1_000);

        let baseline_sonnet = baseline
            .model_breakdown
            .iter()
            .find(|model| model.model_key == "sonnet-4-6")
            .expect("baseline Claude payload should include local sonnet usage");
        let merged_sonnet = payload
            .model_breakdown
            .iter()
            .find(|model| model.model_key == "sonnet-4-6")
            .expect("final Claude payload should include merged sonnet usage");
        assert!(merged_sonnet.cost > baseline_sonnet.cost);
        assert_eq!(merged_sonnet.tokens, baseline_sonnet.tokens + 3_000);
    }

    #[tokio::test]
    async fn get_usage_data_inner_keeps_codex_metrics_and_models_local_only() {
        let (state, _claude_dir, _codex_dir, _app_data_dir) =
            build_state_with_remote_claude_data().await;

        let baseline = get_provider_data(&state.parser, "codex", "day", 0).unwrap();
        let payload = get_usage_data_inner(None, &state, "codex", "day", 0)
            .await
            .unwrap();

        assert_eq!(payload.total_cost, baseline.total_cost);
        assert_eq!(payload.total_tokens, baseline.total_tokens);
        assert_eq!(payload.input_tokens, baseline.input_tokens);
        assert_eq!(payload.output_tokens, baseline.output_tokens);
        assert_eq!(
            payload.model_breakdown.len(),
            baseline.model_breakdown.len()
        );
        assert_eq!(
            payload.model_breakdown[0].model_key,
            baseline.model_breakdown[0].model_key
        );
        assert_eq!(
            payload.model_breakdown[0].cost,
            baseline.model_breakdown[0].cost
        );
        assert_eq!(
            payload.model_breakdown[0].tokens,
            baseline.model_breakdown[0].tokens
        );
    }

    #[test]
    #[ignore = "manual benchmark against local Claude/Codex logs"]
    fn benchmark_real_log_cache_paths() {
        fn elapsed_ms(started_at: std::time::Instant) -> f64 {
            started_at.elapsed().as_secs_f64() * 1000.0
        }

        fn average_ms<T>(iterations: usize, mut f: impl FnMut() -> T) -> f64 {
            let started_at = std::time::Instant::now();
            for _ in 0..iterations {
                let _ = f();
            }
            elapsed_ms(started_at) / iterations as f64
        }

        fn load_all_usage(state: &AppState, period: &str, offset: i32) -> UsagePayload {
            let parser = &state.parser;
            let all_cache_key = format!("full-all:{}:{}", period, offset);
            if let Some(cached) = parser.check_cache(&all_cache_key) {
                return cached;
            }

            let mut merged: Option<UsagePayload> = None;
            for integration_id in all_usage_integrations() {
                let payload = get_provider_data(parser, integration_id.as_str(), period, offset)
                    .expect("provider data should load");
                merged = Some(match merged {
                    Some(current) => merge_payloads(current, payload),
                    None => payload,
                });
            }

            let mut merged = merged.unwrap_or_default();

            if let Some((start_date, end_date)) = compute_date_bounds(period, offset) {
                let (mut all_entries, mut all_change_events, _) =
                    parser.load_entries(ALL_USAGE_INTEGRATIONS_ID, Some(start_date));

                all_change_events.retain(|event| {
                    let date = event.timestamp.date_naive();
                    date >= start_date && date < end_date
                });
                all_entries.retain(|entry| {
                    let date = entry.timestamp.date_naive();
                    date >= start_date && date < end_date
                });

                merged.change_stats = aggregate_change_stats(
                    &all_change_events,
                    &all_entries,
                    merged.total_cost,
                    merged.total_tokens,
                );
                for model in &mut merged.model_breakdown {
                    model.change_stats =
                        aggregate_model_change_summary(&all_change_events, &model.model_key);
                }
                merged.subagent_stats = crate::stats::subagent::aggregate_subagent_stats(
                    &all_entries,
                    &all_change_events,
                    merged.total_cost,
                );
            }

            parser.store_cache(&all_cache_key, merged.clone());
            merged
        }

        use super::super::calendar::get_monthly_usage_with_debug_sync;
        use super::super::tray::current_daily_total_cost_for_test;

        let state = AppState::new();
        let now = Local::now();
        let current_year = now.year();
        let current_month = now.month();

        state.parser.clear_cache();
        let started_at = std::time::Instant::now();
        let claude_month_cold =
            get_provider_data(&state.parser, "claude", "month", 0).expect("claude month cold");
        let claude_month_cold_ms = elapsed_ms(started_at);
        let claude_month_hit_ms = average_ms(200, || {
            get_provider_data(&state.parser, "claude", "month", 0).expect("claude month cache hit")
        });
        state.parser.clear_payload_cache();
        let started_at = std::time::Instant::now();
        let claude_month_warm =
            get_provider_data(&state.parser, "claude", "month", 0).expect("claude month warm");
        let claude_month_warm_ms = elapsed_ms(started_at);

        state.parser.clear_cache();
        let started_at = std::time::Instant::now();
        let all_month_cold = load_all_usage(&state, "month", 0);
        let all_month_cold_ms = elapsed_ms(started_at);
        let all_month_hit_ms = average_ms(200, || load_all_usage(&state, "month", 0));
        state.parser.clear_payload_cache();
        let started_at = std::time::Instant::now();
        let all_month_warm = load_all_usage(&state, "month", 0);
        let all_month_warm_ms = elapsed_ms(started_at);

        state.parser.clear_cache();
        let started_at = std::time::Instant::now();
        let (calendar_cold, _) =
            get_monthly_usage_with_debug_sync(&state, "all", current_year, current_month)
                .expect("calendar cold");
        let calendar_cold_ms = elapsed_ms(started_at);
        let calendar_hit_ms = average_ms(200, || {
            get_monthly_usage_with_debug_sync(&state, "all", current_year, current_month)
                .expect("calendar cache hit")
        });
        state.parser.clear_payload_cache();
        let started_at = std::time::Instant::now();
        let (calendar_warm, _) =
            get_monthly_usage_with_debug_sync(&state, "all", current_year, current_month)
                .expect("calendar warm");
        let calendar_warm_ms = elapsed_ms(started_at);

        state.parser.clear_cache();
        let started_at = std::time::Instant::now();
        let tray_cold_total = current_daily_total_cost_for_test(&state);
        let tray_cold_ms = elapsed_ms(started_at);
        let tray_hit_ms = average_ms(500, || current_daily_total_cost_for_test(&state));
        state.parser.clear_payload_cache();
        let started_at = std::time::Instant::now();
        let tray_warm_total = current_daily_total_cost_for_test(&state);
        let tray_warm_ms = elapsed_ms(started_at);

        println!(
            "BENCH claude/month total={:.2} cold_ms={:.2} full_hit_avg_ms={:.4} warm_lower_cache_ms={:.2}",
            claude_month_cold.total_cost,
            claude_month_cold_ms,
            claude_month_hit_ms,
            claude_month_warm_ms
        );
        println!(
            "BENCH all/month total={:.2} cold_ms={:.2} full_hit_avg_ms={:.4} warm_lower_cache_ms={:.2}",
            all_month_cold.total_cost,
            all_month_cold_ms,
            all_month_hit_ms,
            all_month_warm_ms
        );
        println!(
            "BENCH calendar/all/{:04}-{:02} total={:.2} cold_ms={:.2} full_hit_avg_ms={:.4} warm_lower_cache_ms={:.2}",
            current_year,
            current_month,
            calendar_cold.total_cost,
            calendar_cold_ms,
            calendar_hit_ms,
            calendar_warm_ms
        );
        println!(
            "BENCH tray/day total={:.2} cold_ms={:.2} full_hit_avg_ms={:.4} warm_lower_cache_ms={:.2}",
            tray_cold_total,
            tray_cold_ms,
            tray_hit_ms,
            tray_warm_ms
        );

        assert!(claude_month_cold.total_cost >= 0.0);
        assert!(claude_month_warm.total_cost >= 0.0);
        assert!(all_month_warm.total_cost >= 0.0);
        assert!(calendar_warm.total_cost >= 0.0);
        assert!(tray_warm_total >= 0.0);
    }

    #[test]
    #[ignore = "requires local Claude logs and TokenMonitor app data"]
    fn live_claude_usage_reads_5h_and_week_with_archive() {
        let parser = UsageParser::new();
        if let Some(app_data_dir) = dirs::data_dir().map(|dir| dir.join("com.tokenmonitor.app")) {
            parser.set_archive(crate::usage::archive::ArchiveManager::new(&app_data_dir));
        }

        let five_hour = get_provider_data(&parser, "claude", "5h", 0).unwrap();
        let week = get_provider_data(&parser, "claude", "week", 0).unwrap();

        println!(
            "Claude live usage: 5h tokens={} cost=${:.4} buckets={} | week tokens={} cost=${:.4} buckets={}",
            five_hour.total_tokens,
            five_hour.total_cost,
            five_hour.chart_buckets.len(),
            week.total_tokens,
            week.total_cost,
            week.chart_buckets.len(),
        );

        assert!(
            five_hour.total_tokens > 0,
            "expected local Claude 5h usage to be readable"
        );
        assert!(
            week.total_tokens > 0,
            "expected local Claude weekly usage to be readable"
        );
    }

    #[test]
    #[ignore = "profile all periods cold start with real local data"]
    fn profile_all_periods_cold_start() {
        fn elapsed_ms(started_at: std::time::Instant) -> f64 {
            started_at.elapsed().as_secs_f64() * 1000.0
        }

        let providers = ["claude", "all"];
        let periods = ["5h", "day", "week", "month", "year"];

        for provider in &providers {
            let state = AppState::new();
            println!("\n--- Provider: {} ---", provider);

            for period in &periods {
                state.parser.clear_cache();
                let started_at = std::time::Instant::now();
                let result = get_provider_data(&state.parser, provider, period, 0);
                let cold_ms = elapsed_ms(started_at);

                match result {
                    Ok(payload) => {
                        let json_size = serde_json::to_vec(&payload).map(|v| v.len()).unwrap_or(0);
                        println!(
                            "  {}/{} cold={:.1}ms cost=${:.2} tokens={} buckets={} json_bytes={}",
                            provider,
                            period,
                            cold_ms,
                            payload.total_cost,
                            payload.total_tokens,
                            payload.chart_buckets.len(),
                            json_size,
                        );
                    }
                    Err(e) => println!("  {}/{} ERROR: {}", provider, period, e),
                }
            }
        }
    }

    #[tokio::test]
    async fn get_usage_data_inner_subset_excludes_integrations_outside_the_selection() {
        let claude_dir = TempDir::new().unwrap();
        let codex_dir = TempDir::new().unwrap();
        let now = Local::now();
        let timestamp = now.to_rfc3339();

        write_file(
            &claude_dir.path().join("session.jsonl"),
            &claude_assistant_entry(&timestamp, "claude-sonnet-4-6-20260301", 1_000, 500),
        );
        let codex_day_dir = codex_dir
            .path()
            .join(now.format("%Y").to_string())
            .join(now.format("%m").to_string())
            .join(now.format("%d").to_string());
        write_file(
            &codex_day_dir.join("session.jsonl"),
            &codex_token_count_entry(&timestamp, "gpt-5-codex", 800, 400),
        );

        let mut state = AppState::new();
        state.parser = Arc::new(UsageParser::with_dirs(
            claude_dir.path().to_path_buf(),
            codex_dir.path().to_path_buf(),
        ));
        state.usage_access_enabled.store(true, Ordering::SeqCst);

        let all = get_usage_data_inner(None, &state, "all", "day", 0)
            .await
            .unwrap();
        let claude_only = get_usage_data_inner(None, &state, "claude", "day", 0)
            .await
            .unwrap();
        // Non-canonical spelling on purpose: the command must normalise it.
        let subset = get_usage_data_inner(None, &state, "kimi+claude", "day", 0)
            .await
            .unwrap();

        assert!(
            all.total_tokens > claude_only.total_tokens,
            "fixture must contribute Codex usage to the all view"
        );
        assert_eq!(subset.total_tokens, claude_only.total_tokens);
        assert!((subset.total_cost - claude_only.total_cost).abs() < 1e-9);
        assert!(
            subset
                .model_breakdown
                .iter()
                .all(|model| !model.model_key.contains("gpt")),
            "Codex models must not appear in a claude+kimi subset"
        );
        assert_eq!(
            subset.chart_buckets.iter().map(|b| b.total).sum::<f64>(),
            claude_only
                .chart_buckets
                .iter()
                .map(|b| b.total)
                .sum::<f64>()
        );
    }
}

/// Real-data timing of the hot paths. Run in release:
/// `TM_BENCH_ARCHIVE=<copy of usage-archive> cargo test --release --lib live_hot_paths -- --ignored --nocapture --test-threads=1`
#[cfg(test)]
mod live_bench {
    use super::*;
    use crate::usage::parser::UsageParser;
    use std::time::{Duration, Instant};

    const SCOPE: &str = "claude+codex+gemini";

    fn time<T>(f: impl FnOnce() -> T) -> (T, Duration) {
        let t = Instant::now();
        let v = f();
        (v, t.elapsed())
    }

    fn view(parser: &UsageParser, period: &str) -> f64 {
        let bounds = resolve_period_bounds_with_reset(period, 0, None).unwrap();
        let mut merged: Option<UsagePayload> = None;
        for id in UsageIntegrationSelection::parse(SCOPE)
            .unwrap()
            .integration_ids()
        {
            let p = get_provider_chart_data(parser, id.as_str(), period, 0, None).unwrap();
            merged = Some(match merged {
                Some(m) => merge_payloads(m, p),
                None => p,
            });
        }
        let mut merged = merged.unwrap();
        attach_local_stats(parser, &mut merged, SCOPE, period, &bounds);
        merged.total_cost
    }

    fn day_cost(parser: &UsageParser) -> f64 {
        ["claude", "codex", "gemini"]
            .iter()
            .map(|p| provider_day_cost(parser, p).unwrap())
            .sum()
    }

    #[test]
    #[ignore = "reads this machine's logs"]
    fn live_hot_paths() {
        let parser = UsageParser::new();
        // As the refresh loop runs it: only the sample revalidates listings.
        parser.set_listings_frozen(true);
        if let Ok(dir) = std::env::var("TM_BENCH_ARCHIVE") {
            parser.set_archive(crate::usage::archive::ArchiveManager::new(
                std::path::Path::new(&dir),
            ));
        }
        let periods = ["5h", "day", "week", "month", "year"];
        // Startup: a fresh parser's first day view and tray cost.
        let fresh = UsageParser::new();
        fresh.set_listings_frozen(true);
        let (_, t) = time(|| view(&fresh, "day"));
        let (_, t2) = time(|| day_cost(&fresh));
        println!("startup day view: {t:?}, then tray cost {t2:?}");
        drop(fresh);
        let (_, cold) = time(|| view(&parser, "year"));
        println!("cold year (parse everything): {cold:?}");
        let year_start = resolve_period_bounds_with_reset("year", 0, None)
            .unwrap()
            .start;
        for p in ["claude", "codex", "gemini", SCOPE] {
            parser.clear_payload_cache();
            let (n, t) = time(|| {
                parser
                    .load_entries_cached(p, Some(year_start))
                    .entries
                    .len()
            });
            println!(
                "load {p} year: {t:?} ({n} rows, {} change events)",
                parser
                    .load_entries_cached(p, Some(year_start))
                    .change_events
                    .len()
            );
        }
        if let Ok(period) = std::env::var("TM_BENCH_LOOP") {
            let n: usize = std::env::var("TM_BENCH_N")
                .ok()
                .and_then(|n| n.parse().ok())
                .unwrap_or(80);
            if period == "coldyear" {
                for _ in 0..n {
                    let fresh = UsageParser::new();
                    fresh.set_listings_frozen(true);
                    if let Ok(dir) = std::env::var("TM_BENCH_ARCHIVE") {
                        fresh.set_archive(crate::usage::archive::ArchiveManager::new(
                            std::path::Path::new(&dir),
                        ));
                    }
                    if let Ok(store) = std::env::var("TM_BENCH_STORE") {
                        fresh.set_parse_store(std::path::Path::new(&store));
                    }
                    let (payload, t) = time(|| view(&fresh, "year"));
                    let loaded = fresh.load_entries_cached("claude", None);
                    let (entries, events) = (&loaded.entries, &loaded.change_events);
                    let tokens: u64 = entries.iter().map(|e| e.total_tokens()).sum();
                    let edits: u64 = events.iter().map(|e| e.added_lines + e.removed_lines).sum();
                    eprintln!(
                        "cold year {t:?} total {:.6} claude rows {} tokens {tokens} events {} lines {edits}",
                        payload,
                        entries.len(),
                        events.len()
                    );
                    // Let the store's background save finish.
                    std::thread::sleep(std::time::Duration::from_secs(5));
                }
                return;
            }
            if period == "startup" {
                for _ in 0..n {
                    let fresh = UsageParser::new();
                    fresh.set_listings_frozen(true);
                    view(&fresh, "day");
                }
                return;
            }
            for _ in 0..n {
                // `hot`: the view recomputed from cached loads; else as after
                // a Claude append.
                let changed: &[UsageIntegrationId] = if std::env::var("TM_BENCH_HOT").is_ok() {
                    &[]
                } else {
                    &[UsageIntegrationId::Claude]
                };
                parser.clear_payload_cache_where(|_| true, changed);
                view(&parser, &period);
            }
            return;
        }
        // What a sample that found an append costs: payloads dropped, files cached.
        for _round in 0..2 {
            for period in periods {
                parser.clear_payload_cache();
                let (cost, t) = time(|| view(&parser, period));
                println!("recompute {period:>5}: {t:>12?}  ${cost:.2}");
            }
        }
        for (label, changed) in [
            ("claude", UsageIntegrationId::Claude),
            ("codex", UsageIntegrationId::Codex),
        ] {
            for period in ["day", "week", "year"] {
                view(&parser, period);
                parser.clear_payload_cache_where(|_| true, &[changed]);
                let (_, t) = time(|| view(&parser, period));
                println!("after a {label} append, {period:>5}: {t:?}");
            }
        }
        // Switching periods within one data version (payload cache warm only for
        // what was visited; here each period visited once after a drop).
        parser.clear_payload_cache();
        let mut total = Duration::ZERO;
        for period in periods {
            let (_, t) = time(|| view(&parser, period));
            total += t;
        }
        println!("switch through all 5 after one drop: {total:?}");
        for _ in 0..3 {
            parser.clear_payload_cache();
            let (c, t) = time(|| day_cost(&parser));
            println!("tray day cost after drop: {t:?} ${c:.2}");
        }
        for _ in 0..3 {
            parser.clear_payload_cache();
            let since = chrono::Local::now() - chrono::Duration::days(8);
            let (n, t) = time(|| parser.priced_entries_since("claude", since).len());
            println!("budget priced_entries_since 8d claude: {t:?} ({n} rows)");
        }
    }
}
