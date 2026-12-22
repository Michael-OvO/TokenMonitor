// ─────────────────────────────────────────────────────────────────────────────
// Usage archive — persistent hourly aggregate storage
//
// Prevents data loss when source JSONL files (local .claude/ or remote servers)
// are deleted or become inaccessible. Completed hours are archived into compact
// per-month JSONL files under {app_data_dir}/usage-archive/.
//
// Storage layout:
//   {app_data_dir}/usage-archive/
//   ├── local/
//   │   ├── claude/2026-04.jsonl
//   │   └── codex/2026-04.jsonl
//   ├── devices/
//   │   └── {alias}/2026-04.jsonl
//   └── .archive-state.json
//
// Dedup strategy: time-boundary partitioning.
// Archive covers hours [0..frontier]. Live source covers (frontier..now].
// Zero overlap = zero double counting.
// ─────────────────────────────────────────────────────────────────────────────

use super::parser::ParsedEntry;
use chrono::{
    Datelike, Duration, Local, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Timelike,
};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

// ─────────────────────────────────────────────────────────────────────────────
// Archived hourly aggregate record
// ─────────────────────────────────────────────────────────────────────────────

/// Compact per-hour per-model aggregate. ~100 bytes per JSON line.
/// Provider amounts are preserved; other costs are recalculated with current pricing.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ArchivedHourly {
    /// Date: "2026-04-11"
    pub d: String,
    /// Hour: 0-23
    pub h: u8,
    /// Model key (normalized, e.g. "sonnet-4-6")
    pub mk: String,
    /// Model display name (e.g. "Sonnet 4.6")
    pub mn: String,
    /// Exact model ID from the source log, retained for future re-normalization.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billed_cost: Option<f64>,
    /// Input tokens
    #[serde(rename = "in")]
    pub input_tokens: u64,
    /// Output tokens
    pub out: u64,
    /// Cache creation 5m tokens
    pub c5: u64,
    /// Cache creation 1h tokens
    pub c1: u64,
    /// Cache read tokens
    pub cr: u64,
    /// Web search requests
    pub ws: u64,
    /// Provider: "claude" or "codex"
    pub p: String,
}

impl ArchivedHourly {
    /// Bucket identity used for import deduplication: (date, hour, model_key,
    /// provider). Two records sharing this key describe the same hour/model and
    /// are merged rather than appended.
    fn bucket_key(&self) -> (String, u8, String, String) {
        (self.d.clone(), self.h, self.mk.clone(), self.p.clone())
    }

    /// Cursor usage is account-scoped (same cloud bill on every machine), not
    /// per-device. Rows tagged `p = "cursor"` must live under `local:cursor`.
    fn is_shared_cursor(&self) -> bool {
        self.p == "cursor"
    }

    /// Merge another record of the SAME bucket into this one by taking the
    /// field-wise maximum of every token count. This is the dedup rule that
    /// makes import idempotent: re-importing identical data is a no-op
    /// (`max(x, x) == x`), and importing a partial-hour snapshot onto a fuller
    /// one keeps the larger value (no loss, no double counting). Returns true
    /// if any field changed.
    fn merge_max_from(&mut self, other: &ArchivedHourly) -> bool {
        let before = (
            self.input_tokens,
            self.out,
            self.c5,
            self.c1,
            self.cr,
            self.ws,
            self.billed_cost,
        );
        self.input_tokens = self.input_tokens.max(other.input_tokens);
        self.out = self.out.max(other.out);
        self.c5 = self.c5.max(other.c5);
        self.c1 = self.c1.max(other.c1);
        self.cr = self.cr.max(other.cr);
        self.ws = self.ws.max(other.ws);
        self.billed_cost = match (self.billed_cost, other.billed_cost) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        if self.mn.is_empty() && !other.mn.is_empty() {
            self.mn = other.mn.clone();
        }
        if self.raw_model.is_some()
            && other.raw_model.is_some()
            && self.raw_model != other.raw_model
        {
            self.raw_model = None;
        }
        before
            != (
                self.input_tokens,
                self.out,
                self.c5,
                self.c1,
                self.cr,
                self.ws,
                self.billed_cost,
            )
    }

    /// A new bucket for `entry`'s hour and model, empty: [`Self::add_entry`]
    /// fills it.
    fn for_entry(entry: &ParsedEntry, provider: &str) -> Self {
        let known = crate::models::known_model_from_raw(&entry.model);
        ArchivedHourly {
            d: entry.timestamp.date_naive().format("%Y-%m-%d").to_string(),
            h: entry.timestamp.hour() as u8,
            mk: crate::models::pricing_model_key(&entry.model),
            mn: known.display_name,
            billed_cost: None,
            raw_model: Some(entry.model.to_string()),
            input_tokens: 0,
            out: 0,
            c5: 0,
            c1: 0,
            cr: 0,
            ws: 0,
            p: provider.to_string(),
        }
    }

    /// What this bucket costs: its provider amount, else its tokens priced
    /// now, as a query prices an archived row.
    fn cost(&self) -> f64 {
        self.billed_cost.unwrap_or_else(|| {
            crate::usage::pricing::calculate_cost_for_key(
                &self.mk,
                self.input_tokens,
                self.out,
                self.c5,
                self.c1,
                self.cr,
                self.ws,
            ) * crate::usage::pricing::provider_multiplier(
                self.raw_model.as_deref().unwrap_or(&self.mk),
            )
        })
    }

    /// Count one more log row of this bucket's hour and model.
    fn add_entry(&mut self, entry: &ParsedEntry) {
        // ponytail: one raw ID per normalized hourly bucket; use a list if
        // mixed aliases in one bucket ever need forensic fidelity.
        if self.raw_model.as_deref() != Some(&*entry.model) {
            self.raw_model = None;
        }
        if self.billed_cost.is_some() || entry.billed_cost.is_some() {
            self.billed_cost = Some(self.cost() + entry.cost_usd());
        }
        self.input_tokens += entry.input_tokens;
        self.out += entry.output_tokens;
        self.c5 += entry.cache_creation_5m_tokens;
        self.c1 += entry.cache_creation_1h_tokens;
        self.cr += entry.cache_read_tokens;
        self.ws += entry.web_search_requests;
    }

    /// Add another bucket of the same hour and model: usage of a second
    /// account, unlike [`Self::merge_max_from`]'s second copy of the same
    /// usage. Each side is costed with its own model before they are summed.
    fn add_from(&mut self, other: &ArchivedHourly) {
        if self.billed_cost.is_some() || other.billed_cost.is_some() {
            self.billed_cost = Some(self.cost() + other.cost());
        }
        if self.raw_model != other.raw_model {
            self.raw_model = None;
        }
        if self.mn.is_empty() {
            self.mn = other.mn.clone();
        }
        self.input_tokens += other.input_tokens;
        self.out += other.out;
        self.c5 += other.c5;
        self.c1 += other.c1;
        self.cr += other.cr;
        self.ws += other.ws;
    }
}

/// Per-source result of an import merge.
#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSourceStats {
    /// Source key the records were merged into (e.g. "local:claude").
    pub source_key: String,
    /// Number of records read from the import file for this source.
    pub seen: usize,
    /// Number of NEW buckets created (no existing record for that identity).
    pub new_buckets: usize,
    /// Records that collided with an existing/earlier bucket and were merged
    /// (deduplicated) instead of added — the "去重" count.
    pub deduped: usize,
}

// ─────────────────────────────────────────────────────────────────────────────
// Archive state — tracks last archived hour per source
// ─────────────────────────────────────────────────────────────────────────────

const STATE_VERSION: u32 = 1;

/// Session key prefix of synthetic archive rows. They are bucketed per hour
/// and model, so they carry no real session.
const ARCHIVE_SESSION_PREFIX: &str = "archive:";

pub(crate) fn is_archive_session_key(session_key: &str) -> bool {
    session_key.starts_with(ARCHIVE_SESSION_PREFIX)
}

#[derive(Serialize, Deserialize, Clone)]
struct ArchiveState {
    version: u32,
    /// Maps source key → last archived hour as "YYYY-MM-DDTHH"
    /// e.g. "local:claude" → "2026-04-11T14"
    sources: HashMap<String, String>,
    /// The Claude roots `local:claude` holds the hours of, by
    /// [`crate::usage::integrations::claude_root_key`]. `None` until the first
    /// check, which takes the roots of the time as archived already.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    claude_roots: Option<HashMap<String, ClaudeRootRecord>>,
    /// The last fold into `local:claude` that completed; see
    /// [`ArchiveManager::fold_claude`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_fold: Option<String>,
}

impl Default for ArchiveState {
    fn default() -> Self {
        Self {
            version: STATE_VERSION,
            sources: HashMap::new(),
            claude_roots: None,
            last_fold: None,
        }
    }
}

/// What `local:claude` holds of one Claude root.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct ClaudeRootRecord {
    /// In use: the periodic archive takes its hours.
    active: bool,
    /// When it left: the frontier then ("YYYY-MM-DDTHH"), the last hour
    /// archived with it. `None` while active, or if it left before any hour
    /// was archived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    covered_to: Option<String>,
    /// Which directory it is, whatever its path: see [`root_identity`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    identity: Option<String>,
}

impl ClaudeRootRecord {
    fn held(key: &str) -> Self {
        Self {
            active: true,
            covered_to: None,
            identity: root_identity(key),
        }
    }
}

/// What stays the same when a root is renamed or reached by another path (a
/// symlink, another case): its inode and creation time. The device number is
/// left out, as it can change between boots. `None` when the directory cannot
/// be read, or its file system keeps no creation time (inodes alone are reused).
fn root_identity(key: &str) -> Option<String> {
    let meta = fs::metadata(key).ok().filter(fs::Metadata::is_dir)?;
    let created = meta
        .created()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .filter(|age| !age.is_zero())?;
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(not(unix))]
    let inode = 0;
    Some(format!("{inode}:{}", created.as_nanos()))
}

fn frontier_string(frontier: ArchiveFrontier) -> String {
    format!("{}T{:02}", frontier.date.format("%Y-%m-%d"), frontier.hour)
}

fn parse_frontier(s: &str) -> Option<ArchiveFrontier> {
    let (date_str, hour_str) = s.split_once('T')?;
    let date = NaiveDate::parse_from_str(date_str, "%Y-%m-%d").ok()?;
    let hour: u8 = hour_str.parse().ok()?;
    (hour < 24).then_some(ArchiveFrontier { date, hour })
}

/// Claude roots whose hours `local:claude` lacks up to `frontier`, to be added
/// once ([`ArchiveManager::fold_claude`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeFoldPlan {
    pub frontier: ArchiveFrontier,
    /// Each root's key, and the last hour the archive already holds of it
    /// (`None`: none). Its hours after that, up to `frontier`, are folded.
    pub roots: Vec<(String, Option<ArchiveFrontier>)>,
}

/// Parsed archive frontier: (date, hour) inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveFrontier {
    pub date: NaiveDate,
    pub hour: u8,
}

impl ArchiveFrontier {
    /// Returns true if (entry_date, entry_hour) is within the archived range,
    /// i.e. at or before this frontier.
    pub fn covers(&self, entry_date: NaiveDate, entry_hour: u8) -> bool {
        entry_date < self.date || (entry_date == self.date && entry_hour <= self.hour)
    }

    /// Returns true if nothing new can be archived — frontier is already
    /// at the hour before (current_date, current_hour), or somehow ahead.
    pub fn is_up_to_date(&self, current_date: NaiveDate, current_hour: u8) -> bool {
        let (prev_date, prev_hour) = if current_hour == 0 {
            (current_date.pred_opt().unwrap_or(current_date), 23)
        } else {
            (current_date, current_hour - 1)
        };
        // Already at prev_hour, or ahead of current.
        (self.date == prev_date && self.hour == prev_hour)
            || self.date > current_date
            || (self.date == current_date && self.hour >= current_hour)
    }
}

impl ArchiveState {
    fn get_frontier(&self, source_key: &str) -> Option<ArchiveFrontier> {
        // "2026-04-11T14"
        parse_frontier(self.sources.get(source_key)?)
    }

    fn set_frontier(&mut self, source_key: &str, frontier: ArchiveFrontier) {
        self.sources
            .insert(source_key.to_string(), frontier_string(frontier));
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// ArchiveManager
// ─────────────────────────────────────────────────────────────────────────────

/// Last scanned (date, hour, source stamp) per source key.
type ScanAttempts = HashMap<String, (NaiveDate, u8, u64)>;

/// A peer export file's mtime at its merge, by file name.
pub type MergedPeerFiles = HashMap<String, Option<std::time::SystemTime>>;

/// `.merged-peers.json`: the sync folder the peer files were merged from.
#[derive(Serialize, Deserialize)]
struct MergedPeers {
    folder: String,
    files: MergedPeerFiles,
}

#[derive(Clone)]
pub struct ArchiveManager {
    base_dir: PathBuf,
    /// Shared by clones, since `UsageParser::archive()` hands out copies.
    attempts: Arc<Mutex<ScanAttempts>>,
    /// `.archive-state.json` as last read or saved, shared by clones: every
    /// view compute reads a frontier per device, several times over.
    state: Arc<Mutex<Option<ArchiveState>>>,
    /// Held by every read or write of the archive files and of the state, so
    /// none sees a fold half done or loses another's state change. See
    /// [`Self::exclusive`].
    io: Arc<Mutex<()>>,
}

thread_local! {
    /// Whether this thread holds an archive's `io` lock: the writers call one
    /// another (an import folds Cursor rows by importing them), so a nested
    /// call goes on under the outer one's hold. By the locks' addresses, so
    /// another archive's lock is still taken.
    static ARCHIVE_IO_HELD: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

/// A hold of the archive `io` lock; see [`ArchiveManager::exclusive`]. A
/// nested hold of a lock this thread holds holds nothing and releases nothing.
pub struct ArchiveIo<'a> {
    guard: Option<MutexGuard<'a, ()>>,
    lock: usize,
}

impl Drop for ArchiveIo<'_> {
    fn drop(&mut self) {
        if self.guard.is_some() {
            ARCHIVE_IO_HELD.with(|held| {
                let mut held = held.borrow_mut();
                if let Some(at) = held.iter().rposition(|&lock| lock == self.lock) {
                    held.remove(at);
                }
            });
        }
    }
}

impl ArchiveManager {
    pub fn new(app_data_dir: &Path) -> Self {
        Self {
            base_dir: app_data_dir.join("usage-archive"),
            attempts: Arc::new(Mutex::new(HashMap::new())),
            state: Arc::default(),
            io: Arc::default(),
        }
    }

    /// Hold the archive for one read or write. Taken again on the thread
    /// that holds it, it does nothing; never held across an `await`.
    pub fn exclusive(&self) -> ArchiveIo<'_> {
        let lock = Arc::as_ptr(&self.io) as usize;
        if ARCHIVE_IO_HELD.with(|held| held.borrow().contains(&lock)) {
            return ArchiveIo { guard: None, lock };
        }
        let guard = self.io.lock().unwrap_or_else(|p| p.into_inner());
        ARCHIVE_IO_HELD.with(|held| held.borrow_mut().push(lock));
        ArchiveIo {
            guard: Some(guard),
            lock,
        }
    }

    /// Returns true at most once per (date, hour, stamp) for a source. A frontier
    /// with no entries in the previous hour never becomes "up to date", so without
    /// this every tick would reload the source's full history for nothing.
    /// `stamp` identifies the source's content (0 when the caller has none).
    pub fn should_scan(&self, source: &str, date: NaiveDate, hour: u8, stamp: u64) -> bool {
        let mut attempts = self.attempts.lock().unwrap();
        if attempts.get(source) == Some(&(date, hour, stamp)) {
            return false;
        }
        attempts.insert(source.to_string(), (date, hour, stamp));
        true
    }

    fn state_path(&self) -> PathBuf {
        self.base_dir.join(".archive-state.json")
    }

    /// Read the state, from the file only the first time: `save_state` keeps
    /// the copy in memory in step with it.
    fn read_state<T>(&self, read: impl FnOnce(&ArchiveState) -> T) -> T {
        let mut cached = self.state.lock().unwrap();
        read(
            cached.get_or_insert_with(|| match fs::read_to_string(self.state_path()) {
                Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
                Err(_) => ArchiveState::default(),
            }),
        )
    }

    fn load_state(&self) -> ArchiveState {
        self.read_state(ArchiveState::clone)
    }

    fn save_state(&self, state: &ArchiveState) -> bool {
        let saved = atomic_write_json(&self.state_path(), state);
        if let Err(e) = &saved {
            tracing::warn!("Failed to save archive state: {e}");
        }
        // A failed write left the file as it was: read that again.
        *self.state.lock().unwrap() = saved.is_ok().then(|| state.clone());
        saved.is_ok()
    }

    /// Get the archive frontier (inclusive) for a source.
    /// Returns None if no data has been archived for this source.
    pub fn frontier(&self, source_key: &str) -> Option<ArchiveFrontier> {
        self.read_state(|state| state.get_frontier(source_key))
    }

    fn merged_peers_path(&self) -> PathBuf {
        self.base_dir.join(".merged-peers.json")
    }

    /// The mtime each peer export file in the sync `folder` had when it was
    /// merged into this archive, by file name. Kept with the archive, so a
    /// reset forgets it too; empty after a change of folder.
    pub fn merged_peers(&self, folder: &str) -> MergedPeerFiles {
        fs::read_to_string(self.merged_peers_path())
            .ok()
            .and_then(|content| serde_json::from_str::<MergedPeers>(&content).ok())
            .filter(|merged| merged.folder == folder)
            .map(|merged| merged.files)
            .unwrap_or_default()
    }

    pub fn save_merged_peers(&self, folder: &str, files: &MergedPeerFiles) {
        let merged = MergedPeers {
            folder: folder.to_string(),
            files: files.clone(),
        };
        if let Err(e) = atomic_write_json(&self.merged_peers_path(), &merged) {
            tracing::warn!("Failed to save the merged peer files: {e}");
        }
    }

    /// Archive completed hours from parsed entries.
    ///
    /// Only archives hours strictly before `current_hour` on `current_date`.
    /// Hours already covered by the frontier are skipped.
    /// Returns the number of aggregate records written.
    pub fn archive_completed_hours(
        &self,
        entries: &[ParsedEntry],
        source_key: &str,
        provider: &str,
        current_date: NaiveDate,
        current_hour: u8,
    ) -> usize {
        if entries.is_empty() {
            return 0;
        }
        let _io = self.exclusive();

        let mut state = self.load_state();
        let frontier = state.get_frontier(source_key);

        // Aggregate entries into (date, hour, model_key) buckets,
        // skipping already-archived and not-yet-completed hours.
        let mut aggregates: HashMap<(String, u8, String), ArchivedHourly> =
            HashMap::with_capacity(entries.len().min(256));

        for entry in entries {
            let entry_date = entry.timestamp.date_naive();
            let entry_hour = entry.timestamp.hour() as u8;

            // Skip if this hour is not yet completed (at or after current hour today).
            if entry_date > current_date
                || (entry_date == current_date && entry_hour >= current_hour)
            {
                continue;
            }

            // Skip if already covered by the frontier.
            if let Some(ref f) = frontier {
                if f.covers(entry_date, entry_hour) {
                    continue;
                }
            }

            let key = (
                entry_date.format("%Y-%m-%d").to_string(),
                entry_hour,
                crate::models::pricing_model_key(&entry.model),
            );
            aggregates
                .entry(key)
                .or_insert_with(|| ArchivedHourly::for_entry(entry, provider))
                .add_entry(entry);
        }

        if aggregates.is_empty() {
            return 0;
        }

        // Group by YYYY-MM for file output.
        let mut by_month: HashMap<String, Vec<&ArchivedHourly>> = HashMap::new();
        for agg in aggregates.values() {
            let month_key = agg.d.get(..7).unwrap_or(&agg.d); // "2026-04"
            by_month.entry(month_key.to_string()).or_default().push(agg);
        }

        // Ensure source directory exists.
        let source_dir = self.source_dir(source_key);
        if let Err(e) = fs::create_dir_all(&source_dir) {
            tracing::warn!("Failed to create archive dir {source_dir:?}: {e}");
            return 0;
        }

        // Append to monthly files. Query merge drops live entries for every
        // hour the frontier covers, so only hours that actually landed may
        // advance it — and never past a month whose append failed.
        let mut count = 0;
        let mut written_months: HashSet<&str> = HashSet::new();
        let mut earliest_failed: Option<&str> = None;
        for (month_key, records) in &by_month {
            let file_path = source_dir.join(format!("{month_key}.jsonl"));
            let mut lines = String::new();
            let mut n = 0;
            for record in records {
                match serde_json::to_string(record) {
                    Ok(line) => {
                        lines.push_str(&line);
                        lines.push('\n');
                        n += 1;
                    }
                    Err(e) => {
                        tracing::warn!("Failed to serialize archive record: {e}");
                    }
                }
            }
            match append_to_file(&file_path, lines.as_bytes()) {
                Ok(()) => {
                    count += n;
                    written_months.insert(month_key.as_str());
                }
                Err(e) => {
                    tracing::warn!("Failed to append to archive {file_path:?}: {e}");
                    if earliest_failed.is_none_or(|f| month_key.as_str() < f) {
                        earliest_failed = Some(month_key.as_str());
                    }
                }
            }
        }

        let new_frontier = aggregates
            .keys()
            .filter(|(d, _, _)| {
                let month = d.get(..7).unwrap_or(d);
                written_months.contains(month) && earliest_failed.is_none_or(|f| month < f)
            })
            .filter_map(|(d, h, _)| {
                NaiveDate::parse_from_str(d, "%Y-%m-%d")
                    .ok()
                    .map(|date| ArchiveFrontier { date, hour: *h })
            })
            .max_by_key(|f| (f.date, f.hour));

        if let Some(new_f) = new_frontier {
            let should_update = frontier
                .map(|old_f| {
                    new_f.date > old_f.date || (new_f.date == old_f.date && new_f.hour > old_f.hour)
                })
                .unwrap_or(true);
            if should_update {
                state.set_frontier(source_key, new_f);
                self.save_state(&state);
            }
        }

        count
    }

    /// Load archived data for a source within a date range.
    ///
    /// Returns synthetic `ParsedEntry` objects that can be merged with live data.
    /// `since`: only load records on or after this date.
    pub fn load_archived(&self, source_key: &str, since: Option<NaiveDate>) -> Vec<ParsedEntry> {
        let _io = self.exclusive();
        let source_dir = self.source_dir(source_key);
        if !source_dir.exists() {
            return Vec::new();
        }

        // Find relevant monthly JSONL files.
        let files: Vec<PathBuf> = match fs::read_dir(&source_dir) {
            Ok(dir_entries) => dir_entries
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|ext| ext == "jsonl"))
                .collect(),
            Err(_) => return Vec::new(),
        };

        // Optionally skip monthly files that are entirely before `since`.
        // File name format: "2026-04.jsonl" → month starts at "2026-04-01".
        let relevant_files: Vec<&PathBuf> = files
            .iter()
            .filter(|path| {
                let dominated_by_since = since.and_then(|s| {
                    let stem = path.file_stem()?.to_str()?;
                    // Parse "2026-04" → last day is at most 2026-04-30.
                    let month_start =
                        NaiveDate::parse_from_str(&format!("{stem}-01"), "%Y-%m-%d").ok()?;
                    // Month end: go forward one month and back one day.
                    let next_month = if month_start.month() == 12 {
                        NaiveDate::from_ymd_opt(month_start.year() + 1, 1, 1)
                    } else {
                        NaiveDate::from_ymd_opt(month_start.year(), month_start.month() + 1, 1)
                    };
                    let month_end = next_month?.pred_opt()?;
                    Some(month_end < s)
                });
                // If we couldn't parse or since is None, include the file.
                !dominated_by_since.unwrap_or(false)
            })
            .collect();

        // Collapse duplicate (date, hour, model_key, provider) lines with
        // field-wise max before converting, for the same reason as `read_raw`:
        // re-archived hours can leave duplicate lines on disk that would
        // otherwise double-count at query time. Synthetic archive entries carry
        // `unique_hash: None`, so they bypass the parser's entry-hash dedup —
        // collapsing here is the only thing that protects the aggregate.
        let mut buckets: HashMap<(String, u8, String, String), ArchivedHourly> = HashMap::new();
        for file_path in relevant_files {
            let file = match fs::File::open(file_path) {
                Ok(f) => f,
                Err(_) => continue,
            };
            for line in BufReader::new(file).lines() {
                let line = match line {
                    Ok(l) if !l.trim().is_empty() => l,
                    _ => continue,
                };
                let mut record: ArchivedHourly = match serde_json::from_str(&line) {
                    Ok(r) => r,
                    Err(e) => {
                        tracing::warn!(
                            "Skipping malformed archive record in {}: {e}",
                            file_path.display()
                        );
                        continue;
                    }
                };

                let record_date = match NaiveDate::parse_from_str(&record.d, "%Y-%m-%d") {
                    Ok(d) => d,
                    Err(_) => continue,
                };

                // Filter by since date.
                if since.is_some_and(|s| record_date < s) {
                    continue;
                }

                // Cursor is account-scoped. Older peer imports parked those rows
                // on `device:*`; skip them so they don't double-count `local:cursor`.
                if source_key.starts_with("device:") && record.is_shared_cursor() {
                    continue;
                }

                // Older builds collapsed major-only Claude 5 IDs. These dates
                // are their release dates, after the matching generic Claude 3
                // models were retired, so the missing v5 key is recoverable.
                let repaired_key = match record.mk.as_str() {
                    "sonnet" if record_date >= NaiveDate::from_ymd_opt(2026, 6, 30).unwrap() => {
                        Some("sonnet-5")
                    }
                    "opus" if record_date >= NaiveDate::from_ymd_opt(2026, 7, 24).unwrap() => {
                        Some("opus-5")
                    }
                    _ => None,
                };
                if record.raw_model.is_none() {
                    if let Some(repaired_key) = repaired_key {
                        record.mk = repaired_key.to_string();
                    }
                }

                match buckets.get_mut(&record.bucket_key()) {
                    Some(existing) => {
                        existing.merge_max_from(&record);
                    }
                    None => {
                        buckets.insert(record.bucket_key(), record);
                    }
                }
            }
        }

        let mut entries = Vec::with_capacity(buckets.len());
        for record in buckets.into_values() {
            let record_date = match NaiveDate::parse_from_str(&record.d, "%Y-%m-%d") {
                Ok(d) => d,
                Err(_) => continue,
            };

            // Convert to synthetic ParsedEntry.
            // Use model_key as model field — normalize_model() recognizes it.
            let time = NaiveTime::from_hms_opt(record.h as u32, 0, 0).unwrap_or_default();
            let naive_dt = record_date.and_time(time);
            let timestamp =
                hour_start(naive_dt, |t| Local.from_local_datetime(&t)).unwrap_or_else(Local::now);

            entries.push(ParsedEntry {
                timestamp,
                model: record.raw_model.unwrap_or(record.mk).into(),
                input_tokens: record.input_tokens,
                output_tokens: record.out,
                cache_creation_5m_tokens: record.c5,
                cache_creation_1h_tokens: record.c1,
                cache_read_tokens: record.cr,
                web_search_requests: record.ws,
                billed_cost: record.billed_cost,
                unique_hash: None,
                session_key: format!("{ARCHIVE_SESSION_PREFIX}{source_key}").into(),
                agent_scope: crate::stats::subagent::AgentScope::Main,
                session_meta: None,
            });
        }

        entries
    }

    /// Resolve the directory for a given source key.
    ///
    /// Source key format:
    /// - `"local:claude"` → `usage-archive/local/claude/`
    /// - `"local:codex"` → `usage-archive/local/codex/`
    /// - `"device:{alias}"` → `usage-archive/devices/{alias}/`
    pub fn reset(&self) {
        let _io = self.exclusive();
        self.attempts.lock().unwrap().clear();
        if self.base_dir.exists() {
            if let Err(e) = fs::remove_dir_all(&self.base_dir) {
                tracing::warn!("Failed to remove archive dir {:?}: {e}", self.base_dir);
            }
        }
        *self.state.lock().unwrap() = None;
    }

    // ── Export / import ──

    /// List every source that has an archive directory on disk.
    /// Returns keys like "local:claude", "local:codex", "device:{alias}".
    pub fn list_sources(&self) -> Vec<String> {
        let mut sources = Vec::new();
        for (subdir, prefix) in [("local", "local"), ("devices", "device")] {
            let dir = self.base_dir.join(subdir);
            if let Ok(rd) = fs::read_dir(&dir) {
                for entry in rd.flatten() {
                    if entry.path().is_dir() {
                        if let Some(name) = entry.file_name().to_str() {
                            sources.push(format!("{prefix}:{name}"));
                        }
                    }
                }
            }
        }
        sources.sort();
        sources
    }

    /// Read every archived record for a source as raw `ArchivedHourly` values
    /// (full fidelity — no synthetic `ParsedEntry` conversion). Used for export
    /// and as the existing-data side of an import merge.
    pub fn read_raw(&self, source_key: &str) -> Vec<ArchivedHourly> {
        let _io = self.exclusive();
        let source_dir = self.source_dir(source_key);
        // Collapse duplicate (date, hour, model_key, provider) lines as we read.
        // Duplicate lines for the same bucket can accumulate when a completed
        // hour is re-archived (the append-based `archive_completed_hours` runs
        // again after a frontier reset/loss, or two passes race). Merging with
        // field-wise MAX is the same idempotent dedup `import_source` uses, so a
        // re-archived hour collapses to a no-op instead of double-counting in
        // every downstream consumer (export, device summaries, query merge).
        let mut buckets: HashMap<(String, u8, String, String), ArchivedHourly> = HashMap::new();
        let read = match fs::read_dir(&source_dir) {
            Ok(rd) => rd,
            Err(_) => return Vec::new(),
        };
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            let file = match fs::File::open(&path) {
                Ok(f) => f,
                Err(_) => continue,
            };
            for line in BufReader::new(file).lines() {
                let line = match line {
                    Ok(l) if !l.trim().is_empty() => l,
                    _ => continue,
                };
                match serde_json::from_str::<ArchivedHourly>(&line) {
                    Ok(r) => match buckets.get_mut(&r.bucket_key()) {
                        Some(existing) => {
                            existing.merge_max_from(&r);
                        }
                        None => {
                            buckets.insert(r.bucket_key(), r);
                        }
                    },
                    Err(e) => tracing::warn!(
                        "Skipping malformed archive record in {}: {e}",
                        path.display()
                    ),
                }
            }
        }
        // Deterministic order (date, hour, model_key, provider) for stable exports.
        let mut records: Vec<ArchivedHourly> = buckets.into_values().collect();
        records.sort_by(|a, b| (&a.d, a.h, &a.mk, &a.p).cmp(&(&b.d, b.h, &b.mk, &b.p)));
        records
    }

    /// Frontier of a source as the on-disk "YYYY-MM-DDTHH" string, if any.
    pub fn frontier_string(&self, source_key: &str) -> Option<String> {
        self.frontier(source_key)
            .map(|f| format!("{}T{:02}", f.date.format("%Y-%m-%d"), f.hour))
    }

    /// Merge imported records into a source with idempotent, field-wise-max dedup.
    ///
    /// Records are bucketed by (date, hour, model_key, provider); colliding
    /// buckets merge via `ArchivedHourly::merge_max_from`. The merged set
    /// (existing ∪ imported) is rewritten atomically per month, which also
    /// collapses any accidental duplicate lines. The frontier is advanced to the
    /// latest COMPLETED imported hour (strictly before `current_hour` on
    /// `current_date`) so imported history becomes visible at query time without
    /// freezing the live current hour. Re-importing the same data is a no-op.
    ///
    /// Cursor rows targeting a `device:*` source are folded into `local:cursor`
    /// instead: Cursor usage is account-scoped and must not be summed per machine.
    pub fn import_source(
        &self,
        source_key: &str,
        records: &[ArchivedHourly],
        current_date: NaiveDate,
        current_hour: u8,
    ) -> ImportSourceStats {
        let _io = self.exclusive();
        let mut stats = ImportSourceStats {
            source_key: source_key.to_string(),
            ..Default::default()
        };

        let device_source = source_key.starts_with("device:");

        // Cursor rows on a device source are the same account bill as local.
        // Fold them into `local:cursor` (field-wise max) instead of storing a
        // second copy that would sum with this machine's Cursor archive.
        let redirected: Vec<ArchivedHourly>;
        let records = if device_source {
            let (cursor, mut rest): (Vec<_>, Vec<_>) = records
                .iter()
                .cloned()
                .partition(ArchivedHourly::is_shared_cursor);
            if !cursor.is_empty() {
                self.import_source("local:cursor", &cursor, current_date, current_hour);
            }
            // Device rows always live under p="all" (the SSH archiver's tag), so
            // a peer's copy of the same server shares our bucket instead of
            // summing beside it. Provider is recovered from the model on export.
            for r in &mut rest {
                r.p = String::from("all");
            }
            redirected = rest;
            redirected.as_slice()
        } else {
            records
        };

        // Existing buckets (also collapses any accidental duplicate lines).
        let mut buckets: HashMap<(String, u8, String, String), ArchivedHourly> = HashMap::new();
        let mut existing_cursor: Vec<ArchivedHourly> = Vec::new();
        for r in self.read_raw(source_key) {
            if device_source && r.is_shared_cursor() {
                existing_cursor.push(r);
                continue;
            }
            match buckets.get_mut(&r.bucket_key()) {
                Some(existing) => {
                    existing.merge_max_from(&r);
                }
                None => {
                    buckets.insert(r.bucket_key(), r);
                }
            }
        }
        if !existing_cursor.is_empty() {
            self.import_source("local:cursor", &existing_cursor, current_date, current_hour);
        }
        let existing_keys: HashSet<(String, u8, String, String)> =
            buckets.keys().cloned().collect();

        // Merge imported records and track the latest completed imported hour.
        let mut max_completed: Option<ArchiveFrontier> = None;
        for r in records {
            // `d` names the month file on disk; an imported row with anything
            // but a real day could point that path outside the archive.
            if !is_archive_day(&r.d) || r.h > 23 {
                continue;
            }
            stats.seen += 1;
            let key = r.bucket_key();
            match buckets.get_mut(&key) {
                Some(existing) => {
                    existing.merge_max_from(r);
                }
                None => {
                    buckets.insert(key, r.clone());
                }
            }

            if let Ok(date) = NaiveDate::parse_from_str(&r.d, "%Y-%m-%d") {
                let completed = date < current_date || (date == current_date && r.h < current_hour);
                if completed {
                    let f = ArchiveFrontier { date, hour: r.h };
                    let better = match max_completed {
                        Some(m) => (f.date, f.hour) > (m.date, m.hour),
                        None => true,
                    };
                    if better {
                        max_completed = Some(f);
                    }
                }
            }
        }

        // Net new distinct buckets; everything else collided and was deduped.
        stats.new_buckets = buckets.len().saturating_sub(existing_keys.len());
        stats.deduped = stats.seen.saturating_sub(stats.new_buckets);

        if stats.seen > 0 {
            self.rewrite_source(source_key, buckets.values());
        }

        if let Some(f) = max_completed {
            self.advance_frontier(source_key, f);
        }

        stats
    }

    /// Atomically rewrite a source's monthly JSONL files from a record set.
    /// Groups by YYYY-MM; each month file is written via temp + rename.
    fn rewrite_source<'a, I>(&self, source_key: &str, records: I)
    where
        I: IntoIterator<Item = &'a ArchivedHourly>,
    {
        let _io = self.exclusive();
        let source_dir = self.source_dir(source_key);
        if let Err(e) = fs::create_dir_all(&source_dir) {
            tracing::warn!("Failed to create archive dir {source_dir:?}: {e}");
            return;
        }
        let mut by_month: HashMap<String, String> = HashMap::new();
        for r in records {
            if !is_archive_day(&r.d) {
                continue;
            }
            let month = r.d[..7].to_string();
            match serde_json::to_string(r) {
                Ok(line) => {
                    let buf = by_month.entry(month).or_default();
                    buf.push_str(&line);
                    buf.push('\n');
                }
                Err(e) => tracing::warn!("Failed to serialize archive record: {e}"),
            }
        }
        for (month, body) in &by_month {
            let path = source_dir.join(format!("{month}.jsonl"));
            if let Err(e) = atomic_write_bytes(&path, body.as_bytes()) {
                tracing::warn!("Failed to rewrite archive {path:?}: {e}");
            }
        }
    }

    /// Advance a source frontier to `frontier` if it is strictly later than the
    /// current one. Never moves a frontier backwards.
    fn advance_frontier(&self, source_key: &str, frontier: ArchiveFrontier) {
        let _io = self.exclusive();
        let mut state = self.load_state();
        let should = match state.get_frontier(source_key) {
            Some(old) => (frontier.date, frontier.hour) > (old.date, old.hour),
            None => true,
        };
        if should {
            state.set_frontier(source_key, frontier);
            self.save_state(&state);
        }
    }

    /// Move account-scoped Cursor rows off `device:*` sources into `local:cursor`
    /// (field-wise max) and drop them from the device archive. Older peer imports
    /// remapped `local:cursor` onto each machine, so the same Cursor bill was
    /// counted once locally and again per synced device.
    ///
    /// Returns how many Cursor records were folded. Idempotent.
    pub fn fold_shared_cursor_into_local(
        &self,
        current_date: NaiveDate,
        current_hour: u8,
    ) -> usize {
        let _io = self.exclusive();
        let mut folded = 0;
        for source_key in self.list_sources() {
            if !source_key.starts_with("device:") {
                continue;
            }
            let records = self.read_raw(&source_key);
            let cursor: Vec<ArchivedHourly> = records
                .iter()
                .filter(|r| r.is_shared_cursor())
                .cloned()
                .collect();
            if cursor.is_empty() {
                continue;
            }
            folded += cursor.len();
            self.import_source("local:cursor", &cursor, current_date, current_hour);
            let rest: Vec<ArchivedHourly> = records
                .into_iter()
                .filter(|r| !r.is_shared_cursor())
                .collect();
            if rest.is_empty() {
                self.remove_source(&source_key);
            } else {
                // ponytail: rewrite_source does not delete month files that
                // vanish from the set; load_archived skips leftover p=cursor
                // lines in those files.
                self.rewrite_source(&source_key, rest.iter());
            }
        }
        folded
    }

    /// Antigravity used to be its own source; it is part of Gemini now. Moves
    /// `local:antigravity` rows into `local:gemini` under `p = "gemini"`.
    /// Returns the number of rows moved. Idempotent.
    pub fn fold_antigravity_into_gemini(&self, current_date: NaiveDate, current_hour: u8) -> usize {
        let _io = self.exclusive();
        let mut records = self.read_raw("local:antigravity");
        for record in &mut records {
            record.p = String::from("gemini");
        }
        if !records.is_empty() {
            self.import_source("local:gemini", &records, current_date, current_hour);
        }
        self.remove_source("local:antigravity");
        records.len()
    }

    /// Collapse every non-cursor row of a `device:*` source onto `p = "all"`.
    /// Older builds imported a peer's copy of an SSH server under `p = claude/
    /// codex`, which sat beside this machine's own `p = "all"` rows for the same
    /// hour and summed. Same (d, h, mk) buckets merge field-wise max, so this is
    /// lossless and idempotent. Only sources with stray rows are rewritten.
    /// Returns the number of rows folded.
    pub fn fold_device_providers_into_all(&self) -> usize {
        let _io = self.exclusive();
        let mut folded = 0;
        for source_key in self.list_sources() {
            if !source_key.starts_with("device:") {
                continue;
            }
            let records = self.read_raw(&source_key);
            if !records
                .iter()
                .any(|r| r.p != "all" && !r.is_shared_cursor())
            {
                continue;
            }
            let mut buckets: HashMap<(String, u8, String, String), ArchivedHourly> = HashMap::new();
            for mut r in records {
                if !r.is_shared_cursor() && r.p != "all" {
                    folded += 1;
                    r.p = String::from("all");
                }
                match buckets.get_mut(&r.bucket_key()) {
                    Some(existing) => {
                        existing.merge_max_from(&r);
                    }
                    None => {
                        buckets.insert(r.bucket_key(), r);
                    }
                }
            }
            let mut rows: Vec<ArchivedHourly> = buckets.into_values().collect();
            rows.sort_by(|a, b| (&a.d, a.h, &a.mk, &a.p).cmp(&(&b.d, b.h, &b.mk, &b.p)));
            self.rewrite_source(&source_key, rows.iter());
        }
        folded
    }

    /// Permanently remove a source: delete its archive directory and drop its
    /// frontier state. Used to clean up a PHANTOM `device:<slug>` source — this
    /// machine's own data that an older build duplicated under a stale device
    /// slug after a computer rename / transient hostname-lookup failure. The
    /// real history still lives under the `local:*` sources, so this deletes a
    /// duplicate device entry, not genuine data.
    pub fn remove_source(&self, source_key: &str) {
        let _io = self.exclusive();
        let dir = self.source_dir(source_key);
        if dir.exists() {
            if let Err(e) = fs::remove_dir_all(&dir) {
                tracing::warn!("Failed to remove archive source {source_key}: {e}");
                return;
            }
        }
        let mut state = self.load_state();
        if state.sources.remove(source_key).is_some() {
            self.save_state(&state);
        }
    }

    /// Remove PHANTOM device sources: archive-only `device:<slug>` sources whose
    /// every bucket EXACTLY matches a bucket in this machine's own `local:*`
    /// archive. Such a source is this machine's own data that an older build
    /// re-imported from its OWN export file under a drifted device slug (a
    /// computer rename / transient hostname-lookup failure), so it double-counts
    /// in the total. This is the cleanup half of the duplicate-device fix for
    /// data created BEFORE the slug was frozen.
    ///
    /// Safety: matching is EXACT (all six token fields equal) on the shared
    /// bucket identity `(date, hour, model_key, provider)`. A phantom holds only
    /// completed-hour aggregates copied verbatim from our local archive, so it
    /// matches exactly; a genuine SSH device archives under `p = "all"` (never in
    /// local) and a genuine peer carries a different machine's token counts, so
    /// neither is ever fully subsumed. `configured` SSH-host aliases are skipped
    /// outright as a second guard. Returns the removed source keys.
    pub fn remove_self_duplicate_devices(&self, configured: &HashSet<String>) -> Vec<String> {
        let _io = self.exclusive();
        // Index this machine's own local buckets (claude + codex + cursor).
        // Keyed WITHOUT the provider tag: device rows are stored as p="all"
        // while local rows carry claude/codex, so `p` can never match; the
        // exact token equality on every bucket is the actual safety.
        let mut local: HashMap<(String, u8, String), ArchivedHourly> = HashMap::new();
        for provider in ["claude", "codex", "cursor"] {
            for r in self.read_raw(&format!("local:{provider}")) {
                local.entry((r.d.clone(), r.h, r.mk.clone())).or_insert(r);
            }
        }
        if local.is_empty() {
            return Vec::new();
        }

        let mut removed = Vec::new();
        for source_key in self.list_sources() {
            let Some(alias) = source_key.strip_prefix("device:") else {
                continue;
            };
            // Never touch a device we actively sync over SSH.
            if configured.contains(alias) {
                continue;
            }
            let records = self.read_raw(&source_key);
            if records.is_empty() {
                continue;
            }
            let subsumed =
                records
                    .iter()
                    .all(|r| match local.get(&(r.d.clone(), r.h, r.mk.clone())) {
                        Some(l) => {
                            l.input_tokens == r.input_tokens
                                && l.out == r.out
                                && l.c5 == r.c5
                                && l.c1 == r.c1
                                && l.cr == r.cr
                                && l.ws == r.ws
                        }
                        None => false,
                    });
            if subsumed {
                tracing::info!(
                    source = source_key.as_str(),
                    "Removing self-duplicate device (data exactly matches local archive)"
                );
                self.remove_source(&source_key);
                removed.push(source_key);
            }
        }
        removed
    }

    /// Collapse a LEGACY hash-less peer alias into its canonical `<base>-<hash>`
    /// sibling. Older builds attributed a manually-imported peer file to
    /// `device:<slugify(label)>` (no hash), while auto-sync keys off the export
    /// FILE NAME = `device:<slugify(label)>-<hash>` (the frozen device slug) — so
    /// the same machine showed up as TWO devices. When both a `device:<L>` and a
    /// `device:<L>-<8hex>` source exist (and `<L>` is not a configured SSH host),
    /// merge `<L>`'s records into the canonical sibling (idempotent field-wise
    /// max — no data loss even if the legacy holds extra hours) and remove `<L>`.
    /// Returns the removed legacy source keys. Idempotent (a no-op once merged).
    pub fn merge_legacy_alias_duplicates(
        &self,
        configured: &HashSet<String>,
        current_date: NaiveDate,
        current_hour: u8,
    ) -> Vec<String> {
        let _io = self.exclusive();
        let device_aliases: Vec<String> = self
            .list_sources()
            .iter()
            .filter_map(|s| s.strip_prefix("device:").map(str::to_string))
            .collect();

        // The frozen device-slug hash is exactly 8 hex digits ("{id:08x}").
        let is_hash = |s: &str| s.len() == 8 && s.chars().all(|c| c.is_ascii_hexdigit());

        let mut removed = Vec::new();
        for legacy in &device_aliases {
            // Never touch an alias the user actively syncs over SSH (intentional).
            if configured.contains(legacy) {
                continue;
            }
            // Canonical sibling = "<legacy>-<8hex>".
            let canonical = device_aliases.iter().find(|c| {
                c.strip_prefix(legacy.as_str())
                    .and_then(|rest| rest.strip_prefix('-'))
                    .is_some_and(is_hash)
            });
            let Some(canonical) = canonical else { continue };

            let legacy_key = format!("device:{legacy}");
            let canonical_key = format!("device:{canonical}");
            let records = self.read_raw(&legacy_key);
            if !records.is_empty() {
                self.import_source(&canonical_key, &records, current_date, current_hour);
            }
            tracing::info!(
                legacy = legacy_key.as_str(),
                canonical = canonical_key.as_str(),
                "Merging legacy hash-less device alias into its canonical sibling"
            );
            self.remove_source(&legacy_key);
            removed.push(legacy_key);
        }
        removed
    }

    // ── Claude roots added later ──
    //
    // `local:claude` holds each hour of every Claude root in use when it was
    // archived. A root added afterwards would lose its own share of those
    // hours: a query takes an archived hour from the archive alone. So its
    // hours up to the frontier are added to the archive once (a fold), and
    // the state records which roots the archive holds. A root that leaves
    // keeps what was folded or archived with it; if it comes back, the hours
    // archived without it are folded then.

    /// Whether the roots were checked before (see [`Self::plan_claude_roots`]).
    pub fn claude_roots_recorded(&self) -> bool {
        self.load_state().claude_roots.is_some()
    }

    /// The last fold into `local:claude`. A fold changes hours behind the
    /// frontier, so what was copied from the archive before it is out of date.
    pub fn last_claude_fold(&self) -> Option<String> {
        self.load_state().last_fold
    }

    fn fold_backup_dir(&self) -> PathBuf {
        self.base_dir.join(".fold-backup")
    }

    /// Bring the record of Claude roots up to `keys` (the roots in use,
    /// headless ledger aside), and return the folds still owed, if any. The
    /// first check, and any check before an hour is archived, records the
    /// roots as held already: there is nothing to fold.
    ///
    /// `Err` when a fold cut short could not be undone, or the record could
    /// not be saved: nothing may be folded or archived for Claude then.
    pub fn plan_claude_roots(&self, keys: &[String]) -> Result<Option<ClaudeFoldPlan>, String> {
        let _io = self.exclusive();
        self.recover_fold()?;
        let mut state = self.load_state();
        let frontier = state.get_frontier("local:claude");
        let mut changed = false;
        let roots = state.claude_roots.get_or_insert_with(|| {
            changed = true;
            keys.iter()
                .map(|key| (key.clone(), ClaudeRootRecord::held(key)))
                .collect()
        });
        for key in keys {
            let Some(identity) = root_identity(key) else {
                continue;
            };
            if let Some(record) = roots.get_mut(key) {
                if record.active && record.identity.as_ref() != Some(&identity) {
                    record.identity = Some(identity);
                    changed = true;
                }
                continue;
            }
            // A directory the archive knows by another path, renamed or
            // spelled otherwise: the same root, not a new one to fold.
            let known = roots
                .iter()
                .find(|(old, record)| {
                    !keys.contains(old)
                        && (record.identity.as_ref() == Some(&identity)
                            || root_identity(old).as_ref() == Some(&identity))
                })
                .map(|(old, _)| old.clone());
            if let Some(mut record) = known.and_then(|old| roots.remove(&old)) {
                record.identity = Some(identity);
                roots.insert(key.clone(), record);
                changed = true;
            }
        }
        // A root that left: the archive holds its hours up to now.
        for (key, record) in roots.iter_mut() {
            if record.active && !keys.contains(key) {
                record.active = false;
                record.covered_to = frontier.map(frontier_string);
                changed = true;
            }
        }
        let mut owed = Vec::new();
        for key in keys {
            let after = match roots.get(key) {
                Some(record) if record.active => continue,
                Some(record) => record.covered_to.as_deref().and_then(parse_frontier),
                None => None,
            };
            match frontier {
                Some(frontier)
                    if after.is_none_or(|after| !after.covers(frontier.date, frontier.hour)) =>
                {
                    owed.push((key.clone(), after));
                }
                // Nothing archived since it left (or ever): held as it is.
                _ => {
                    roots.insert(key.clone(), ClaudeRootRecord::held(key));
                    changed = true;
                }
            }
        }
        if changed && !self.save_state(&state) {
            return Err(String::from("save the record of Claude roots"));
        }
        let Some(frontier) = frontier else {
            return Ok(None);
        };
        Ok((!owed.is_empty()).then_some(ClaudeFoldPlan {
            frontier,
            roots: owed,
        }))
    }

    /// Add `rows` (the planned roots' log rows of the hours `plan` owes, each
    /// counted once) to `local:claude`, and record the roots as held. All or
    /// nothing: the month files it rewrites are backed up first, and a fold
    /// cut short is undone before the archive is next used. Refused, with
    /// nothing written, if the frontier or the record moved since `plan`.
    /// Returns the number of hourly records it added to.
    pub fn fold_claude(
        &self,
        plan: &ClaudeFoldPlan,
        rows: &[ParsedEntry],
    ) -> Result<usize, String> {
        let _io = self.exclusive();
        self.recover_fold()?;
        let keys: Vec<String> = plan.roots.iter().map(|(key, _)| key.clone()).collect();
        let current = self.plan_owed(&keys);
        if current.as_ref() != Some(plan) {
            return Err("the archive changed since the fold was planned".into());
        }

        let mut added: HashMap<(String, u8, String), ArchivedHourly> = HashMap::new();
        for entry in rows {
            let (date, hour) = (entry.timestamp.date_naive(), entry.timestamp.hour() as u8);
            if !plan.frontier.covers(date, hour) {
                continue;
            }
            let key = (
                date.format("%Y-%m-%d").to_string(),
                hour,
                crate::models::pricing_model_key(&entry.model),
            );
            added
                .entry(key)
                .or_insert_with(|| ArchivedHourly::for_entry(entry, "claude"))
                .add_entry(entry);
        }
        let mut months: Vec<String> = added.keys().map(|(d, _, _)| d[..7].to_string()).collect();
        months.sort();
        months.dedup();
        if months.is_empty() {
            // Nothing to add (a directory with no logs yet): only the record.
            return if self.save_state(&self.with_roots_held(&keys, None)) {
                Ok(0)
            } else {
                Err(String::from("save the record of Claude roots"))
            };
        }

        let mut buckets: HashMap<(String, u8, String, String), ArchivedHourly> = self
            .read_raw("local:claude")
            .into_iter()
            .filter(|r| months.iter().any(|m| r.d.starts_with(m.as_str())))
            .map(|r| (r.bucket_key(), r))
            .collect();
        for record in added.values() {
            match buckets.get_mut(&record.bucket_key()) {
                Some(existing) => existing.add_from(record),
                None => {
                    buckets.insert(record.bucket_key(), record.clone());
                }
            }
        }

        let id = Local::now().format("%Y%m%dT%H%M%S%.f").to_string();
        let source_dir = self.source_dir("local:claude");
        let backup = self.fold_backup_dir().join(&id);
        let mut manifest = FoldManifest { months: Vec::new() };
        fs::create_dir_all(&backup).map_err(|e| format!("create fold backup: {e}"))?;
        for month in &months {
            let file = source_dir.join(format!("{month}.jsonl"));
            let existed = file.exists();
            if existed {
                fs::copy(&file, backup.join(format!("{month}.jsonl")))
                    .map_err(|e| format!("back up {month}: {e}"))?;
            }
            manifest.months.push(FoldMonth {
                month: month.clone(),
                existed,
            });
        }
        atomic_write_json(&backup.join("manifest.json"), &manifest)?;

        let written = (|| {
            for month in &months {
                let mut lines: Vec<&ArchivedHourly> = buckets
                    .values()
                    .filter(|r| r.d.starts_with(month.as_str()))
                    .collect();
                lines.sort_by(|a, b| (&a.d, a.h, &a.mk, &a.p).cmp(&(&b.d, b.h, &b.mk, &b.p)));
                let mut body = String::new();
                for record in lines {
                    body.push_str(&serde_json::to_string(record).map_err(|e| e.to_string())?);
                    body.push('\n');
                }
                atomic_write_bytes(&source_dir.join(format!("{month}.jsonl")), body.as_bytes())?;
            }
            if self.save_state(&self.with_roots_held(&keys, Some(&id))) {
                Ok(())
            } else {
                Err(String::from("save the archive state"))
            }
        })();
        if let Err(e) = written {
            return Err(match self.recover_fold() {
                Ok(()) => format!("fold not written, undone: {e}"),
                Err(undo) => format!("fold not written: {e}; and not undone yet: {undo}"),
            });
        }
        // Done. A backup left behind is deleted at the next check, and until
        // it is, no other fold may start (see `recover_fold`).
        if let Err(e) = self.recover_fold() {
            tracing::warn!("Fold done, its backup not removed yet: {e}");
        }
        Ok(added.len())
    }

    /// The state with `keys` recorded as held, and `fold` as the last fold if
    /// given.
    fn with_roots_held(&self, keys: &[String], fold: Option<&str>) -> ArchiveState {
        let mut state = self.load_state();
        let roots = state.claude_roots.get_or_insert_with(HashMap::new);
        for key in keys {
            roots.insert(key.clone(), ClaudeRootRecord::held(key));
        }
        if let Some(fold) = fold {
            state.last_fold = Some(fold.to_string());
        }
        state
    }

    /// The folds owed for `keys`, read without changing the record.
    fn plan_owed(&self, keys: &[String]) -> Option<ClaudeFoldPlan> {
        let state = self.load_state();
        let frontier = state.get_frontier("local:claude")?;
        let roots = state.claude_roots.as_ref()?;
        let owed: Vec<(String, Option<ArchiveFrontier>)> = keys
            .iter()
            .filter_map(|key| match roots.get(key) {
                Some(record) if record.active => None,
                Some(record) => Some((
                    key.clone(),
                    record.covered_to.as_deref().and_then(parse_frontier),
                )),
                None => Some((key.clone(), None)),
            })
            .collect();
        (!owed.is_empty()).then_some(ClaudeFoldPlan {
            frontier,
            roots: owed,
        })
    }

    /// Finish what a fold cut short left: a fold the state records as done
    /// leaves only its backup to delete; any other is undone, its month files
    /// put back as they were (those it created deleted). `Err` while a backup
    /// remains: one left behind by a finished fold must go before another
    /// fold may record itself as the last, or it would later read as
    /// unfinished and be undone over newer data.
    fn recover_fold(&self) -> Result<(), String> {
        let dir = self.fold_backup_dir();
        let Ok(entries) = fs::read_dir(&dir) else {
            return Ok(());
        };
        let last = self.load_state().last_fold;
        for entry in entries.flatten() {
            let backup = entry.path();
            let id = entry.file_name().to_string_lossy().into_owned();
            if last.as_deref() != Some(id.as_str()) {
                self.undo_fold(&backup)
                    .map_err(|e| format!("undo fold {id}: {e}"))?;
                tracing::info!("Undid an unfinished Claude fold ({id})");
            }
            // Once more if the first try fails: a scanner may hold it a moment.
            if fs::remove_dir_all(&backup).is_err() {
                fs::remove_dir_all(&backup)
                    .map_err(|e| format!("remove the fold backup {id}: {e}"))?;
            }
        }
        // Gone once empty.
        let _ = fs::remove_dir(&dir);
        Ok(())
    }

    /// Put back the month files the unfinished fold backed up in `backup`.
    fn undo_fold(&self, backup: &Path) -> Result<(), String> {
        // No manifest: the fold stopped before it wrote a month.
        let Ok(manifest) = fs::read_to_string(backup.join("manifest.json")) else {
            return Ok(());
        };
        let manifest: FoldManifest =
            serde_json::from_str(&manifest).map_err(|e| format!("read the manifest: {e}"))?;
        let source_dir = self.source_dir("local:claude");
        for month in manifest.months {
            if !is_archive_day(&format!("{}-01", month.month)) {
                continue;
            }
            let name = format!("{}.jsonl", month.month);
            let file = source_dir.join(&name);
            if month.existed {
                let bytes = fs::read(backup.join(&name))
                    .map_err(|e| format!("read the backup of {}: {e}", month.month))?;
                atomic_write_bytes(&file, &bytes)?;
            } else {
                match fs::remove_file(&file) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        return Err(format!("remove {}: {e}", month.month));
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn source_dir(&self, source_key: &str) -> PathBuf {
        // Callers validate the key; a name that is not one plain directory
        // still must not leave the archive.
        let plain = |name: &str| {
            !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
        };
        match source_key.split_once(':') {
            Some(("local", provider)) if plain(provider) => {
                self.base_dir.join("local").join(provider)
            }
            Some(("device", alias)) if plain(alias) => self.base_dir.join("devices").join(alias),
            None if plain(source_key) => self.base_dir.join("other").join(source_key),
            _ => self.base_dir.join("other").join("invalid"),
        }
    }
}

/// When an archived hour starts. An hour the clock repeats is one bucket, dated
/// at its first pass; one it skips (archived in another time zone) starts with
/// the next hour.
fn hour_start<T>(
    hour: NaiveDateTime,
    resolve: impl Fn(NaiveDateTime) -> LocalResult<T>,
) -> Option<T> {
    resolve(hour)
        .earliest()
        .or_else(|| resolve(hour + Duration::hours(1)).earliest())
}

/// Whether `d` is a plain `YYYY-MM-DD` day, the only shape a record's date may
/// have before it is used to name a month file.
fn is_archive_day(d: &str) -> bool {
    let b = d.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
        && NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok()
}

// ─────────────────────────────────────────────────────────────────────────────
// File I/O helpers
// ─────────────────────────────────────────────────────────────────────────────

/// What a fold is about to rewrite: each month, and whether its file existed.
#[derive(Serialize, Deserialize)]
struct FoldManifest {
    months: Vec<FoldMonth>,
}

#[derive(Serialize, Deserialize)]
struct FoldMonth {
    month: String,
    existed: bool,
}

/// Atomic write via temp file + rename.
fn atomic_write_json<T: Serialize>(path: &Path, data: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create dir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(data).map_err(|e| format!("serialize: {e}"))?;
    let tmp_path = path.with_extension("tmp");
    fs::write(&tmp_path, json.as_bytes()).map_err(|e| format!("write tmp: {e}"))?;
    fs::rename(&tmp_path, path).map_err(|e| format!("rename: {e}"))?;
    Ok(())
}

/// Atomic write of raw bytes via temp file + rename. Used by import to rewrite
/// a whole monthly JSONL file; a crash mid-write leaves the previous file intact.
fn atomic_write_bytes(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create dir: {e}"))?;
    }
    let tmp_path = path.with_extension("jsonl.tmp");
    fs::write(&tmp_path, data).map_err(|e| format!("write tmp: {e}"))?;
    fs::rename(&tmp_path, path).map_err(|e| format!("rename: {e}"))?;
    Ok(())
}

/// Append data to a file, creating it if it doesn't exist.
fn append_to_file(path: &Path, data: &[u8]) -> Result<(), String> {
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("open: {e}"))?;
    file.write_all(data).map_err(|e| format!("write: {e}"))?;
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #[test]
    fn speed_and_reported_amount_survive_archive() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let standard = make_entry("2026-04-11", 10, "grok-4.7", 1000, 500);
        let mut fast = make_entry("2026-04-11", 10, "grok-4.7-fast", 1000, 500);
        fast.billed_cost = Some(4.2);
        let expected = standard.cost_usd() + fast.cost_usd();
        let date = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();
        assert_eq!(
            mgr.archive_completed_hours(&[standard, fast], "local:cursor", "cursor", date, 14),
            2
        );
        let rows = mgr.load_archived("local:cursor", None);
        assert_eq!(rows.len(), 2);
        assert!((rows.iter().map(ParsedEntry::cost_usd).sum::<f64>() - expected).abs() < 1e-9);
    }

    use super::*;
    use tempfile::TempDir;

    fn make_entry(date: &str, hour: u32, model: &str, input: u64, output: u64) -> ParsedEntry {
        let naive_date = NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
        let time = NaiveTime::from_hms_opt(hour, 30, 0).unwrap();
        let naive_dt = naive_date.and_time(time);
        let timestamp = Local.from_local_datetime(&naive_dt).single().unwrap();
        ParsedEntry {
            timestamp,
            model: model.to_string().into(),
            input_tokens: input,
            output_tokens: output,
            cache_creation_5m_tokens: 0,
            cache_creation_1h_tokens: 0,
            cache_read_tokens: 0,
            web_search_requests: 0,
            billed_cost: None,
            unique_hash: None,
            session_key: "test-session".to_string().into(),
            agent_scope: crate::stats::subagent::AgentScope::Main,
            session_meta: None,
        }
    }

    fn keys(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    fn claude_total(mgr: &ArchiveManager) -> u64 {
        mgr.read_raw("local:claude")
            .iter()
            .map(|r| r.input_tokens + r.out)
            .sum()
    }

    /// An archive of root `a` up to 2026-04-11 11:00, recorded as holding `a`.
    fn archive_of_a(tmp: &TempDir) -> ArchiveManager {
        let mgr = ArchiveManager::new(tmp.path());
        assert_eq!(mgr.plan_claude_roots(&keys(&["a"])), Ok(None));
        let day = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();
        mgr.archive_completed_hours(
            &[
                make_entry("2026-04-11", 10, "claude-sonnet-4-6", 1000, 0),
                make_entry("2026-04-11", 11, "claude-sonnet-4-6", 2000, 0),
            ],
            "local:claude",
            "claude",
            day,
            12,
        );
        mgr
    }

    #[test]
    fn the_first_check_takes_the_roots_in_use_as_held() {
        // An archive from before the record (an older build) with hours.
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let day = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();
        mgr.archive_completed_hours(
            &[make_entry("2026-04-11", 10, "claude-sonnet-4-6", 1000, 0)],
            "local:claude",
            "claude",
            day,
            12,
        );
        assert_eq!(mgr.plan_claude_roots(&keys(&["a", "b"])), Ok(None));
        assert_eq!(mgr.plan_claude_roots(&keys(&["a", "b"])), Ok(None));

        // Before any hour is archived, a root added is owed nothing.
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        assert_eq!(mgr.plan_claude_roots(&keys(&["a"])), Ok(None));
        assert_eq!(mgr.plan_claude_roots(&keys(&["a", "b"])), Ok(None));
    }

    #[test]
    fn a_root_added_later_is_owed_its_hours_up_to_the_frontier() {
        let tmp = TempDir::new().unwrap();
        let mgr = archive_of_a(&tmp);
        let frontier = mgr.frontier("local:claude").unwrap();
        let plan = mgr.plan_claude_roots(&keys(&["a", "b"])).unwrap().unwrap();
        assert_eq!(plan.frontier, frontier);
        assert_eq!(plan.roots, [("b".to_string(), None)]);

        let folded = mgr
            .fold_claude(
                &plan,
                &[
                    // Into a's bucket, into a bucket of its own, and past the frontier.
                    make_entry("2026-04-11", 10, "claude-sonnet-4-6", 400, 0),
                    make_entry("2026-04-11", 9, "claude-sonnet-4-6", 300, 0),
                    make_entry("2026-04-11", 12, "claude-sonnet-4-6", 9000, 0),
                ],
            )
            .unwrap();
        assert_eq!(folded, 2);
        assert_eq!(claude_total(&mgr), 3000 + 400 + 300);
        assert_eq!(mgr.frontier("local:claude"), Some(frontier));
        assert_eq!(mgr.plan_claude_roots(&keys(&["a", "b"])), Ok(None), "once");
        assert!(!mgr.fold_backup_dir().exists());
    }

    #[test]
    fn a_root_that_comes_back_is_owed_only_what_was_archived_without_it() {
        let tmp = TempDir::new().unwrap();
        let mgr = archive_of_a(&tmp);
        // a leaves at 11:00, then hour 12 is archived without it.
        assert_eq!(mgr.plan_claude_roots(&keys(&[])), Ok(None));
        let day = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();
        mgr.archive_completed_hours(
            &[make_entry("2026-04-11", 12, "claude-sonnet-4-6", 0, 0)],
            "local:claude",
            "claude",
            day,
            13,
        );
        let plan = mgr.plan_claude_roots(&keys(&["a"])).unwrap().unwrap();
        assert_eq!(
            plan.roots,
            [(
                "a".to_string(),
                Some(ArchiveFrontier {
                    date: day,
                    hour: 11
                })
            )]
        );
        // Back before another hour was archived: nothing owed.
        let tmp = TempDir::new().unwrap();
        let mgr = archive_of_a(&tmp);
        assert_eq!(mgr.plan_claude_roots(&keys(&[])), Ok(None));
        assert_eq!(mgr.plan_claude_roots(&keys(&["a"])), Ok(None));
    }

    #[test]
    fn a_fold_is_refused_when_the_archive_moved_since_its_plan() {
        let tmp = TempDir::new().unwrap();
        let mgr = archive_of_a(&tmp);
        let plan = mgr.plan_claude_roots(&keys(&["a", "b"])).unwrap().unwrap();
        let day = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();
        mgr.archive_completed_hours(
            &[make_entry("2026-04-11", 12, "claude-sonnet-4-6", 5, 0)],
            "local:claude",
            "claude",
            day,
            13,
        );
        let before = claude_total(&mgr);
        let rows = [make_entry("2026-04-11", 10, "claude-sonnet-4-6", 400, 0)];
        assert!(mgr.fold_claude(&plan, &rows).is_err());
        assert_eq!(claude_total(&mgr), before);
        // Planned again, it goes through.
        let plan = mgr.plan_claude_roots(&keys(&["a", "b"])).unwrap().unwrap();
        assert!(mgr.fold_claude(&plan, &rows).is_ok());
    }

    #[test]
    fn a_fold_cut_short_is_undone_and_a_finished_one_kept() {
        let tmp = TempDir::new().unwrap();
        let mgr = archive_of_a(&tmp);
        let month = mgr.source_dir("local:claude").join("2026-04.jsonl");
        let new_month = mgr.source_dir("local:claude").join("2026-03.jsonl");
        let original = fs::read_to_string(&month).unwrap();

        // Cut short after writing: the backup holds April, March is new.
        let backup = mgr.fold_backup_dir().join("cut");
        fs::create_dir_all(&backup).unwrap();
        fs::copy(&month, backup.join("2026-04.jsonl")).unwrap();
        atomic_write_json(
            &backup.join("manifest.json"),
            &FoldManifest {
                months: vec![
                    FoldMonth {
                        month: "2026-04".into(),
                        existed: true,
                    },
                    FoldMonth {
                        month: "2026-03".into(),
                        existed: false,
                    },
                ],
            },
        )
        .unwrap();
        fs::write(&month, "garbage\n").unwrap();
        fs::write(&new_month, "garbage\n").unwrap();
        assert_eq!(mgr.plan_claude_roots(&keys(&["a"])), Ok(None));
        assert_eq!(fs::read_to_string(&month).unwrap(), original);
        assert!(!new_month.exists());
        assert!(!backup.exists());

        // Finished (the state names it): only the backup goes.
        let plan = mgr.plan_claude_roots(&keys(&["a", "b"])).unwrap().unwrap();
        mgr.fold_claude(
            &plan,
            &[make_entry("2026-04-11", 10, "claude-sonnet-4-6", 7, 0)],
        )
        .unwrap();
        let folded = fs::read_to_string(&month).unwrap();
        let last = mgr.load_state().last_fold.unwrap();
        fs::create_dir_all(mgr.fold_backup_dir().join(&last)).unwrap();
        fs::write(
            mgr.fold_backup_dir().join(&last).join("2026-04.jsonl"),
            &original,
        )
        .unwrap();
        mgr.plan_claude_roots(&keys(&["a", "b"])).unwrap();
        assert_eq!(fs::read_to_string(&month).unwrap(), folded);
        assert!(!mgr.fold_backup_dir().join(&last).exists());
    }

    #[test]
    fn nothing_is_folded_while_a_fold_cut_short_cannot_be_undone() {
        let tmp = TempDir::new().unwrap();
        let mgr = archive_of_a(&tmp);
        let month = mgr.source_dir("local:claude").join("2026-04.jsonl");
        let before = fs::read_to_string(&month).unwrap();
        // The manifest names April as backed up, but its copy is gone.
        let backup = mgr.fold_backup_dir().join("cut");
        fs::create_dir_all(&backup).unwrap();
        atomic_write_json(
            &backup.join("manifest.json"),
            &FoldManifest {
                months: vec![FoldMonth {
                    month: "2026-04".into(),
                    existed: true,
                }],
            },
        )
        .unwrap();
        assert!(mgr.plan_claude_roots(&keys(&["a", "b"])).is_err());
        let plan = ClaudeFoldPlan {
            frontier: mgr.frontier("local:claude").unwrap(),
            roots: vec![("b".into(), None)],
        };
        let rows = [make_entry("2026-04-11", 10, "claude-sonnet-4-6", 400, 0)];
        assert!(mgr.fold_claude(&plan, &rows).is_err());
        assert_eq!(fs::read_to_string(&month).unwrap(), before);
        assert!(backup.exists(), "kept to try again");
    }

    #[test]
    fn a_finished_folds_backup_that_will_not_go_blocks_the_next_fold() {
        let tmp = TempDir::new().unwrap();
        let mgr = archive_of_a(&tmp);
        let plan = mgr.plan_claude_roots(&keys(&["a", "b"])).unwrap().unwrap();
        mgr.fold_claude(
            &plan,
            &[make_entry("2026-04-11", 10, "claude-sonnet-4-6", 400, 0)],
        )
        .unwrap();
        let last = mgr.load_state().last_fold.unwrap();
        let after_first = claude_total(&mgr);
        // Its backup is left behind and cannot be removed (a file stands in
        // for the directory, as a held one would on Windows).
        fs::create_dir_all(mgr.fold_backup_dir()).unwrap();
        fs::write(mgr.fold_backup_dir().join(&last), "held").unwrap();

        assert!(mgr.plan_claude_roots(&keys(&["a", "b", "c"])).is_err());
        let plan = ClaudeFoldPlan {
            frontier: mgr.frontier("local:claude").unwrap(),
            roots: vec![("c".into(), None)],
        };
        let rows = [make_entry("2026-04-11", 10, "claude-sonnet-4-6", 7, 0)];
        assert!(mgr.fold_claude(&plan, &rows).is_err());
        assert_eq!(
            mgr.load_state().last_fold,
            Some(last.clone()),
            "still the first fold"
        );
        assert_eq!(claude_total(&mgr), after_first);

        // Once it goes, folds go on.
        fs::remove_file(mgr.fold_backup_dir().join(&last)).unwrap();
        let plan = mgr
            .plan_claude_roots(&keys(&["a", "b", "c"]))
            .unwrap()
            .unwrap();
        assert!(mgr.fold_claude(&plan, &rows).is_ok());
        assert_eq!(claude_total(&mgr), after_first + 7);
    }

    #[test]
    fn an_unsaved_root_record_stops_the_check() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        // The state file cannot be written: a directory stands in its place.
        fs::create_dir_all(mgr.state_path()).unwrap();
        assert!(mgr.plan_claude_roots(&keys(&["a"])).is_err());
    }

    #[test]
    fn a_root_with_nothing_to_fold_is_only_recorded() {
        let tmp = TempDir::new().unwrap();
        let mgr = archive_of_a(&tmp);
        let before = claude_total(&mgr);
        let plan = mgr.plan_claude_roots(&keys(&["a", "b"])).unwrap().unwrap();
        assert_eq!(mgr.fold_claude(&plan, &[]), Ok(0));
        assert_eq!(mgr.plan_claude_roots(&keys(&["a", "b"])), Ok(None));
        assert_eq!(claude_total(&mgr), before);
        assert!(!mgr.fold_backup_dir().exists());
        assert_eq!(mgr.load_state().last_fold, None);
    }

    #[test]
    fn another_archives_lock_is_taken_while_one_is_held() {
        let (one, two) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let (a, b) = (
            ArchiveManager::new(one.path()),
            ArchiveManager::new(two.path()),
        );
        let _outer = a.exclusive();
        {
            let _inner = b.exclusive();
            let _again = a.exclusive();
            let held = std::thread::scope(|scope| {
                scope
                    .spawn(|| (a.io.try_lock().is_err(), b.io.try_lock().is_err()))
                    .join()
                    .unwrap()
            });
            assert_eq!(held, (true, true));
        }
        // The nested holds ended; the outer one still holds `a`.
        let held = std::thread::scope(|scope| {
            scope
                .spawn(|| (a.io.try_lock().is_err(), b.io.try_lock().is_err()))
                .join()
                .unwrap()
        });
        assert_eq!(held, (true, false));
    }

    #[test]
    fn buckets_of_two_accounts_add_up_each_priced_as_its_own() {
        let mut a = ArchivedHourly::for_entry(
            &make_entry("2026-04-11", 10, "claude-opus-4-6", 0, 0),
            "claude",
        );
        a.add_entry(&make_entry("2026-04-11", 10, "claude-opus-4-6", 1000, 100));
        let mut b = ArchivedHourly::for_entry(
            &make_entry("2026-04-11", 10, "claude-opus-4-6-fast", 0, 0),
            "claude",
        );
        b.add_entry(&make_entry(
            "2026-04-11",
            10,
            "claude-opus-4-6-fast",
            1000,
            100,
        ));
        b.billed_cost = Some(1.5);
        let (cost_a, cost_b) = (a.cost(), b.cost());
        let mut sum = a.clone();
        sum.add_from(&b);
        assert_eq!(sum.input_tokens, 2000);
        assert_eq!(sum.out, 200);
        assert!((sum.billed_cost.unwrap() - (cost_a + cost_b)).abs() < 1e-12);
        assert_eq!(sum.raw_model, None, "two models");
        // Neither priced by the provider: tokens alone, priced at query time.
        let mut plain = a.clone();
        plain.add_from(&a);
        assert_eq!(plain.billed_cost, None);
        assert_eq!(plain.raw_model, a.raw_model);
    }

    #[test]
    fn the_root_record_survives_archives_of_other_sources_meanwhile() {
        let tmp = TempDir::new().unwrap();
        let mgr = archive_of_a(&tmp);
        let day = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();
        std::thread::scope(|scope| {
            for provider in ["codex", "kimi", "gemini"] {
                let mgr = mgr.clone();
                scope.spawn(move || {
                    for hour in 1..12 {
                        mgr.archive_completed_hours(
                            &[make_entry("2026-04-11", hour - 1, "gpt-5", 10, 0)],
                            &format!("local:{provider}"),
                            provider,
                            day,
                            hour as u8,
                        );
                    }
                });
            }
            let mgr = mgr.clone();
            scope.spawn(move || {
                let plan = mgr.plan_claude_roots(&keys(&["a", "b"])).unwrap().unwrap();
                mgr.fold_claude(
                    &plan,
                    &[make_entry("2026-04-11", 10, "claude-sonnet-4-6", 1, 0)],
                )
                .unwrap();
            });
        });
        assert_eq!(mgr.plan_claude_roots(&keys(&["a", "b"])), Ok(None));
        for provider in ["codex", "kimi", "gemini"] {
            assert_eq!(mgr.frontier(&format!("local:{provider}")).unwrap().hour, 10);
        }
    }

    #[test]
    fn archives_completed_hours_and_skips_current() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());

        let entries = vec![
            make_entry("2026-04-11", 10, "claude-sonnet-4-6-20260301", 1000, 500),
            make_entry("2026-04-11", 10, "claude-sonnet-4-6-20260301", 2000, 800),
            make_entry("2026-04-11", 11, "claude-opus-4-6-20260301", 500, 200),
            make_entry("2026-04-11", 14, "claude-sonnet-4-6-20260301", 100, 50), // current hour
        ];

        let current_date = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();
        let count =
            mgr.archive_completed_hours(&entries, "local:claude", "claude", current_date, 14);

        // Should archive hours 10 and 11, but not 14 (current hour).
        assert_eq!(count, 2); // 2 aggregate records: (h10, sonnet-4-6) + (h11, opus-4-6)

        // Verify frontier.
        let frontier = mgr.frontier("local:claude").unwrap();
        assert_eq!(frontier.date, current_date);
        assert_eq!(frontier.hour, 11);

        // Verify archived data is loadable.
        let loaded = mgr.load_archived("local:claude", None);
        assert_eq!(loaded.len(), 2);

        let raw = mgr.read_raw("local:claude");
        let opus = raw.iter().find(|record| record.mk == "opus-4-6").unwrap();
        assert_eq!(opus.raw_model.as_deref(), Some("claude-opus-4-6-20260301"));

        // Hour 10 sonnet should have aggregated tokens.
        let h10 = loaded.iter().find(|e| e.timestamp.hour() == 10).unwrap();
        assert_eq!(h10.input_tokens, 3000); // 1000 + 2000
        assert_eq!(h10.output_tokens, 1300); // 500 + 800
    }

    #[test]
    fn does_not_re_archive_already_archived_hours() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());

        let entries = vec![make_entry(
            "2026-04-11",
            10,
            "claude-sonnet-4-6-20260301",
            1000,
            500,
        )];

        let current_date = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();
        let count =
            mgr.archive_completed_hours(&entries, "local:claude", "claude", current_date, 14);
        assert_eq!(count, 1);

        // Archive again — should write 0 because hour 10 is already archived.
        let count =
            mgr.archive_completed_hours(&entries, "local:claude", "claude", current_date, 14);
        assert_eq!(count, 0);
    }

    #[test]
    fn reset_forgets_the_frontier_it_kept_in_memory() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let entries = vec![make_entry("2026-04-11", 10, "claude-sonnet-4-6", 1, 1)];
        let today = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();
        mgr.archive_completed_hours(&entries, "local:claude", "claude", today, 14);
        assert!(mgr.clone().frontier("local:claude").is_some());

        mgr.reset();
        assert_eq!(mgr.frontier("local:claude"), None);
    }

    #[test]
    fn does_not_advance_frontier_when_append_fails() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let source_dir = mgr.source_dir("local:claude");
        fs::create_dir_all(&source_dir).unwrap();
        // Monthly path is a directory so append_to_file cannot open it.
        fs::create_dir_all(source_dir.join("2026-04.jsonl")).unwrap();

        let entries = vec![make_entry(
            "2026-04-11",
            10,
            "claude-sonnet-4-6-20260301",
            1000,
            500,
        )];
        let current_date = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();
        let count =
            mgr.archive_completed_hours(&entries, "local:claude", "claude", current_date, 14);

        assert_eq!(count, 0);
        assert!(
            mgr.frontier("local:claude").is_none(),
            "frontier must not advance when the hour was not written"
        );
    }

    #[test]
    fn load_archived_filters_by_since_date() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());

        let entries = vec![
            make_entry("2026-04-10", 10, "claude-sonnet-4-6-20260301", 1000, 500),
            make_entry("2026-04-11", 10, "claude-sonnet-4-6-20260301", 2000, 800),
        ];

        let current_date = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();
        mgr.archive_completed_hours(&entries, "local:claude", "claude", current_date, 14);

        let since = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();
        let loaded = mgr.load_archived("local:claude", Some(since));

        // Should only return the April 11 entry.
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].input_tokens, 2000);
    }

    #[test]
    fn frontier_covers_correctly() {
        let f = ArchiveFrontier {
            date: NaiveDate::from_ymd_opt(2026, 4, 11).unwrap(),
            hour: 14,
        };

        // Same date, earlier hour → covered.
        assert!(f.covers(NaiveDate::from_ymd_opt(2026, 4, 11).unwrap(), 10));
        // Same date, same hour → covered.
        assert!(f.covers(NaiveDate::from_ymd_opt(2026, 4, 11).unwrap(), 14));
        // Same date, later hour → NOT covered.
        assert!(!f.covers(NaiveDate::from_ymd_opt(2026, 4, 11).unwrap(), 15));
        // Earlier date → covered.
        assert!(f.covers(NaiveDate::from_ymd_opt(2026, 4, 10).unwrap(), 23));
        // Later date → NOT covered.
        assert!(!f.covers(NaiveDate::from_ymd_opt(2026, 4, 12).unwrap(), 0));
    }

    #[test]
    fn is_up_to_date_at_prev_hour() {
        let f = ArchiveFrontier {
            date: NaiveDate::from_ymd_opt(2026, 4, 11).unwrap(),
            hour: 13,
        };
        // Frontier at hour 13, current hour 14 → up to date (13 == 14-1).
        assert!(f.is_up_to_date(NaiveDate::from_ymd_opt(2026, 4, 11).unwrap(), 14));
        // Frontier at hour 13, current hour 15 → NOT up to date (hour 14 missing).
        assert!(!f.is_up_to_date(NaiveDate::from_ymd_opt(2026, 4, 11).unwrap(), 15));
        // Frontier at hour 13 today, current hour 0 tomorrow → NOT up to date.
        assert!(!f.is_up_to_date(NaiveDate::from_ymd_opt(2026, 4, 12).unwrap(), 0));
    }

    #[test]
    fn is_up_to_date_midnight_boundary() {
        let f = ArchiveFrontier {
            date: NaiveDate::from_ymd_opt(2026, 4, 11).unwrap(),
            hour: 23,
        };
        // Frontier at hour 23, current hour 0 next day → up to date.
        assert!(f.is_up_to_date(NaiveDate::from_ymd_opt(2026, 4, 12).unwrap(), 0));
        // Frontier at hour 23, current hour 1 next day → NOT up to date.
        assert!(!f.is_up_to_date(NaiveDate::from_ymd_opt(2026, 4, 12).unwrap(), 1));
    }

    #[test]
    fn is_up_to_date_ahead_of_current() {
        let f = ArchiveFrontier {
            date: NaiveDate::from_ymd_opt(2026, 4, 12).unwrap(),
            hour: 10,
        };
        // Frontier is a day ahead → up to date.
        assert!(f.is_up_to_date(NaiveDate::from_ymd_opt(2026, 4, 11).unwrap(), 14));
    }

    #[test]
    fn should_scan_once_per_hour_and_stamp() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let date = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();

        assert!(mgr.should_scan("local:claude", date, 14, 0));
        assert!(!mgr.should_scan("local:claude", date, 14, 0));
        // Clones (parser.archive() hands out copies) share the memo.
        assert!(!mgr.clone().should_scan("local:claude", date, 14, 0));
        // Sources are tracked independently.
        assert!(mgr.should_scan("local:codex", date, 14, 0));

        // Next hour, or a changed source file, scans again.
        assert!(mgr.should_scan("local:claude", date, 15, 0));
        assert!(mgr.should_scan("local:claude", date, 15, 42));
        assert!(!mgr.should_scan("local:claude", date, 15, 42));

        mgr.reset();
        assert!(mgr.should_scan("local:claude", date, 15, 42));
    }

    #[test]
    fn empty_entries_returns_zero() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let current_date = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();
        let count = mgr.archive_completed_hours(&[], "local:claude", "claude", current_date, 14);
        assert_eq!(count, 0);
    }

    #[test]
    fn load_from_nonexistent_source_returns_empty() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let loaded = mgr.load_archived("local:claude", None);
        assert!(loaded.is_empty());
    }

    // ── Import / export ──

    fn arch(d: &str, h: u8, mk: &str, input: u64, out: u64) -> ArchivedHourly {
        ArchivedHourly {
            d: d.to_string(),
            h,
            mk: mk.to_string(),
            mn: mk.to_string(),
            billed_cost: None,
            raw_model: None,
            input_tokens: input,
            out,
            c5: 0,
            c1: 0,
            cr: 0,
            ws: 0,
            p: "claude".to_string(),
        }
    }

    /// A date far enough ahead that every test record counts as a completed hour.
    fn future_date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2999, 1, 1).unwrap()
    }

    #[test]
    fn load_archived_repairs_major_only_claude_5_keys() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let records = vec![
            arch("2026-06-29", 1, "sonnet", 1, 1),
            arch("2026-06-30", 2, "sonnet", 1, 1),
            arch("2026-07-23", 3, "opus", 1, 1),
            arch("2026-07-24", 4, "opus", 1, 1),
        ];
        mgr.import_source("local:claude", &records, future_date(), 0);

        let loaded = mgr.load_archived("local:claude", None);
        let model_at_hour = |hour| {
            loaded
                .iter()
                .find(|entry| entry.timestamp.hour() == hour)
                .map(|entry| &*entry.model)
        };

        assert_eq!(model_at_hour(1), Some("sonnet"));
        assert_eq!(model_at_hour(2), Some("sonnet-5"));
        assert_eq!(model_at_hour(3), Some("opus"));
        assert_eq!(model_at_hour(4), Some("opus-5"));
    }

    #[test]
    fn import_into_fresh_source_adds_records_and_advances_frontier() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());

        let records = vec![
            arch("2026-04-10", 9, "sonnet-4-6", 1000, 500),
            arch("2026-04-10", 10, "sonnet-4-6", 2000, 800),
        ];
        let stats = mgr.import_source("local:claude", &records, future_date(), 0);

        assert_eq!(stats.seen, 2);
        assert_eq!(stats.new_buckets, 2);
        assert_eq!(stats.deduped, 0);

        let f = mgr.frontier("local:claude").expect("frontier set");
        assert_eq!(f.date, NaiveDate::from_ymd_opt(2026, 4, 10).unwrap());
        assert_eq!(f.hour, 10);

        assert_eq!(mgr.read_raw("local:claude").len(), 2);
    }

    #[test]
    fn import_is_idempotent() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());

        let records = vec![
            arch("2026-04-10", 9, "sonnet-4-6", 1000, 500),
            arch("2026-04-10", 10, "opus-4-6", 2000, 800),
        ];
        mgr.import_source("local:claude", &records, future_date(), 0);
        let after_first = mgr.read_raw("local:claude");

        // Re-import the SAME data — must be a no-op (this is the "去重" guarantee).
        let stats = mgr.import_source("local:claude", &records, future_date(), 0);
        assert_eq!(stats.new_buckets, 0, "no new buckets on re-import");
        assert_eq!(stats.deduped, stats.seen, "every record deduped");

        let after_second = mgr.read_raw("local:claude");
        assert_eq!(after_first.len(), after_second.len());

        let sum =
            |recs: &[ArchivedHourly]| -> u64 { recs.iter().map(|r| r.input_tokens + r.out).sum() };
        assert_eq!(sum(&after_first), sum(&after_second), "totals unchanged");
    }

    #[test]
    fn import_collision_takes_field_wise_max() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());

        mgr.import_source(
            "local:claude",
            &[arch("2026-04-10", 9, "sonnet-4-6", 1000, 500)],
            future_date(),
            0,
        );
        // Smaller snapshot of the same bucket — max keeps the larger.
        mgr.import_source(
            "local:claude",
            &[arch("2026-04-10", 9, "sonnet-4-6", 400, 200)],
            future_date(),
            0,
        );
        let recs = mgr.read_raw("local:claude");
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].input_tokens, 1000);
        assert_eq!(recs[0].out, 500);

        // Larger snapshot — max moves up.
        mgr.import_source(
            "local:claude",
            &[arch("2026-04-10", 9, "sonnet-4-6", 2500, 900)],
            future_date(),
            0,
        );
        let recs = mgr.read_raw("local:claude");
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].input_tokens, 2500);
        assert_eq!(recs[0].out, 900);
    }

    #[test]
    fn export_read_raw_then_import_roundtrips_to_fresh_manager() {
        let src_tmp = TempDir::new().unwrap();
        let src = ArchiveManager::new(src_tmp.path());
        let entries = vec![
            make_entry("2026-04-11", 10, "claude-sonnet-4-6-20260301", 1000, 500),
            make_entry("2026-04-11", 11, "claude-opus-4-6-20260301", 300, 100),
        ];
        let current_date = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();
        src.archive_completed_hours(&entries, "local:claude", "claude", current_date, 14);
        let exported = src.read_raw("local:claude");
        assert_eq!(exported.len(), 2);

        // Import into a brand-new manager (simulates a fresh machine).
        let dst_tmp = TempDir::new().unwrap();
        let dst = ArchiveManager::new(dst_tmp.path());
        let stats = dst.import_source("local:claude", &exported, future_date(), 0);
        assert_eq!(stats.new_buckets, 2);

        let imported = dst.load_archived("local:claude", None);
        assert_eq!(imported.len(), 2);
        let h10 = imported.iter().find(|e| e.timestamp.hour() == 10).unwrap();
        assert_eq!(h10.input_tokens, 1000);
        assert_eq!(h10.output_tokens, 500);
    }

    #[test]
    fn import_does_not_advance_frontier_over_current_hour() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let today = NaiveDate::from_ymd_opt(2026, 4, 11).unwrap();

        // Current (incomplete) hour 14 — must NOT advance the frontier.
        mgr.import_source(
            "local:claude",
            &[arch("2026-04-11", 14, "sonnet-4-6", 100, 50)],
            today,
            14,
        );
        assert!(
            mgr.frontier("local:claude").is_none(),
            "current-hour import must not advance the frontier"
        );

        // A completed hour 12 DOES advance it.
        mgr.import_source(
            "local:claude",
            &[arch("2026-04-11", 12, "sonnet-4-6", 100, 50)],
            today,
            14,
        );
        let f = mgr
            .frontier("local:claude")
            .expect("frontier set for completed hour");
        assert_eq!(f.hour, 12);
    }

    #[test]
    fn read_raw_collapses_duplicate_buckets() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let dir = mgr.source_dir("local:claude");
        fs::create_dir_all(&dir).unwrap();

        // Two lines for the SAME (date,hour,model,provider) bucket — the shape a
        // re-archive after a frontier reset leaves on disk.
        let a = arch("2026-04-10", 9, "sonnet-4-6", 1000, 500);
        let mut b = arch("2026-04-10", 9, "sonnet-4-6", 1500, 400);
        b.c5 = 50;
        let body = format!(
            "{}\n{}\n",
            serde_json::to_string(&a).unwrap(),
            serde_json::to_string(&b).unwrap()
        );
        fs::write(dir.join("2026-04.jsonl"), body).unwrap();

        // read_raw collapses to one bucket with field-wise max — no double count.
        let raw = mgr.read_raw("local:claude");
        assert_eq!(raw.len(), 1, "duplicate lines collapse to one bucket");
        assert_eq!(raw[0].input_tokens, 1500);
        assert_eq!(raw[0].out, 500);
        assert_eq!(raw[0].c5, 50);

        // load_archived collapses too — one synthetic entry, not two.
        let loaded = mgr.load_archived("local:claude", None);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].input_tokens, 1500);
        assert_eq!(loaded[0].output_tokens, 500);
    }

    #[test]
    fn read_raw_keeps_distinct_buckets_separate() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let dir = mgr.source_dir("local:claude");
        fs::create_dir_all(&dir).unwrap();
        // Distinct hour + distinct model → must NOT be merged.
        let body = format!(
            "{}\n{}\n{}\n",
            serde_json::to_string(&arch("2026-04-10", 9, "sonnet-4-6", 100, 50)).unwrap(),
            serde_json::to_string(&arch("2026-04-10", 10, "sonnet-4-6", 100, 50)).unwrap(),
            serde_json::to_string(&arch("2026-04-10", 9, "opus-4-6", 100, 50)).unwrap(),
        );
        fs::write(dir.join("2026-04.jsonl"), body).unwrap();
        assert_eq!(mgr.read_raw("local:claude").len(), 3);
    }

    #[test]
    fn antigravity_rows_fold_into_gemini() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let mut row = arch("2026-04-10", 9, "gemini-4-neon", 10, 5);
        row.p = String::from("antigravity");
        mgr.import_source("local:antigravity", &[row], future_date(), 0);

        assert_eq!(mgr.fold_antigravity_into_gemini(future_date(), 0), 1);
        assert_eq!(mgr.fold_antigravity_into_gemini(future_date(), 0), 0);
        let rows = mgr.read_raw("local:gemini");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].p, "gemini");
        assert!(mgr.read_raw("local:antigravity").is_empty());
    }

    #[test]
    fn remove_source_deletes_dir_and_frontier() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        mgr.import_source(
            "device:phantom-abcd1234",
            &[arch("2026-04-10", 9, "sonnet-4-6", 10, 5)],
            future_date(),
            0,
        );
        assert!(mgr
            .list_sources()
            .contains(&"device:phantom-abcd1234".to_string()));
        assert!(mgr.frontier("device:phantom-abcd1234").is_some());

        mgr.remove_source("device:phantom-abcd1234");
        assert!(!mgr
            .list_sources()
            .contains(&"device:phantom-abcd1234".to_string()));
        assert!(mgr.frontier("device:phantom-abcd1234").is_none());
    }

    #[test]
    fn removes_self_duplicate_device_but_keeps_peers_and_configured() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let fd = future_date();

        // This machine's own local data.
        mgr.import_source(
            "local:claude",
            &[arch("2026-04-10", 9, "sonnet-4-6", 1000, 500)],
            fd,
            0,
        );
        // A phantom: our own data re-imported under a drifted slug (EXACT match).
        mgr.import_source(
            "device:thismac-aaaa1111",
            &[arch("2026-04-10", 9, "sonnet-4-6", 1000, 500)],
            fd,
            0,
        );
        // A genuine peer with DIFFERENT numbers → must be kept.
        mgr.import_source(
            "device:peer-bbbb2222",
            &[arch("2026-04-10", 9, "sonnet-4-6", 7777, 3333)],
            fd,
            0,
        );
        // A configured SSH device whose data happens to equal local → kept (the
        // `configured` guard is what protects it).
        let mut ssh = arch("2026-04-10", 9, "sonnet-4-6", 1000, 500);
        ssh.p = "all".to_string();
        mgr.import_source("device:myserver", &[ssh], fd, 0);

        let configured: HashSet<String> = ["myserver".to_string()].into_iter().collect();
        let removed = mgr.remove_self_duplicate_devices(&configured);

        assert_eq!(removed, vec!["device:thismac-aaaa1111".to_string()]);
        let sources = mgr.list_sources();
        assert!(!sources.contains(&"device:thismac-aaaa1111".to_string()));
        assert!(sources.contains(&"device:peer-bbbb2222".to_string()));
        assert!(sources.contains(&"device:myserver".to_string()));
        assert!(sources.contains(&"local:claude".to_string()));
    }

    #[test]
    fn self_duplicate_cleanup_noop_without_local_data() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        // No local:* data → never remove anything (can't prove a device is ours).
        mgr.import_source(
            "device:peer-cccc3333",
            &[arch("2026-04-10", 9, "sonnet-4-6", 1000, 500)],
            future_date(),
            0,
        );
        let removed = mgr.remove_self_duplicate_devices(&HashSet::new());
        assert!(removed.is_empty());
        assert!(mgr
            .list_sources()
            .contains(&"device:peer-cccc3333".to_string()));
    }

    #[test]
    fn list_sources_includes_local_and_devices() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        mgr.import_source(
            "local:claude",
            &[arch("2026-04-10", 9, "sonnet-4-6", 10, 5)],
            future_date(),
            0,
        );
        let mut dev = arch("2026-04-10", 9, "sonnet-4-6", 10, 5);
        dev.p = "all".to_string();
        mgr.import_source("device:my-server", &[dev], future_date(), 0);

        let sources = mgr.list_sources();
        assert!(sources.contains(&"local:claude".to_string()));
        assert!(sources.contains(&"device:my-server".to_string()));
    }

    #[test]
    fn merge_legacy_alias_collapses_into_canonical_sibling() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let fd = future_date();

        // Legacy hash-less alias holds an EXTRA hour the canonical lacks, to prove
        // the merge preserves data (field-wise max, not a blind delete).
        mgr.import_source(
            "device:thomas-Linux-Desktop-Linux",
            &[
                arch("2026-04-10", 9, "opus-4-6", 100, 50),
                arch("2026-04-10", 10, "opus-4-6", 200, 80),
            ],
            fd,
            0,
        );
        // Canonical (frozen-slug) sibling — same machine, with the 8-hex hash.
        mgr.import_source(
            "device:thomas-Linux-Desktop-Linux-3033b0e0",
            &[arch("2026-04-10", 9, "opus-4-6", 100, 50)],
            fd,
            0,
        );
        // A configured host that is a prefix of another source → must NOT merge.
        mgr.import_source(
            "device:srv",
            &[arch("2026-04-10", 9, "opus-4-6", 1, 1)],
            fd,
            0,
        );
        mgr.import_source(
            "device:srv-deadbeef",
            &[arch("2026-04-10", 9, "opus-4-6", 2, 2)],
            fd,
            0,
        );

        let configured: HashSet<String> = ["srv".to_string()].into_iter().collect();
        let removed = mgr.merge_legacy_alias_duplicates(&configured, fd, 0);

        assert_eq!(
            removed,
            vec!["device:thomas-Linux-Desktop-Linux".to_string()]
        );
        let sources = mgr.list_sources();
        assert!(!sources.contains(&"device:thomas-Linux-Desktop-Linux".to_string()));
        assert!(sources.contains(&"device:thomas-Linux-Desktop-Linux-3033b0e0".to_string()));
        // The configured host and its hashed sibling are both untouched.
        assert!(sources.contains(&"device:srv".to_string()));
        assert!(sources.contains(&"device:srv-deadbeef".to_string()));

        // Canonical now carries the legacy's extra hour (data merged, not lost).
        let canonical = mgr.read_raw("device:thomas-Linux-Desktop-Linux-3033b0e0");
        assert_eq!(
            canonical.len(),
            2,
            "canonical should hold both hours after merge"
        );
        assert!(canonical.iter().any(|r| r.h == 10 && r.out == 80));
    }

    fn plant_device_jsonl(app_data: &Path, alias: &str, rec: &ArchivedHourly) {
        let dir = app_data.join("usage-archive").join("devices").join(alias);
        fs::create_dir_all(&dir).unwrap();
        let month = rec.d.get(..7).unwrap_or(&rec.d);
        let line = serde_json::to_string(rec).unwrap();
        fs::write(dir.join(format!("{month}.jsonl")), format!("{line}\n")).unwrap();
    }

    #[test]
    fn import_folds_device_cursor_into_local() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let fd = future_date();

        let mut cursor = arch("2026-04-10", 9, "grok-4.6", 2000, 600);
        cursor.p = "cursor".to_string();
        let claude = arch("2026-04-10", 9, "sonnet-4-6", 100, 50);

        mgr.import_source("device:peer-mac", &[cursor.clone(), claude.clone()], fd, 0);

        let local_cursor = mgr.read_raw("local:cursor");
        assert_eq!(local_cursor.len(), 1);
        assert_eq!(local_cursor[0].input_tokens, 2000);
        assert_eq!(local_cursor[0].p, "cursor");

        let device = mgr.load_archived("device:peer-mac", None);
        assert_eq!(device.len(), 1, "device must not surface the Cursor row");
        assert_eq!(device[0].input_tokens, 100);

        let device_raw = mgr.read_raw("device:peer-mac");
        assert!(device_raw.iter().all(|r| r.p != "cursor"));
    }

    #[test]
    fn import_retags_device_rows_to_all_so_peer_copy_shares_bucket() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let fd = future_date();
        let mut own = arch("2026-04-10", 9, "sonnet-4-6", 1000, 500);
        own.p = "all".to_string();
        mgr.import_source("device:srv", &[own], fd, 0);
        // Peer's export of the same hour arrives tagged claude.
        let peer = arch("2026-04-10", 9, "sonnet-4-6", 1200, 400);
        mgr.import_source("device:srv", &[peer], fd, 0);
        let rows = mgr.read_raw("device:srv");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].p, "all");
        assert_eq!((rows[0].input_tokens, rows[0].out), (1200, 500));
        // Nothing left for the cleanup fold to do.
        assert_eq!(mgr.fold_device_providers_into_all(), 0);
    }

    #[test]
    fn fold_device_providers_collapses_ssh_double_count() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let fd = future_date();

        // Our own SSH archive of the server (p=all) + a peer's copy of the same
        // hour imported by an older build (p=claude) + a cursor row to leave alone.
        let mut own = arch("2026-04-10", 9, "sonnet-4-6", 1000, 500);
        own.p = "all".to_string();
        let peer = arch("2026-04-10", 9, "sonnet-4-6", 1200, 500);
        let mut cursor = arch("2026-04-10", 9, "grok-4.6", 7, 7);
        cursor.p = "cursor".to_string();
        mgr.rewrite_source("device:srv", [&own, &peer, &cursor]);

        assert_eq!(mgr.fold_device_providers_into_all(), 1);
        let rows = mgr.read_raw("device:srv");
        let all: Vec<_> = rows.iter().filter(|r| r.p == "all").collect();
        assert_eq!(all.len(), 1, "one bucket, not two");
        assert_eq!(all[0].input_tokens, 1200, "field-wise max, not sum");
        assert_eq!(rows.iter().filter(|r| r.p == "cursor").count(), 1);

        // Idempotent: nothing left to fold, source untouched.
        assert_eq!(mgr.fold_device_providers_into_all(), 0);
        let _ = fd;
    }

    #[test]
    fn load_archived_skips_legacy_device_cursor_rows() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());

        let mut cursor = arch("2026-04-10", 9, "grok-4.6", 2000, 600);
        cursor.p = "cursor".to_string();
        plant_device_jsonl(tmp.path(), "old-peer", &cursor);

        let loaded = mgr.load_archived("device:old-peer", None);
        assert!(
            loaded.is_empty(),
            "legacy device Cursor rows must not enter query totals"
        );
        assert_eq!(mgr.read_raw("device:old-peer").len(), 1);
    }

    #[test]
    fn fold_shared_cursor_merges_into_local_and_drops_cursor_only_device() {
        let tmp = TempDir::new().unwrap();
        let mgr = ArchiveManager::new(tmp.path());
        let fd = future_date();

        let mut local = arch("2026-04-10", 9, "grok-4.6", 1000, 300);
        local.p = "cursor".to_string();
        mgr.import_source("local:cursor", &[local], fd, 0);

        let mut peer_same_hour = arch("2026-04-10", 9, "grok-4.6", 2000, 600);
        peer_same_hour.p = "cursor".to_string();
        let mut peer_extra_hour = arch("2026-04-10", 10, "grok-4.6", 50, 10);
        peer_extra_hour.p = "cursor".to_string();
        let dir = tmp
            .path()
            .join("usage-archive")
            .join("devices")
            .join("peer-only-cursor");
        fs::create_dir_all(&dir).unwrap();
        let line1 = serde_json::to_string(&peer_same_hour).unwrap();
        let line2 = serde_json::to_string(&peer_extra_hour).unwrap();
        fs::write(dir.join("2026-04.jsonl"), format!("{line1}\n{line2}\n")).unwrap();

        let folded = mgr.fold_shared_cursor_into_local(fd, 0);
        assert_eq!(folded, 2);
        assert!(
            !mgr.list_sources()
                .contains(&"device:peer-only-cursor".to_string()),
            "a device that only held shared Cursor rows should disappear"
        );

        let local_cursor = mgr.read_raw("local:cursor");
        assert_eq!(local_cursor.len(), 2);
        let hour9 = local_cursor.iter().find(|r| r.h == 9).unwrap();
        assert_eq!(
            hour9.input_tokens, 2000,
            "same-hour Cursor buckets merge by field-wise max, not sum"
        );
        assert!(local_cursor
            .iter()
            .any(|r| r.h == 10 && r.input_tokens == 50));
    }
}

#[cfg(test)]
mod day_tests {
    use super::{hour_start, is_archive_day};
    use chrono::{FixedOffset, LocalResult, NaiveDate, TimeZone};

    #[test]
    fn an_hour_the_clock_repeats_or_skips_keeps_its_day() {
        let edt = FixedOffset::west_opt(4 * 3600).unwrap();
        let est = FixedOffset::west_opt(5 * 3600).unwrap();

        // Clocks go back: 01:00 comes twice.
        let repeated = NaiveDate::from_ymd_opt(2026, 11, 1)
            .unwrap()
            .and_hms_opt(1, 0, 0)
            .unwrap();
        let first = edt.from_local_datetime(&repeated).unwrap();
        let second = est.from_local_datetime(&repeated).unwrap();
        assert_eq!(
            hour_start(repeated, |_| LocalResult::Ambiguous(first, second)),
            Some(first)
        );

        // Clocks go forward: there is no 02:00.
        let skipped = NaiveDate::from_ymd_opt(2026, 3, 8)
            .unwrap()
            .and_hms_opt(2, 0, 0)
            .unwrap();
        let next = edt
            .from_local_datetime(&(skipped + chrono::Duration::hours(1)))
            .unwrap();
        assert_eq!(
            hour_start(skipped, |t| if t == skipped {
                LocalResult::None
            } else {
                edt.from_local_datetime(&t)
            }),
            Some(next)
        );
    }

    #[test]
    fn only_a_real_day_names_a_month_file() {
        assert!(is_archive_day("2026-04-09"));
        for bad in [
            "-202-01-01",
            "000001-1-1",
            "../pwn",
            "/tmp/a你/../../evil",
            "2026-13-01",
            "2026-04-9",
            "2026/04/09",
            "",
        ] {
            assert!(!is_archive_day(bad), "{bad}");
        }
    }
}
