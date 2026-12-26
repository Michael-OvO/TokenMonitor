//! Plan budgets in dollars, learned from how far each rate-limit meter moved
//! while one model did (almost) all of the spending.
//!
//! Every rate-limit refresh appends the meters whose reading changed to
//! `limit-samples.jsonl` in the app data dir. A stretch between two readings
//! where one model made ≥90% of the spend (this machine plus the remote
//! devices counted in the main total) gives that model's dollars
//! per percentage point; summing its stretches over the last two weeks gives
//! its budget for a full window.

use crate::commands::AppState;
use crate::models::RateLimitsPayload;
use crate::usage::append_cache::ResumePoint;
use crate::usage::parser::UsageParser;
use chrono::{DateTime, Duration, Local, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration as StdDuration, Instant, SystemTime};
use tauri::State;

const FILE_NAME: &str = "limit-samples.jsonl";
const RETAIN_DAYS: i64 = 30;
const LOOKBACK_DAYS: i64 = 14;
const TRIM_OVER_BYTES: u64 = 4 * 1024 * 1024;
/// Share of a stretch's spend one model needs for the stretch to count as its.
const DOMINANT_SHARE: f64 = 0.9;
/// Meter points a model needs before its budget is shown.
const MIN_POINTS: f64 = 10.0;
/// Resets this close together are the same window: sources round differently.
const SAME_RESET_SLACK_MINS: i64 = 10;

static SAMPLES_FILE: OnceLock<PathBuf> = OnceLock::new();
type LastSeen = HashMap<(String, String), (f64, Option<String>)>;
static LAST_SEEN: OnceLock<Mutex<LastSeen>> = OnceLock::new();

/// (provider, window_id)
pub(crate) type Key = (String, String);
/// A result with the start of the window it was computed for.
type Results = HashMap<Key, (DateTime<Utc>, PlanBudget)>;
struct Job {
    since: DateTime<Utc>,
    asked: Instant,
}
/// Bars the page has asked for, with the start of their current window.
static JOBS: OnceLock<Mutex<HashMap<Key, Job>>> = OnceLock::new();
/// What the page reads: the last published result per bar.
static PUBLISHED: OnceLock<Mutex<Results>> = OnceLock::new();
/// Results the refresh computed since its last publish.
static STAGED: OnceLock<Mutex<Results>> = OnceLock::new();
/// A bar not asked for this long drops out of the refresh.
const ASK_TTL: StdDuration = StdDuration::from_secs(3_600);
/// A provider's bars: each one's window id and the start of its window.
pub(crate) type Bars = Vec<(String, DateTime<Utc>)>;
/// What a provider's bars are computed from: the change counts of its
/// entries, of its meter readings and of the price table.
type Inputs = (u64, u64, u64);
/// Per provider, what the refresh last computed its bars from, and when.
static COMPUTED: OnceLock<Mutex<HashMap<String, (Inputs, Instant)>>> = OnceLock::new();
/// Readings appended to the samples file so far, per provider.
static RECORDED: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
/// Bars whose inputs hold are still recomputed this often: their two-week
/// lookback moves on regardless.
const RECOMPUTE_EVERY: StdDuration = StdDuration::from_secs(3_600);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Sample {
    t: DateTime<Utc>,
    p: String,
    w: String,
    u: f64,
    r: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelBudget {
    /// Model key matching priced entries; the UI uses `model` (display name).
    #[serde(skip)]
    pub key: String,
    pub model: String,
    pub usd: f64,
    pub low_usd: f64,
    pub high_usd: f64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanBudget {
    /// Spend since the window started, this machine plus the remote devices
    /// counted in the main total (for the rough fallback range).
    pub spend: f64,
    /// Budget per model with enough single-model stretches, cheapest first.
    pub models: Vec<ModelBudget>,
    /// Meter rise this window that tracked spend does not explain.
    pub untracked: Option<Untracked>,
}

pub fn init(app_data: &Path) {
    let _ = SAMPLES_FILE.set(app_data.join(FILE_NAME));
}

/// Append every meter whose reading changed since the last call.
pub fn record(payload: &RateLimitsPayload) {
    let Some(path) = SAMPLES_FILE.get() else {
        return;
    };
    let now = Utc::now();
    let mut last = LAST_SEEN
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let mut lines = String::new();
    let mut recorded = Vec::new();
    let providers = [
        &payload.claude,
        &payload.codex,
        &payload.cursor,
        &payload.kimi,
        &payload.gemini,
    ];
    for limits in providers.into_iter().flatten() {
        // Errored/stale payloads carry cached windows, not a new reading.
        // Codex readings come from its own session logs instead.
        if limits.stale || limits.error.is_some() || limits.provider == "codex" {
            continue;
        }
        let t = reading_time(&limits.fetched_at, now);
        // An estimate is worked out from these samples; recording it would
        // feed the guess back in as a reading.
        for w in limits.windows.iter().filter(|w| !w.estimated) {
            let reading = (w.utilization, w.resets_at.clone());
            let key = (limits.provider.clone(), w.window_id.clone());
            if last.get(&key) == Some(&reading) {
                continue;
            }
            last.insert(key, reading);
            let sample = Sample {
                t,
                p: limits.provider.clone(),
                w: w.window_id.clone(),
                u: w.utilization,
                r: w.resets_at.as_deref().and_then(parse_utc),
            };
            if let Ok(line) = serde_json::to_string(&sample) {
                lines.push_str(&line);
                lines.push('\n');
                recorded.push(sample.p);
            }
        }
    }
    if lines.is_empty() {
        return;
    }
    let appended = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut f| f.write_all(lines.as_bytes()));
    if let Err(err) = appended {
        tracing::warn!("limit samples append failed: {err}");
        return;
    }
    let mut counts = lock(&RECORDED);
    for provider in recorded {
        *counts.entry(provider).or_default() += 1;
    }
    drop(counts);
    if fs::metadata(path).is_ok_and(|m| m.len() > TRIM_OVER_BYTES) {
        let kept: Vec<String> = read_samples(path)
            .into_iter()
            .filter(|s| s.t >= now - Duration::days(RETAIN_DAYS))
            .filter_map(|s| serde_json::to_string(&s).ok())
            .collect();
        let tmp = path.with_extension("jsonl.tmp");
        if fs::write(&tmp, kept.join("\n") + "\n").is_ok() {
            let _ = fs::rename(&tmp, path);
        }
        // The file was rewritten: the next read starts over.
        *lock(&SAMPLES_MEMO) = SamplesMemo::default();
    }
}

/// When a reading was taken: its `fetched_at`, never later than `now`, or
/// `now` when that does not parse. A statusline reading can be minutes old,
/// and the spend it is paired with must end where the meter's reading did.
fn reading_time(fetched_at: &str, now: DateTime<Utc>) -> DateTime<Utc> {
    parse_utc(fetched_at).map_or(now, |t| t.min(now))
}

fn parse_utc(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn read_samples(path: &Path) -> Vec<Sample> {
    let Ok(file) = fs::File::open(path) else {
        return Vec::new();
    };
    BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str(&line).ok())
        .collect()
}

/// The samples file as last read: its path, how many bytes of it, and the
/// samples in them. Between this module's trims the file only grows by whole
/// lines, so a read parses just what was appended since.
#[derive(Default)]
struct SamplesMemo {
    path: PathBuf,
    consumed: u64,
    samples: Vec<Sample>,
}

static SAMPLES_MEMO: OnceLock<Mutex<SamplesMemo>> = OnceLock::new();

/// `f` of every sample in the file at `path`, read through [`SAMPLES_MEMO`].
fn with_samples<T>(path: &Path, f: impl FnOnce(&[Sample]) -> T) -> T {
    use std::io::{Read, Seek, SeekFrom};
    let mut memo = lock(&SAMPLES_MEMO);
    let len = fs::metadata(path).map_or(0, |m| m.len());
    if memo.path != path || len < memo.consumed {
        *memo = SamplesMemo {
            path: path.to_path_buf(),
            ..SamplesMemo::default()
        };
    }
    if len > memo.consumed {
        let mut appended = Vec::new();
        let read = fs::File::open(path).and_then(|mut file| {
            file.seek(SeekFrom::Start(memo.consumed))?;
            file.take(len - memo.consumed).read_to_end(&mut appended)
        });
        if read.is_ok() {
            // Whole lines only: one still being written waits for the next read.
            let whole = appended
                .iter()
                .rposition(|&b| b == b'\n')
                .map_or(0, |i| i + 1);
            let parsed = appended[..whole]
                .split(|&b| b == b'\n')
                .filter_map(|line| serde_json::from_slice::<Sample>(line).ok());
            memo.samples.extend(parsed);
            memo.consumed += whole as u64;
        }
    }
    f(&memo.samples)
}

fn same_window(a: &Sample, b: &Sample) -> bool {
    match (a.r, b.r) {
        (Some(x), Some(y)) => within_slack(x, y),
        (None, None) => true,
        _ => false,
    }
}

/// Resets (or window starts) this close together belong to the same window.
fn within_slack(a: DateTime<Utc>, b: DateTime<Utc>) -> bool {
    (a - b).num_minutes().abs() <= SAME_RESET_SLACK_MINS
}

#[derive(Default)]
struct Acc {
    spend: f64,
    points: f64,
    runs: u32,
}

/// Budget per model from one meter's readings and the priced entries
/// `(time, display_name, model_key, usd)`, both sorted by time.
fn calibrate(samples: &[Sample], entries: &[Priced]) -> Vec<ModelBudget> {
    let mut acc: HashMap<String, (String, Acc)> = HashMap::new();
    let mut run_model: Option<String> = None;
    let mut i = 0;
    for pair in samples.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let points = b.u - a.u;
        if !same_window(a, b) || points < 0.0 {
            run_model = None;
            continue;
        }
        while i < entries.len() && entries[i].0 < a.t {
            i += 1;
        }
        let mut by_model: HashMap<&str, (&str, f64)> = HashMap::new();
        while i < entries.len() && entries[i].0 < b.t {
            let (_, name, key, usd) = &entries[i];
            by_model.entry(key).or_insert((name, 0.0)).1 += usd;
            i += 1;
        }
        let total: f64 = by_model.values().map(|(_, usd)| usd).sum();
        if total <= 0.0 {
            if points > 0.0 {
                // The meter moved with nothing spent here: usage elsewhere.
                run_model = None;
            }
            continue;
        }
        let Some((key, (name, top))) = by_model
            .iter()
            .max_by(|x, y| x.1 .1.total_cmp(&y.1 .1))
            .map(|(k, v)| (k.to_string(), *v))
        else {
            continue;
        };
        if top / total < DOMINANT_SHARE {
            run_model = None;
            continue;
        }
        let (_, entry) = acc
            .entry(key.clone())
            .or_insert_with(|| (name.to_string(), Acc::default()));
        entry.spend += total;
        entry.points += points;
        if run_model.as_deref() != Some(key.as_str()) {
            entry.runs += 1;
            run_model = Some(key);
        }
    }

    let mut out: Vec<ModelBudget> = acc
        .into_iter()
        .filter_map(|(key, (model, a))| {
            // Meters report whole percents, so each run is off by up to a
            // point at its ends; independent runs add up like a random walk.
            let err = f64::from(a.runs).sqrt();
            if a.points < MIN_POINTS || a.points <= 3.0 * err {
                return None;
            }
            Some(ModelBudget {
                key,
                model,
                usd: 100.0 * a.spend / a.points,
                low_usd: 100.0 * a.spend / (a.points + err),
                high_usd: 100.0 * a.spend / (a.points - err),
            })
        })
        .collect();
    out.sort_by(|x, y| x.usd.total_cmp(&y.usd));
    out
}

const UNTRACKED_MIN_POINTS: f64 = 10.0;
const UNTRACKED_MIN_SHARE: f64 = 0.3;
/// Spend on models without a learned budget beyond this share makes the
/// estimate unknowable.
const UNKNOWN_SPEND_SHARE: f64 = 0.1;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Untracked {
    /// Meter points this window that local spend does not explain.
    pub points: f64,
    /// `points` as a share of the window's observed rise.
    pub share: f64,
}

/// `seven_day_fable` and friends meter one model family; others meter all.
fn window_scope(window_id: &str) -> Option<&'static str> {
    let suffix = window_id.strip_prefix("seven_day_")?;
    ["fable", "mythos", "opus", "sonnet", "haiku"]
        .into_iter()
        .find(|family| *family == suffix)
}

/// A fall this large that the next reading does not recover from is a reset
/// inside the window (e.g. a usage-limit reset that keeps the reset time).
const METER_RESET_DROP: f64 = 20.0;

/// Points the meter rose across `readings`, and when that stretch began.
/// Only new highs count, so a reading that dips and recovers adds nothing; a
/// lasting fall of `METER_RESET_DROP` or more starts the count over.
fn meter_rise(readings: &[&Sample]) -> Option<(f64, DateTime<Utc>)> {
    let first = readings.first()?;
    let (mut high, mut rise, mut from) = (first.u, 0.0, first.t);
    for (i, s) in readings.iter().enumerate().skip(1) {
        if s.u > high {
            rise += s.u - high;
            high = s.u;
        } else if s.u <= high - METER_RESET_DROP
            && readings
                .get(i + 1)
                .is_none_or(|next| next.u <= high - METER_RESET_DROP)
        {
            (high, rise, from) = (s.u, 0.0, s.t);
        }
    }
    Some((rise, from))
}

/// How far the current window's meter rose beyond what tracked spend
/// explains, using each model's cheapest learned $/point (most generous to
/// local spend, so it under-reports rather than raises false alarms).
fn untracked(
    samples: &[Sample],
    entries: &[Priced],
    models: &[ModelBudget],
    window_id: &str,
    since: DateTime<Utc>,
) -> Option<Untracked> {
    let last = samples.last()?;
    let current: Vec<&Sample> = samples
        .iter()
        .filter(|s| s.t >= since && same_window(s, last))
        .collect();
    let (observed, from) = meter_rise(&current)?;
    if observed < UNTRACKED_MIN_POINTS {
        return None;
    }
    let to = last.t;
    let scope = window_scope(window_id);
    let mut by_key: HashMap<&str, f64> = HashMap::new();
    for (t, _, key, usd) in entries {
        if *t >= from && *t < to && scope.is_none_or(|f| key.contains(f)) {
            *by_key.entry(&**key).or_default() += usd;
        }
    }
    let total: f64 = by_key.values().sum();
    let mut explained = 0.0;
    let mut unknown = 0.0;
    for (key, usd) in &by_key {
        match models.iter().find(|m| m.key == *key && m.low_usd > 0.0) {
            Some(m) => explained += usd / (m.low_usd / 100.0),
            None => unknown += usd,
        }
    }
    if total > 0.0 && unknown / total > UNKNOWN_SPEND_SHARE {
        return None;
    }
    let points = observed - explained;
    let share = points / observed;
    (points >= UNTRACKED_MIN_POINTS && share >= UNTRACKED_MIN_SHARE)
        .then_some(Untracked { points, share })
}

/// The published result for a bar's current window, computed right away when
/// there is none yet or the bar was out of the refresh. Registers the bar so
/// the refresh keeps it current.
#[tauri::command]
pub async fn get_plan_budget(
    provider: String,
    window_id: String,
    since: String,
    state: State<'_, AppState>,
) -> Result<Option<PlanBudget>, String> {
    if !["claude", "codex", "cursor", "kimi", "gemini"].contains(&provider.as_str()) {
        return Err(format!("unknown provider {provider}"));
    }
    let since = parse_utc(&since).ok_or("invalid since")?;
    Ok(get_plan_budget_inner(&state, provider, window_id, since).await)
}

pub(crate) async fn get_plan_budget_inner(
    state: &AppState,
    provider: String,
    window_id: String,
    since: DateTime<Utc>,
) -> Option<PlanBudget> {
    if !state.usage_access_enabled.load(Ordering::SeqCst) {
        return None;
    }
    let key = (provider, window_id);
    let last_ask = lock(&JOBS).insert(
        key.clone(),
        Job {
            since,
            asked: Instant::now(),
        },
    );
    if last_ask.is_some_and(|job| job.asked.elapsed() < ASK_TTL) {
        if let Some(budget) = published(&key, since) {
            return Some(budget);
        }
    } else {
        // Out of the refresh for a while: its published result may be hours
        // old, and the page asks again only at its next reading.
        lock(&PUBLISHED).remove(&key);
    }
    // First ask, or a new window: answer now rather than at the next refresh.
    let _gate = state.compute.lock().await;
    // A request queued ahead of this one may have just computed it.
    if let Some(budget) = published(&key, since) {
        return Some(budget);
    }
    let budget = compute_blocking(state, key.0.clone(), vec![(key.1.clone(), since)])
        .await?
        .pop()?;
    lock(&PUBLISHED).insert(key, (since, budget.clone()));
    Some(budget)
}

/// Bars asked for within the last hour, with the window each was asked for;
/// the refresh keeps these current.
fn registered() -> Vec<(Key, DateTime<Utc>)> {
    let mut jobs = lock(&JOBS);
    // Bars nobody has looked at for a while stop costing anything.
    jobs.retain(|_, job| job.asked.elapsed() < ASK_TTL);
    jobs.iter().map(|(k, job)| (k.clone(), job.since)).collect()
}

/// Hold a refreshed result until the refresh publishes its whole set.
fn stage(key: Key, since: DateTime<Utc>, budget: PlanBudget) {
    lock(&STAGED).insert(key, (since, budget));
}

/// Publish every staged result at once. Bars not staged keep their result.
pub(crate) fn publish_staged() {
    let staged = std::mem::take(&mut *lock(&STAGED));
    let mut published = lock(&PUBLISHED);
    for (key, (since, budget)) in staged {
        // A result for an older window never replaces one for a newer window,
        // which an ask may have computed while this one was staged.
        let superseded = published
            .get(&key)
            .is_some_and(|(newer, _)| *newer > since && !within_slack(*newer, since));
        if !superseded {
            published.insert(key, (since, budget));
        }
    }
}

/// The published result for the window starting at `since`. Sources round a
/// reset differently, so a start within the slack counts as the same window.
fn published(key: &Key, since: DateTime<Utc>) -> Option<PlanBudget> {
    lock(&PUBLISHED)
        .get(key)
        .filter(|(published_since, _)| within_slack(*published_since, since))
        .map(|(_, budget)| budget.clone())
}

/// The registered bars by provider, less the providers whose bars are
/// published and were computed within the hour from inputs that still hold;
/// the refresh recomputes these.
pub(crate) fn due(parser: &UsageParser) -> Vec<(String, Bars)> {
    let mut by_provider: BTreeMap<String, Bars> = BTreeMap::new();
    for ((provider, window_id), since) in registered() {
        by_provider
            .entry(provider)
            .or_default()
            .push((window_id, since));
    }
    by_provider
        .into_iter()
        .filter(|(provider, bars)| !current(parser, provider, bars))
        .collect()
}

fn current(parser: &UsageParser, provider: &str, bars: &Bars) -> bool {
    let now = inputs(parser, provider);
    let computed = lock(&COMPUTED)
        .get(provider)
        .is_some_and(|(then, at)| *then == now && at.elapsed() < RECOMPUTE_EVERY);
    computed
        && bars.iter().all(|(window_id, since)| {
            published(&(provider.to_string(), window_id.clone()), *since).is_some()
        })
}

fn inputs(parser: &UsageParser, provider: &str) -> Inputs {
    (
        parser.data_version(provider),
        lock(&RECORDED).get(provider).copied().unwrap_or(0),
        crate::usage::pricing::pricing_epoch(),
    )
}

/// Recompute a provider's bars for the next publish, and note what from.
/// The caller holds the compute gate.
pub(crate) async fn refresh(state: &AppState, provider: String, bars: Bars) {
    // Read first: a change during the compute is left for the next one.
    let inputs = inputs(&state.parser, &provider);
    let Some(budgets) = compute_blocking(state, provider.clone(), bars.clone()).await else {
        return;
    };
    for ((window_id, since), budget) in bars.into_iter().zip(budgets) {
        stage((provider.clone(), window_id), since, budget);
    }
    lock(&COMPUTED).insert(provider, (inputs, Instant::now()));
}

/// Compute a provider's bars off the async runtime. The caller holds the
/// compute gate.
async fn compute_blocking(
    state: &AppState,
    provider: String,
    bars: Bars,
) -> Option<Vec<PlanBudget>> {
    // Meters count every machine on the account, so spend does too: add the
    // remote devices counted in the main total.
    let now = Local::now();
    let bounds = crate::commands::period::PeriodBounds::from_range(
        lookback_start(&bars).with_timezone(&Local),
        now + Duration::seconds(1),
        String::new(),
    );
    let remote: Vec<Priced> =
        crate::usage::device_aggregation::included_remote_rows(state, &provider, &bounds)
            .await
            .into_iter()
            .map(|r| {
                (
                    r.ts.with_timezone(&Utc),
                    r.display_name.into(),
                    r.model_key.into(),
                    r.cost,
                )
            })
            .collect();
    let parser = state.parser.clone();
    tokio::task::spawn_blocking(move || compute(&parser, &provider, &bars, remote))
        .await
        .ok()
}

/// (time, display name, model key, USD)
type Priced = (DateTime<Utc>, Arc<str>, Arc<str>, f64);

/// The earliest instant a compute reads: the lookback or the oldest bar.
fn lookback_start(bars: &[(String, DateTime<Utc>)]) -> DateTime<Utc> {
    let lookback = Utc::now() - Duration::days(LOOKBACK_DAYS);
    bars.iter()
        .map(|(_, since)| *since)
        .fold(lookback, DateTime::min)
}

fn lock<T: Default>(cell: &'static OnceLock<Mutex<T>>) -> std::sync::MutexGuard<'static, T> {
    cell.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

/// A provider's meter readings taken at or after `since`: Codex's from its
/// session logs, the others' from the samples file.
fn meter_samples(parser: &UsageParser, provider: &str, since: DateTime<Utc>) -> Vec<Sample> {
    match (provider, SAMPLES_FILE.get()) {
        ("codex", _) => codex_logs(&parser.codex_dir(), since)
            .iter()
            .flat_map(|log| log.samples.iter().filter(|s| s.t >= since).cloned())
            .collect(),
        (_, Some(path)) => with_samples(path, |samples| {
            samples
                .iter()
                .filter(|s| s.p == provider && s.t >= since)
                .cloned()
                .collect()
        }),
        (_, None) => Vec::new(),
    }
}

/// A meter's reading when a day's plan starts: the last one at or before
/// `at` in the window resetting at `resets_at`, else the first one after
/// it (no earlier reading of this window was kept).
fn reading_at(
    samples: &[Sample],
    window_id: &str,
    resets_at: DateTime<Utc>,
    at: DateTime<Utc>,
) -> Option<f64> {
    let mut window: Vec<&Sample> = samples
        .iter()
        .filter(|s| s.w == window_id && s.r.is_some_and(|r| within_slack(r, resets_at)))
        .collect();
    window.sort_by_key(|s| s.t);
    window
        .iter()
        .rev()
        .find(|s| s.t <= at)
        .or_else(|| window.first())
        .map(|s| s.u)
}

/// The page's "used today" baseline for a weekly bar; see `reading_at`.
#[tauri::command]
pub async fn get_meter_reading_at(
    provider: String,
    window_id: String,
    resets_at: String,
    at: String,
    state: State<'_, AppState>,
) -> Result<Option<f64>, String> {
    if !["claude", "codex", "cursor", "kimi", "gemini"].contains(&provider.as_str()) {
        return Err(format!("unknown provider {provider}"));
    }
    if !state.usage_access_enabled.load(Ordering::SeqCst) {
        return Ok(None);
    }
    let resets_at = parse_utc(&resets_at).ok_or("invalid resets_at")?;
    let at = parse_utc(&at).ok_or("invalid at")?;
    let parser = state.parser.clone();
    tokio::task::spawn_blocking(move || {
        let samples = meter_samples(&parser, &provider, at - Duration::days(1));
        reading_at(&samples, &window_id, resets_at, at)
    })
    .await
    .map_err(|e| e.to_string())
}

/// A provider's bars, from its entries and meter readings loaded once for
/// all of them.
fn compute(
    parser: &UsageParser,
    provider: &str,
    bars: &[(String, DateTime<Utc>)],
    remote: Vec<Priced>,
) -> Vec<PlanBudget> {
    let lookback = Utc::now() - Duration::days(LOOKBACK_DAYS);
    let start = lookback_start(bars);
    // ponytail: archived remote hours arrive as one row at the top of the
    // hour, so a stretch shorter than an hour can misplace a peer's spend.
    let mut entries: Vec<Priced> = parser
        .priced_entries_since(provider, start.with_timezone(&Local))
        .into_iter()
        .map(|(t, name, key, usd)| (t.with_timezone(&Utc), name, key, usd))
        .chain(remote)
        .collect();
    entries.sort_by_key(|e| e.0);
    // Cursor's first-party meter shares spend with its API pool; no clean stretches.
    let samples = if provider == "cursor" {
        Vec::new()
    } else {
        meter_samples(parser, provider, lookback)
    };
    bars.iter()
        .map(|(window_id, since)| {
            let mut window: Vec<Sample> = samples
                .iter()
                .filter(|s| &s.w == window_id)
                .cloned()
                .collect();
            window.sort_by_key(|s| s.t);
            let models = calibrate(&window, &entries);
            let untracked = untracked(&window, &entries, &models, window_id, *since);
            PlanBudget {
                spend: entries.iter().filter(|e| e.0 >= *since).map(|e| e.3).sum(),
                models,
                untracked,
            }
        })
        .collect()
}

/// What one Codex session log holds of the `codex` meters.
struct CodexLog {
    len: u64,
    modified: SystemTime,
    /// A sample per meter per reading, in the log's order.
    samples: Vec<Sample>,
    /// A latest-only probe does not populate historical samples.
    history_complete: bool,
    /// The last reading whole, with when it was logged.
    last: Option<(DateTime<Utc>, serde_json::Value)>,
    /// Where a history read stopped, after the last whole line, and how many
    /// of `samples` came before that.
    resume: Option<(ResumePoint, usize)>,
}

/// Per log path, reused while the log's length and mtime hold.
static CODEX_LOGS: OnceLock<Mutex<HashMap<PathBuf, Arc<CodexLog>>>> = OnceLock::new();

/// Codex writes its meters into every `token_count` event, so its readings
/// come straight from the session logs: exact times and full history. The
/// logs last written at or after `since`; a latest-only cache entry is
/// upgraded to history on demand, then reused until the file changes.
fn codex_logs(dir: &Path, since: DateTime<Utc>) -> Vec<Arc<CodexLog>> {
    load_codex_logs(dir, since, true)
}

fn load_codex_logs(dir: &Path, since: DateTime<Utc>, need_history: bool) -> Vec<Arc<CodexLog>> {
    let lookback = Utc::now() - Duration::days(LOOKBACK_DAYS);
    let mut files = Vec::new();
    // A directory listing on Windows can show a log Codex still has open at
    // its size and mtime of minutes ago, so it only cuts at the lookback and
    // each log is stat'd itself.
    collect_jsonl_since(dir, since.min(lookback), &mut files, 0);
    let mut cache = lock(&CODEX_LOGS);
    cache.retain(|_, log| DateTime::<Utc>::from(log.modified) >= lookback);
    files
        .into_iter()
        .filter_map(|path| {
            let meta = fs::metadata(&path).ok()?;
            let modified = meta.modified().ok()?;
            if DateTime::<Utc>::from(modified) < since {
                return None;
            }
            let cached = cache.get(&path);
            if let Some(log) = cached.filter(|log| {
                log.len == meta.len()
                    && log.modified == modified
                    && (!need_history || log.history_complete)
            }) {
                return Some(log.clone());
            }
            let before = cache.remove(&path);
            let log = Arc::new(read_codex_log(
                &path,
                meta.len(),
                modified,
                need_history,
                before,
            )?);
            cache.insert(path, log.clone());
            Some(log)
        })
        .collect()
}

/// The newest reading of the `codex` meters Codex logged at or after
/// `since`, with when it was logged.
pub(crate) fn latest_codex_reading(
    dir: &Path,
    since: DateTime<Utc>,
) -> Option<(DateTime<Utc>, serde_json::Value)> {
    let logs = load_codex_logs(dir, since, false);
    logs.iter()
        .filter_map(|log| log.last.as_ref())
        .filter(|(t, _)| *t >= since)
        .max_by_key(|(t, _)| *t)
        .cloned()
}

fn read_codex_log(
    path: &Path,
    len: u64,
    modified: SystemTime,
    need_history: bool,
    before: Option<Arc<CodexLog>>,
) -> Option<CodexLog> {
    let mut file = fs::File::open(path).ok()?;
    let mut log = CodexLog {
        len,
        modified,
        history_complete: need_history,
        samples: Vec::new(),
        last: None,
        resume: None,
    };
    let parse = |line: &str| {
        if !line.contains("rate_limits") {
            return None;
        }
        codex_reading(serde_json::from_str(line).ok()?)
    };
    if !need_history {
        log.last = crate::usage::jsonl::last_matching(file, parse).ok()?;
        // The history read before still stands: the next one resumes there.
        if let Some(before) = before.and_then(Arc::into_inner) {
            log.samples = before.samples;
            log.resume = before.resume;
        }
        return Some(log);
    }
    let mut after = None;
    if let Some(before) = before.and_then(Arc::into_inner) {
        if let Some((point, settled)) = before.resume {
            if point.resume(&mut file).ok()? {
                log.samples = before.samples;
                log.samples.truncate(settled);
                log.last = before.last;
                after = Some(point);
            }
        }
    }
    let mut offset = after.as_ref().map_or(0, ResumePoint::offset);
    let mut settled = log.samples.len();
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).ok()? == 0 {
            break;
        }
        // A malformed line must not hide a later valid reading when a
        // latest-only cache entry is upgraded to history.
        if let Some((t, rl)) = std::str::from_utf8(&line).ok().and_then(parse) {
            log.samples.extend(codex_samples(t, &rl));
            log.last = Some((t, rl));
        }
        if line.last() == Some(&b'\n') {
            offset += line.len() as u64;
            settled = log.samples.len();
        }
    }
    log.resume = ResumePoint::at(reader.get_mut(), offset, after.as_ref())
        .ok()
        .map(|point| (point, settled));
    Some(log)
}

fn collect_jsonl_since(dir: &Path, since: DateTime<Utc>, out: &mut Vec<PathBuf>, depth: u32) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() && depth < 4 {
            collect_jsonl_since(&path, since, out, depth + 1);
        } else if path.extension().is_some_and(|ext| ext == "jsonl")
            && meta
                .modified()
                .is_ok_and(|m| DateTime::<Utc>::from(m) >= since)
        {
            out.push(path);
        }
    }
}

/// A log line's reading of the `codex` meters: when it was logged, and its
/// `rate_limits`. Other limit ids (e.g. "premium") are separate meters.
fn codex_reading(mut line: serde_json::Value) -> Option<(DateTime<Utc>, serde_json::Value)> {
    let t = parse_utc(line.get("timestamp")?.as_str()?)?;
    let rl = line.get_mut("payload")?.get_mut("rate_limits")?.take();
    let limit_id = rl.get("limit_id").and_then(|id| id.as_str());
    if !rl.is_object() || limit_id.is_some_and(|id| id != "codex") {
        return None;
    }
    Some((t, rl))
}

/// A sample per meter in a reading.
fn codex_samples(t: DateTime<Utc>, rl: &serde_json::Value) -> impl Iterator<Item = Sample> + '_ {
    rl.as_object()
        .into_iter()
        .flatten()
        .filter_map(move |(window_id, window)| {
            Some(Sample {
                t,
                p: "codex".into(),
                w: window_id.clone(),
                u: window.get("used_percent")?.as_f64()?,
                r: window
                    .get("resets_at")
                    .and_then(|s| s.as_i64())
                    .and_then(|s| DateTime::from_timestamp(s, 0)),
            })
        })
}

// ── Estimated Claude limits ────────────────────────────────────────────────
//
// Claude Code run from the desktop app, or by a user whose CLI is signed out,
// leaves no reading TokenMonitor can use: no statusline, no usage cache, no
// token. Its spend still reaches the logs, so each meter is estimated from
// the last real reading of it plus the spend since, priced at the budget this
// module learned per model. Windows without a learned budget are left out
// rather than guessed.

/// One estimated Claude meter.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EstimatedWindow {
    pub window_id: String,
    pub utilization: f64,
    pub resets_at: Option<DateTime<Utc>>,
}

/// A weekly meter last read longer ago than this has gone (a retired model
/// pool) and is not estimated.
const ESTIMATE_MAX_READING_AGE_DAYS: i64 = 8;
/// An estimate is recomputed when its inputs change, and at least this often
/// (windows start and reset as time passes).
const ESTIMATE_RECOMPUTE: StdDuration = StdDuration::from_secs(300);

/// The last estimate, with the inputs it was worked out from and when.
type Estimate = (Inputs, Instant, Vec<EstimatedWindow>);
static ESTIMATE: OnceLock<Mutex<Option<Estimate>>> = OnceLock::new();

fn claude_window_len(window_id: &str) -> Option<Duration> {
    match window_id {
        "five_hour" => Some(Duration::hours(5)),
        "seven_day" => Some(Duration::days(7)),
        id if id.starts_with("seven_day_") => Some(Duration::days(7)),
        _ => None,
    }
}

fn floor_to_hour(t: DateTime<Utc>) -> DateTime<Utc> {
    let secs = t.timestamp();
    DateTime::from_timestamp(secs - secs.rem_euclid(3_600), 0).unwrap_or(t)
}

/// Where a meter stands now: from when to add spend, the meter's value at
/// that moment, and when the window resets (unknown for a rolling stand-in).
///
/// The window of the last reading is used while it runs. After it resets, a
/// weekly window moves on by whole weeks (its reset keeps the weekday and
/// time); a five-hour window starts at the hour of the first request after
/// the reset, which is how Claude opens a session window.
fn current_window(
    last: Option<&Sample>,
    len: Duration,
    times: &[DateTime<Utc>],
    now: DateTime<Utc>,
) -> (DateTime<Utc>, f64, Option<DateTime<Utc>>) {
    if let Some(s) = last {
        if let Some(r) = s.r.filter(|r| *r > now) {
            return (s.t, s.u, Some(r));
        }
    }
    let ended = last.and_then(|s| s.r);
    if len > Duration::hours(5) {
        return match ended {
            Some(r) => {
                let weeks = (now - r).num_seconds() / len.num_seconds() + 1;
                let reset = r + len * weeks as i32;
                (reset - len, 0.0, Some(reset))
            }
            None => (now - len, 0.0, None),
        };
    }
    let mut from = ended.unwrap_or(now - len);
    loop {
        let Some(first) = times.iter().find(|t| **t >= from && **t <= now) else {
            return (now, 0.0, None);
        };
        let start = floor_to_hour(*first).max(from);
        let end = start + len;
        if end > now {
            return (start, 0.0, Some(end));
        }
        from = end;
    }
}

/// Every Claude meter worth estimating, from its readings over the lookback
/// and the priced entries (sorted by time) over the same span.
fn estimate_windows(
    samples: &[Sample],
    entries: &[Priced],
    remembered: &Remembered,
    now: DateTime<Utc>,
) -> (Vec<EstimatedWindow>, Remembered) {
    let mut ids: Vec<String> = vec!["five_hour".into(), "seven_day".into()];
    for s in samples {
        if !ids.contains(&s.w)
            && claude_window_len(&s.w).is_some()
            && s.t > now - Duration::days(ESTIMATE_MAX_READING_AGE_DAYS)
        {
            ids.push(s.w.clone());
        }
    }
    let times: Vec<DateTime<Utc>> = entries.iter().map(|e| e.0).collect();
    let mut learned = Remembered::new();
    let windows = ids
        .into_iter()
        .filter_map(|window_id| {
            let len = claude_window_len(&window_id)?;
            let mut window: Vec<Sample> = samples
                .iter()
                .filter(|s| s.w == window_id)
                .cloned()
                .collect();
            window.sort_by_key(|s| s.t);
            let mut models = calibrate(&window, entries);
            if models.is_empty() {
                // No stretches in the lookback (readings stopped): the last
                // budget learned for this meter.
                models = remembered
                    .get(&window_id)
                    .into_iter()
                    .flatten()
                    .map(|(key, usd)| ModelBudget {
                        key: key.clone(),
                        model: key.clone(),
                        usd: *usd,
                        low_usd: *usd,
                        high_usd: *usd,
                    })
                    .collect();
            } else {
                learned.insert(
                    window_id.clone(),
                    models.iter().map(|m| (m.key.clone(), m.usd)).collect(),
                );
            }
            let fallback = median_usd(&models)?;
            let (from, base, resets_at) = current_window(window.last(), len, &times, now);
            let scope = window_scope(&window_id);
            let points: f64 = entries
                .iter()
                .filter(|(t, _, key, _)| {
                    *t >= from && *t <= now && scope.is_none_or(|f| key.contains(f))
                })
                .map(|(_, _, key, usd)| {
                    let per_window = models
                        .iter()
                        .find(|m| *m.key == **key)
                        .map_or(fallback, |m| m.usd);
                    100.0 * usd / per_window
                })
                .sum();
            Some(EstimatedWindow {
                window_id,
                utilization: (base + points).clamp(0.0, 100.0).round(),
                resets_at,
            })
        })
        .collect();
    (windows, learned)
}

/// Per meter, the last per-model budgets the estimate learned: (model key, USD).
type Remembered = HashMap<String, Vec<(String, f64)>>;
const REMEMBERED_FILE: &str = "claude-estimate-budgets.json";

fn remembered_path() -> Option<PathBuf> {
    Some(SAMPLES_FILE.get()?.parent()?.join(REMEMBERED_FILE))
}

fn read_remembered() -> Remembered {
    remembered_path()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Keep what was learned now, and the remembered budgets of meters that
/// learned nothing this time.
fn remember(mut remembered: Remembered, learned: Remembered) {
    if learned.is_empty() {
        return;
    }
    remembered.extend(learned);
    if let (Some(path), Ok(text)) = (remembered_path(), serde_json::to_string(&remembered)) {
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, text).is_ok() {
            let _ = fs::rename(&tmp, path);
        }
    }
}

/// The middle learned budget, for spend on a model without one of its own.
fn median_usd(models: &[ModelBudget]) -> Option<f64> {
    let mut usd: Vec<f64> = models.iter().map(|m| m.usd).filter(|u| *u > 0.0).collect();
    usd.sort_by(f64::total_cmp);
    usd.get(usd.len() / 2).copied()
}

/// Claude's meters estimated from tracked spend (this machine plus the
/// remote devices counted in the main total). Reused while its inputs hold,
/// for up to [`ESTIMATE_RECOMPUTE`]. The caller must not hold the compute gate.
pub(crate) async fn estimate_claude(state: &AppState) -> Vec<EstimatedWindow> {
    if !state.usage_access_enabled.load(Ordering::SeqCst) {
        return Vec::new();
    }
    let provider = "claude".to_string();
    let now_inputs = inputs(&state.parser, &provider);
    if let Some((then, at, windows)) = lock(&ESTIMATE).as_ref() {
        if *then == now_inputs && at.elapsed() < ESTIMATE_RECOMPUTE {
            return windows.clone();
        }
    }
    let _gate = state.compute.lock().await;
    // The same two weeks the bars' budgets come from: older stretches
    // overstated the weekly meter by half when checked against a live reading.
    // A meter with no stretches in them falls back to its remembered budget.
    let start = Utc::now() - Duration::days(LOOKBACK_DAYS);
    let bounds = crate::commands::period::PeriodBounds::from_range(
        start.with_timezone(&Local),
        Local::now() + Duration::seconds(1),
        String::new(),
    );
    let remote: Vec<Priced> =
        crate::usage::device_aggregation::included_remote_rows(state, &provider, &bounds)
            .await
            .into_iter()
            .map(|r| {
                (
                    r.ts.with_timezone(&Utc),
                    r.display_name.into(),
                    r.model_key.into(),
                    r.cost,
                )
            })
            .collect();
    let parser = state.parser.clone();
    let windows = tokio::task::spawn_blocking(move || {
        let mut entries: Vec<Priced> = parser
            .priced_entries_since("claude", start.with_timezone(&Local))
            .into_iter()
            .map(|(t, name, key, usd)| (t.with_timezone(&Utc), name, key, usd))
            .chain(remote)
            .collect();
        entries.sort_by_key(|e| e.0);
        let samples = meter_samples(&parser, "claude", start);
        let remembered = read_remembered();
        let (windows, learned) = estimate_windows(&samples, &entries, &remembered, Utc::now());
        remember(remembered, learned);
        windows
    })
    .await
    .unwrap_or_default();
    *lock(&ESTIMATE) = Some((now_inputs, Instant::now(), windows.clone()));
    windows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(h: i64) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-09-20T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
            + Duration::minutes(h * 30)
    }

    fn sample(h: i64, u: f64) -> Sample {
        Sample {
            t: at(h),
            p: "claude".into(),
            w: "five_hour".into(),
            u,
            r: Some(at(100)),
        }
    }

    fn spend(h: i64, model: &str, usd: f64) -> Priced {
        (
            at(h) + Duration::minutes(1),
            model.into(),
            model.into(),
            usd,
        )
    }

    fn budget_for(key: &str, usd: f64) -> ModelBudget {
        ModelBudget {
            key: key.into(),
            model: key.into(),
            usd,
            low_usd: usd,
            high_usd: usd,
        }
    }

    fn reading(w: &str, h: i64, u: f64, reset_h: i64) -> Sample {
        Sample {
            t: at(h),
            p: "claude".into(),
            w: w.into(),
            u,
            r: Some(at(reset_h)),
        }
    }

    /// Readings that teach `opus` a $100 five-hour budget: 10 points per $10
    /// over three single-model stretches.
    fn learned(w: &str, reset_h: i64) -> (Vec<Sample>, Vec<Priced>) {
        let samples = (0..4)
            .map(|h| reading(w, h, h as f64 * 10.0, reset_h))
            .collect();
        let entries = (0..3).map(|h| spend(h, "opus", 10.0)).collect();
        (samples, entries)
    }

    #[test]
    fn estimate_adds_spend_since_the_last_reading_of_a_running_window() {
        let (samples, mut entries) = learned("five_hour", 9);
        entries.push(spend(4, "opus", 15.0));
        let got = estimate_windows(&samples, &entries, &Remembered::new(), at(5)).0;
        let five = got.iter().find(|w| w.window_id == "five_hour").unwrap();
        assert_eq!(five.utilization, 45.0);
        assert_eq!(five.resets_at, Some(at(9)));
    }

    #[test]
    fn estimate_opens_a_new_five_hour_window_at_the_first_request_after_reset() {
        let (samples, mut entries) = learned("five_hour", 4);
        // Reset at at(4) (02:00); next request at at(7)+1min (03:31).
        entries.push(spend(7, "opus", 20.0));
        let got = estimate_windows(&samples, &entries, &Remembered::new(), at(8)).0;
        let five = got.iter().find(|w| w.window_id == "five_hour").unwrap();
        assert_eq!(five.utilization, 20.0);
        assert_eq!(five.resets_at, Some(at(6) + Duration::hours(5)));
    }

    #[test]
    fn estimate_moves_a_weekly_reset_on_by_whole_weeks() {
        let (samples, entries) = learned("seven_day", 4);
        let now = at(4) + Duration::days(9);
        let got = estimate_windows(&samples, &entries, &Remembered::new(), now).0;
        let week = got.iter().find(|w| w.window_id == "seven_day").unwrap();
        assert_eq!(week.resets_at, Some(at(4) + Duration::days(14)));
        assert_eq!(week.utilization, 0.0);
    }

    #[test]
    fn estimate_leaves_out_windows_without_a_learned_budget() {
        let entries = vec![spend(1, "opus", 10.0)];
        assert!(estimate_windows(&[], &entries, &Remembered::new(), at(2))
            .0
            .is_empty());
    }

    #[test]
    fn estimate_prices_unlearned_models_at_the_median_budget() {
        let (samples, mut entries) = learned("five_hour", 9);
        entries.push(spend(4, "sonnet", 30.0));
        let got = estimate_windows(&samples, &entries, &Remembered::new(), at(5)).0;
        let five = got.iter().find(|w| w.window_id == "five_hour").unwrap();
        assert_eq!(five.utilization, 60.0);
    }

    #[test]
    fn estimate_falls_back_to_the_remembered_budget_and_learns_new_ones() {
        let entries = vec![spend(1, "opus", 25.0)];
        let remembered =
            Remembered::from([("five_hour".to_string(), vec![("opus".to_string(), 50.0)])]);
        let (got, none_learned) = estimate_windows(&[], &entries, &remembered, at(2));
        assert_eq!(got[0].window_id, "five_hour");
        assert_eq!(got[0].utilization, 50.0);
        assert!(none_learned.is_empty());

        let (samples, entries) = learned("five_hour", 9);
        let (_, learned) = estimate_windows(&samples, &entries, &Remembered::new(), at(5));
        assert_eq!(learned["five_hour"], vec![("opus".to_string(), 100.0)]);
    }

    #[test]
    fn estimate_caps_at_the_limit() {
        let (samples, mut entries) = learned("five_hour", 9);
        entries.push(spend(4, "opus", 500.0));
        let got = estimate_windows(&samples, &entries, &Remembered::new(), at(5)).0;
        assert_eq!(got[0].utilization, 100.0);
    }

    #[test]
    fn untracked_is_quiet_when_spend_explains_the_meter() {
        let samples: Vec<Sample> = (0..7).map(|h| sample(h, h as f64 * 10.0)).collect();
        let entries: Vec<_> = (0..6).map(|h| spend(h, "opus", 9.0)).collect();
        assert!(untracked(
            &samples,
            &entries,
            &[budget_for("opus", 100.0)],
            "five_hour",
            at(0)
        )
        .is_none());
    }

    #[test]
    fn untracked_needs_budgets_for_most_of_the_spend() {
        let samples: Vec<Sample> = (0..7).map(|h| sample(h, h as f64 * 10.0)).collect();
        let entries: Vec<_> = (0..6).map(|h| spend(h, "sonnet", 1.0)).collect();
        assert!(untracked(
            &samples,
            &entries,
            &[budget_for("opus", 100.0)],
            "five_hour",
            at(0)
        )
        .is_none());
    }

    #[test]
    fn untracked_counts_only_the_current_window_and_scoped_model() {
        let mut samples: Vec<Sample> = (0..3)
            .map(|h| Sample {
                r: Some(at(-50)),
                ..sample(h, h as f64 * 40.0)
            })
            .collect();
        samples.extend((3..6).map(|h| sample(h, (h - 3) as f64 * 10.0)));
        let entries: Vec<_> = (3..6).map(|h| spend(h, "opus-5-5", 50.0)).collect();
        let got = untracked(
            &samples,
            &entries,
            &[budget_for("fable-5-2", 100.0)],
            "seven_day_fable",
            at(0),
        )
        .unwrap();
        assert!(
            (got.points - 20.0).abs() < 1e-9,
            "opus spend does not move the fable meter"
        );
    }

    #[test]
    fn untracked_ignores_small_rises() {
        let samples = vec![sample(0, 0.0), sample(1, 8.0)];
        assert!(untracked(&samples, &[], &[], "five_hour", at(0)).is_none());
    }

    #[test]
    fn untracked_starts_over_after_a_mid_window_reset() {
        // The meter climbed to 100, was reset to 0 with the same reset time
        // (a usage-limit reset), then rose to 8 with no spend.
        let us = [0.0, 50.0, 100.0, 100.0, 0.0, 0.0, 7.0, 8.0];
        let samples: Vec<Sample> = us
            .iter()
            .enumerate()
            .map(|(h, u)| sample(h as i64, *u))
            .collect();
        assert!(untracked(&samples, &[], &[], "seven_day", at(0)).is_none());
    }

    #[test]
    fn untracked_counts_spend_only_after_the_reset() {
        let us = [0.0, 100.0, 0.0, 20.0, 40.0];
        let samples: Vec<Sample> = us
            .iter()
            .enumerate()
            .map(|(h, u)| sample(h as i64, *u))
            .collect();
        // $50 before the reset would explain 50 points; after it, nothing.
        let entries = vec![spend(0, "opus", 50.0)];
        let got = untracked(
            &samples,
            &entries,
            &[budget_for("opus", 100.0)],
            "seven_day",
            at(0),
        )
        .unwrap();
        assert!((got.points - 40.0).abs() < 1e-9, "{}", got.points);
    }

    #[test]
    fn untracked_ignores_readings_that_dip_and_recover() {
        // 60 → 31 → 61 and 7 → 0 → 8 style flicker must not count twice.
        let us = [0.0, 10.0, 20.0, 5.0, 21.0, 12.0, 22.0];
        let samples: Vec<Sample> = us
            .iter()
            .enumerate()
            .map(|(h, u)| sample(h as i64, *u))
            .collect();
        let got = untracked(&samples, &[], &[], "five_hour", at(0)).unwrap();
        assert!((got.points - 22.0).abs() < 1e-9, "{}", got.points);
    }

    #[test]
    fn reading_at_takes_the_last_reading_before_else_the_first_after() {
        let mut samples = vec![sample(1, 10.0), sample(3, 20.0), sample(5, 30.0)];
        // Another window and another reset never count.
        samples.push(Sample {
            w: "seven_day".into(),
            ..sample(2, 99.0)
        });
        samples.push(Sample {
            r: Some(at(300)),
            ..sample(4, 88.0)
        });
        let read = |w: &str, r: i64, t: i64| reading_at(&samples, w, at(r), at(t));
        assert_eq!(read("five_hour", 100, 4), Some(20.0));
        assert_eq!(read("five_hour", 100, 0), Some(10.0));
        assert_eq!(read("seven_day", 100, 9), Some(99.0));
        assert_eq!(read("five_hour", 200, 4), None);
    }

    #[test]
    fn learns_each_models_dollars_per_point() {
        // Opus: $3 per 5 points → $60 per window. Sonnet: $5 per 5 → $100.
        let samples: Vec<Sample> = (0..9).map(|h| sample(h, h as f64 * 5.0)).collect();
        let mut entries: Vec<_> = (0..4).map(|h| spend(h, "opus", 3.0)).collect();
        entries.extend((4..8).map(|h| spend(h, "sonnet", 5.0)));
        let got = calibrate(&samples, &entries);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].model, "opus");
        assert!((got[0].usd - 60.0).abs() < 1e-9);
        assert!(got[0].low_usd < 60.0 && got[0].high_usd > 60.0);
        assert!((got[1].usd - 100.0).abs() < 1e-9);
    }

    #[test]
    fn skips_mixed_foreign_and_reset_stretches() {
        let mut samples: Vec<Sample> = (0..6).map(|h| sample(h, h as f64 * 5.0)).collect();
        samples[5].r = Some(at(200)); // new window
        let entries = vec![
            spend(0, "opus", 1.0),
            spend(0, "sonnet", 1.0), // 50/50: mixed
            // stretch 1: nothing local, meter moved: usage elsewhere
            spend(2, "opus", 3.0),
            spend(3, "opus", 3.0),
            spend(4, "opus", 99.0), // straddles the reset
        ];
        // Only stretches 2 and 3 count: $6 over 10 points.
        let got = calibrate(&samples, &entries);
        assert_eq!(got.len(), 1);
        assert!((got[0].usd - 60.0).abs() < 1e-9);
    }

    #[test]
    fn reads_codex_meters_from_token_count_events() {
        let line = |limit_id: &str| {
            serde_json::json!({
                "timestamp": "2026-09-11T20:09:44.351Z",
                "payload": {"type": "token_count", "rate_limits": {
                    "limit_id": limit_id,
                    "primary": {"used_percent": 6.0, "window_minutes": 300, "resets_at": 1789174877},
                    "secondary": {"used_percent": 30.0, "window_minutes": 10080, "resets_at": 1789447675}
                }}
            })
        };
        let (t, rl) = codex_reading(line("codex")).unwrap();
        let samples: Vec<Sample> = codex_samples(t, &rl).collect();
        assert_eq!(samples.len(), 2, "one per meter");
        let s = samples.iter().find(|s| s.w == "secondary").unwrap();
        assert_eq!(s.u, 30.0);
        assert_eq!(s.t.to_rfc3339(), "2026-09-11T20:09:44.351+00:00");
        assert_eq!(s.r.unwrap().timestamp(), 1789447675);
        assert!(codex_reading(line("premium")).is_none());
    }

    #[test]
    fn a_growing_codex_log_is_read_on_from_its_last_whole_line() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("rollout.jsonl");
        let line = |used: f64| {
            serde_json::json!({
                "timestamp": Utc::now().to_rfc3339(),
                "payload": {"type": "token_count", "rate_limits": {
                    "limit_id": "codex",
                    "primary": {"used_percent": used, "window_minutes": 300, "resets_at": 1789174877}
                }}
            })
            .to_string()
        };
        let since = Utc::now() - Duration::days(1);
        let read = |text: String| -> Vec<f64> {
            fs::write(&path, text).unwrap();
            let logs = codex_logs(dir.path(), since);
            logs[0].samples.iter().map(|s| s.u).collect()
        };
        let (one, two, three) = (line(1.0), line(2.0), line(3.0));
        assert_eq!(read(format!("{one}\n{two}")), [1.0, 2.0]);
        // The unended line is read again, not counted twice.
        assert_eq!(read(format!("{one}\n{two}\n{three}\n")), [1.0, 2.0, 3.0]);
        // A latest-only read in between keeps the history.
        fs::write(&path, format!("{one}\n{two}\n{three}\n{one}\n")).unwrap();
        assert!(latest_codex_reading(dir.path(), since).is_some());
        assert_eq!(codex_logs(dir.path(), since)[0].samples.len(), 4);
        // Rewritten and longer: from the start.
        assert_eq!(
            read(format!("{three}\n\n{two}\n{three}\n{one}\n{two}\n")),
            [3.0, 2.0, 3.0, 1.0, 2.0]
        );
    }

    #[test]
    fn a_codex_log_is_read_again_only_once_it_changes() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("rollout.jsonl");
        let line = |used: f64| {
            serde_json::json!({
                "timestamp": Utc::now().to_rfc3339(),
                "payload": {"type": "token_count", "rate_limits": {
                    "limit_id": "codex",
                    "primary": {"used_percent": used, "window_minutes": 300, "resets_at": 1789174877}
                }}
            })
            .to_string()
                + "\n"
        };
        fs::write(&path, line(5.0)).unwrap();
        let since = Utc::now() - Duration::hours(1);
        assert_eq!(
            latest_codex_reading(dir.path(), since).unwrap().1["primary"]["used_percent"],
            5.0
        );
        let first = codex_logs(dir.path(), since);
        assert_eq!(first.len(), 1);
        assert_eq!(
            first[0].samples.len(),
            1,
            "a latest-only cache hit is not history"
        );
        assert!(
            Arc::ptr_eq(&first[0], &codex_logs(dir.path(), since)[0]),
            "unchanged: reused"
        );

        let mut writer = OpenOptions::new().append(true).open(&path).unwrap();
        writer.write_all(b"\xff\n").unwrap();
        writer.write_all(line(7.0).as_bytes()).unwrap();
        let (_, last) = latest_codex_reading(dir.path(), since).unwrap();
        assert_eq!(last["primary"]["used_percent"], 7.0);
        let grown = codex_logs(dir.path(), since);
        assert_eq!(grown[0].samples.len(), 2, "grown: all readings retained");
        assert_eq!(grown[0].last.as_ref().unwrap().1, last);
    }

    #[test]
    #[ignore = "synthetic per-file benchmark; run with --ignored --nocapture"]
    fn bench_codex_quota_lookup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rollout.jsonl");
        let output = format!("{{\"payload\":{{\"output\":\"{}\"}}}}\n", "x".repeat(4096));
        let mut file = std::io::BufWriter::new(fs::File::create(&path).unwrap());
        for i in 0..1024 {
            file.write_all(output.as_bytes()).unwrap();
            writeln!(file, r#"{{"timestamp":"2026-09-11T20:09:44Z","payload":{{"rate_limits":{{"primary":{{"used_percent":{}}}}}}}}}"#, i % 100).unwrap();
        }
        file.flush().unwrap();
        let meta = fs::metadata(&path).unwrap();
        let read =
            |full| read_codex_log(&path, meta.len(), meta.modified().unwrap(), full, None).unwrap();
        let expected = read(true).last.expect("fixture contains meter readings");
        assert_eq!(read(false).last, Some(expected));
        let mut times = [Vec::new(), Vec::new()];
        for run in 0..21 {
            for i in [run % 2, 1 - run % 2] {
                let start = Instant::now();
                std::hint::black_box(read(i == 0));
                times[i].push(start.elapsed());
            }
        }
        for t in &mut times {
            t.sort();
        }
        eprintln!(
            "{} bytes, warm filesystem, median of 21: history {:?}, latest {:?}",
            meta.len(),
            times[0][10],
            times[1][10]
        );
    }

    #[test]
    #[ignore = "reads this machine's Codex logs"]
    fn live_codex_budgets() {
        use std::time::Instant;
        let parser = crate::usage::parser::UsageParser::new();
        let since = Utc::now() - Duration::days(LOOKBACK_DAYS);
        let priced = |provider: &str| -> Vec<_> {
            parser
                .priced_entries_since(provider, since.with_timezone(&Local))
                .into_iter()
                .map(|(t, name, key, usd)| (t.with_timezone(&Utc), name, key, usd))
                .collect()
        };
        for provider in ["claude", "codex"] {
            let t = Instant::now();
            let n = priced(provider).len();
            let cold = t.elapsed();
            let t = Instant::now();
            priced(provider);
            println!(
                "{provider}: {n} entries, priced cold {cold:?}, warm {:?}",
                t.elapsed()
            );
        }
        let entries = priced("codex");
        for window in ["primary", "secondary"] {
            let t = Instant::now();
            let mut samples: Vec<Sample> = codex_logs(&parser.codex_dir(), since)
                .iter()
                .flat_map(|log| log.samples.iter().filter(|s| s.w == window).cloned())
                .collect();
            let read = t.elapsed();
            samples.sort_by_key(|s| s.t);
            let t = Instant::now();
            let got = calibrate(&samples, &entries);
            println!(
                "{window}: {} readings, log read {read:?}, calibrate {:?} → {got:?}",
                samples.len(),
                t.elapsed()
            );
        }
    }

    #[test]
    #[ignore = "reads this machine's logs and a copy of its meter samples"]
    fn live_budget_compute() {
        use std::time::Instant;
        let Ok(samples) = std::env::var("TM_BENCH_SAMPLES") else {
            return;
        };
        let _ = SAMPLES_FILE.set(PathBuf::from(samples));
        let parser = crate::usage::parser::UsageParser::new();
        let since = Utc::now() - Duration::days(3);
        let bars: Bars = vec![
            ("five_hour".into(), Utc::now() - Duration::hours(3)),
            ("seven_day".into(), since),
            ("seven_day_fable".into(), since),
        ];
        let t = Instant::now();
        compute(&parser, "claude", &bars, Vec::new());
        println!("budget cold (parse logs): {:?}", t.elapsed());
        if std::env::var("TM_BENCH_LOOP").as_deref() == Ok("budget") {
            for _ in 0..400 {
                parser.clear_payload_cache();
                compute(&parser, "claude", &bars, Vec::new());
            }
            return;
        }
        for _ in 0..3 {
            parser.clear_payload_cache();
            let t = Instant::now();
            let got = compute(&parser, "claude", &bars, Vec::new());
            println!(
                "budget recompute: {:?} (spend {:.2})",
                t.elapsed(),
                got[1].spend
            );
        }
        let t = Instant::now();
        let n = meter_samples(
            &parser,
            "claude",
            Utc::now() - Duration::days(LOOKBACK_DAYS),
        )
        .len();
        println!("  of which meter samples read: {:?} ({n})", t.elapsed());
    }

    #[test]
    fn samples_are_read_again_only_from_where_the_last_read_stopped() {
        use std::io::Write as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("samples.jsonl");
        let line = |h: i64, u: f64| serde_json::to_string(&sample(h, u)).unwrap() + "\n";
        let count = || with_samples(&path, |s| s.iter().map(|s| s.u).collect::<Vec<_>>());
        fs::write(&path, line(0, 1.0) + &line(1, 2.0)).unwrap();
        assert_eq!(count(), [1.0, 2.0]);
        // A whole line and half of the next: only the whole one is taken.
        let next = line(3, 4.0);
        let (head, tail) = next.split_at(10);
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        write!(file, "{}{head}", line(2, 3.0)).unwrap();
        assert_eq!(count(), [1.0, 2.0, 3.0]);
        write!(file, "{tail}").unwrap();
        assert_eq!(count(), [1.0, 2.0, 3.0, 4.0]);
        // Rewritten shorter, as a trim does: read from the start again.
        fs::write(&path, line(5, 9.0)).unwrap();
        assert_eq!(count(), [9.0]);
    }

    #[test]
    fn needs_ten_points_before_answering() {
        let samples: Vec<Sample> = (0..3).map(|h| sample(h, h as f64 * 4.0)).collect();
        let entries = vec![spend(0, "opus", 1.0), spend(1, "opus", 1.0)];
        assert!(calibrate(&samples, &entries).is_empty());
    }

    fn budget(spend: f64) -> PlanBudget {
        PlanBudget {
            spend,
            models: Vec::new(),
            untracked: None,
        }
    }

    fn published_spend(key: &Key) -> Option<(DateTime<Utc>, f64)> {
        lock(&PUBLISHED)
            .get(key)
            .map(|(since, budget)| (*since, budget.spend))
    }

    /// A bar the page asked for just now, with what the last cycle published.
    fn refreshed(key: &Key, since: DateTime<Utc>, spend: f64) {
        let asked = Instant::now();
        lock(&JOBS).insert(key.clone(), Job { since, asked });
        lock(&PUBLISHED).insert(key.clone(), (since, budget(spend)));
    }

    // The statics are shared by every test in the crate, so each test uses
    // keys of its own.
    #[test]
    fn publish_staged_merges_per_key_and_never_regresses() {
        let kept: Key = ("test-publish-kept".into(), "w".into());
        let moved: Key = ("test-publish-moved".into(), "w".into());
        let newer: Key = ("test-publish-newer".into(), "w".into());
        stage(kept.clone(), at(0), budget(1.0));
        stage(moved.clone(), at(0), budget(2.0));
        stage(newer.clone(), at(10), budget(3.0));
        publish_staged();

        // The next cycle restages only some bars, one for an older window.
        stage(moved.clone(), at(1), budget(20.0));
        stage(newer.clone(), at(0), budget(30.0));
        publish_staged();

        assert_eq!(
            published_spend(&kept),
            Some((at(0), 1.0)),
            "unstaged keys survive"
        );
        assert_eq!(published_spend(&moved), Some((at(1), 20.0)));
        assert_eq!(
            published_spend(&newer),
            Some((at(10), 3.0)),
            "an older window never replaces a newer one"
        );
    }

    /// A parser over a temp dir holding one Claude request at each time.
    fn claude_state(times: &[DateTime<Utc>]) -> (tempfile::TempDir, AppState) {
        let dir = tempfile::TempDir::new().unwrap();
        let claude_dir = dir.path().join("claude");
        let codex_dir = dir.path().join("codex");
        fs::create_dir_all(&claude_dir).unwrap();
        let lines: Vec<String> = times
            .iter()
            .enumerate()
            .map(|(i, t)| {
                format!(
                    r#"{{"type":"assistant","timestamp":"{}","requestId":"req_{i}","message":{{"id":"msg_{i}","model":"claude-sonnet-4-6-20260301","usage":{{"input_tokens":1000,"output_tokens":500}},"stop_reason":"end_turn"}}}}"#,
                    t.to_rfc3339()
                )
            })
            .collect();
        fs::write(claude_dir.join("session.jsonl"), lines.join("\n")).unwrap();
        let mut state = AppState::new();
        state.usage_access_enabled.store(true, Ordering::SeqCst);
        state.parser = std::sync::Arc::new(UsageParser::with_dirs(claude_dir, codex_dir));
        (dir, state)
    }

    fn priced_since(state: &AppState, since: DateTime<Utc>) -> f64 {
        state
            .parser
            .priced_entries_since("claude", since.with_timezone(&Local))
            .iter()
            .map(|e| e.3)
            .sum()
    }

    #[tokio::test]
    async fn unseen_bar_is_computed_inline() {
        let now = Utc::now();
        let (_dir, state) = claude_state(&[now - Duration::hours(1)]);
        let since = now - Duration::hours(5);
        let key: Key = ("claude".into(), "test-unseen".into());

        let got = get_plan_budget_inner(&state, key.0.clone(), key.1.clone(), since)
            .await
            .expect("the first ask is answered, not left empty");
        let fixture = priced_since(&state, since);
        assert!(fixture > 0.0, "guard: the fixture has spend");
        assert!((got.spend - fixture).abs() < 1e-12);
        assert_eq!(published_spend(&key), Some((since, got.spend)));
        assert!(
            registered().contains(&(key, since)),
            "the cycle refreshes it"
        );
    }

    #[tokio::test]
    async fn new_window_since_recomputes() {
        let now = Utc::now();
        let (_dir, state) = claude_state(&[now - Duration::hours(4), now - Duration::hours(1)]);
        let (old, new) = (now - Duration::hours(5), now - Duration::hours(2));
        let key: Key = ("claude".into(), "test-new-window".into());
        refreshed(&key, old, 99.0);

        let same = get_plan_budget_inner(&state, key.0.clone(), key.1.clone(), old).await;
        assert_eq!(same.map(|b| b.spend), Some(99.0), "same window: published");

        let got = get_plan_budget_inner(&state, key.0.clone(), key.1.clone(), new)
            .await
            .expect("a new window is computed inline");
        let fixture = priced_since(&state, new);
        assert!(
            fixture > 0.0 && fixture < priced_since(&state, old),
            "guard: only the later request is in the new window"
        );
        assert!((got.spend - fixture).abs() < 1e-12);
        assert_eq!(published_spend(&key), Some((new, got.spend)));
    }

    #[tokio::test]
    async fn reset_rounding_is_the_same_window() {
        let now = Utc::now();
        let (_dir, state) = claude_state(&[now - Duration::hours(1)]);
        let since = now - Duration::hours(5);
        // The CLI probe and the statusline round the same reset a minute apart.
        let rounded = since - Duration::seconds(60);
        let key: Key = ("claude".into(), "test-rounding".into());
        refreshed(&key, since, 99.0);
        assert!(
            priced_since(&state, rounded) > 0.0,
            "guard: a compute differs"
        );

        for _ in 0..2 {
            let got = get_plan_budget_inner(&state, key.0.clone(), key.1.clone(), rounded).await;
            assert_eq!(got.map(|b| b.spend), Some(99.0), "served from PUBLISHED");
        }
        // The cycle recomputes the start it was last asked for.
        stage(key.clone(), rounded, budget(5.0));
        publish_staged();
        assert_eq!(published_spend(&key), Some((rounded, 5.0)));
    }

    #[test]
    fn a_reading_is_dated_when_it_was_taken() {
        let now = at(10);
        assert_eq!(
            reading_time(&at(4).to_rfc3339(), now),
            at(4),
            "a statusline reading"
        );
        assert_eq!(
            reading_time(&at(12).to_rfc3339(), now),
            now,
            "never in the future"
        );
        assert_eq!(reading_time("", now), now, "none given");
    }

    #[test]
    fn spend_is_dated_by_request_not_by_archived_hour() {
        use crate::usage::archive::ArchiveManager;
        use chrono::Timelike;
        // Two requests in an hour the archive has since taken.
        let hour = Local::now() - Duration::hours(3);
        let hour = hour - Duration::seconds(i64::from(hour.num_seconds_from_midnight() % 3600));
        let hour = hour.with_nanosecond(0).unwrap();
        let (early, late) = (hour + Duration::minutes(10), hour + Duration::minutes(40));
        let (dir, state) = claude_state(&[early.with_timezone(&Utc), late.with_timezone(&Utc)]);
        let archive = ArchiveManager::new(dir.path());
        let (entries, _, _) = state.parser.load_entries("claude", None);
        let now = Local::now();
        let archived = archive.archive_completed_hours(
            &entries,
            "local:claude",
            "claude",
            now.date_naive(),
            now.hour() as u8,
        );
        assert_eq!(archived, 1, "guard: the hour is archived");
        state.parser.set_archive(archive);
        let (merged, _, _) = state.parser.load_entries("claude", Some(hour.date_naive()));
        assert_eq!(
            merged.iter().map(|e| e.timestamp).collect::<Vec<_>>(),
            vec![hour],
            "guard: the views read the hour as one row at its top"
        );

        let rows = state.parser.priced_entries_since("claude", hour);
        assert_eq!(
            rows.iter().map(|r| r.0).collect::<Vec<_>>(),
            vec![early, late],
            "each request at its own time"
        );
        // A window that opened between the two holds only the later one.
        let since = (hour + Duration::minutes(30)).with_timezone(&Utc);
        let bars = [("test-archived".into(), since)];
        let got = &compute(&state.parser, "claude", &bars, Vec::new())[0];
        assert!(rows[1].3 > 0.0, "guard: the request is priced");
        assert!((got.spend - rows[1].3).abs() < 1e-12, "spend {}", got.spend);

        // Another device's spend in the window counts too; before it does not.
        let peer = |t: DateTime<Utc>| (t, "Sonnet".into(), "sonnet".into(), 2.0);
        let remote = vec![peer(since - Duration::minutes(1)), peer(since)];
        let got = &compute(&state.parser, "claude", &bars, remote)[0];
        assert!(
            (got.spend - rows[1].3 - 2.0).abs() < 1e-12,
            "spend {}",
            got.spend
        );
    }

    #[tokio::test]
    async fn bar_out_of_the_refresh_is_recomputed() {
        let now = Utc::now();
        let (_dir, state) = claude_state(&[now - Duration::hours(1)]);
        let since = now - Duration::hours(5);
        let key: Key = ("claude".into(), "test-dropped".into());
        // Published before the bar went unasked for ASK_TTL and left JOBS.
        lock(&PUBLISHED).insert(key.clone(), (since, budget(99.0)));

        let got = get_plan_budget_inner(&state, key.0.clone(), key.1.clone(), since)
            .await
            .expect("answered");
        let fixture = priced_since(&state, since);
        assert!(fixture > 0.0, "guard: the fixture has spend");
        assert!((got.spend - fixture).abs() < 1e-12, "not the old result");
        assert_eq!(published_spend(&key), Some((since, got.spend)));
        assert!(
            registered().contains(&(key, since)),
            "the cycle refreshes it"
        );
    }

    #[tokio::test]
    async fn a_provider_is_recomputed_only_once_its_inputs_move() {
        // Codex, which no other test registers: the statics are shared.
        let dir = tempfile::TempDir::new().unwrap();
        let codex_dir = dir.path().join("codex");
        fs::create_dir_all(&codex_dir).unwrap();
        let log = codex_dir.join("rollout.jsonl");
        fs::write(&log, "{}\n").unwrap();
        let mut state = AppState::new();
        state.usage_access_enabled.store(true, Ordering::SeqCst);
        state.parser = Arc::new(UsageParser::with_dirs(dir.path().join("claude"), codex_dir));
        let since = Utc::now() - Duration::hours(5);
        get_plan_budget_inner(&state, "codex".into(), "test-due".into(), since).await;
        let codex_due = || due(&state.parser).iter().any(|(p, _)| p == "codex");
        assert!(codex_due(), "never refreshed");

        let epoch = crate::usage::pricing::pricing_epoch();
        refresh(&state, "codex".into(), vec![("test-due".into(), since)]).await;
        publish_staged();
        // Another test setting prices meanwhile rightly makes it due.
        assert!(
            !codex_due() || crate::usage::pricing::pricing_epoch() != epoch,
            "nothing it depends on moved"
        );

        OpenOptions::new()
            .append(true)
            .open(&log)
            .unwrap()
            .write_all(b"{}\n")
            .unwrap();
        assert!(
            state.parser.invalidate_if_changed(),
            "guard: the sweep sees it"
        );
        assert!(codex_due(), "its logs changed");
    }
}
