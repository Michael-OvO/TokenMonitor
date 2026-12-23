// ─────────────────────────────────────────────────────────────────────────────
// Usage import / export — back up the usage archive and merge it back in with
// idempotent dedup.
//
// Operates on the ArchivedHourly aggregate layer (the durable, provider-agnostic
// record). The ARCHIVE dedups by bucket identity (source, d, h, mk, p) with
// field-wise max, so re-importing the same data is a no-op.
//
// Export shape (both formats below) is human-report-oriented: it drops the raw
// archive `p` tag and instead carries a resolved `provider` (always one of
// claude/codex/cursor, never "all") plus a computed USD `cost`. On IMPORT the
// bucket `p` is reconstructed (legacy record.p > new record.provider > JSONL
// line provider > "all") and `cost` is ignored (the archive recomputes cost with
// live pricing). Old files that still carry `p` import unchanged.
//
// Two on-disk shapes:
//   • Manual Export button → ONE pretty-printed JSON document ("snapshot").
//   • Background auto-export → a line-delimited JSONL log APPENDED to on the
//     refresh cadence (completed hours are immutable and only grow).
// Import transparently reads BOTH shapes (and their pre-`provider`/`cost`
// predecessors).
// ─────────────────────────────────────────────────────────────────────────────

use super::AppState;
use crate::usage::archive::{ArchiveFrontier, ArchiveManager, ArchivedHourly, ImportSourceStats};
use chrono::{NaiveDate, Timelike};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::SystemTime;
use tauri::{AppHandle, State};

const EXPORT_FORMAT: &str = "tokenmonitor-usage-export";
const EXPORT_FORMAT_VERSION: u32 = 1;

/// JSONL auto-export format tag + version (independent of the snapshot format).
const EXPORT_FORMAT_JSONL: &str = "tokenmonitor-usage-export-jsonl";
const EXPORT_FORMAT_JSONL_VERSION: u32 = 1;

/// The background auto-export writes ONE file PER DEVICE:
/// `TokenMonitor-Usage-<deviceSlug>.jsonl`. A single writer per file means a
/// cloud-sync folder (OneDrive/Dropbox/…) never produces a "conflicted copy" —
/// the classic failure mode of many machines writing one shared file. Peers'
/// files (other devices) are read but never written by this machine.
const AUTO_EXPORT_FILE_PREFIX: &str = "TokenMonitor-Usage-";
const AUTO_EXPORT_FILE_SUFFIX: &str = ".jsonl";

/// This machine's auto-export file name, `TokenMonitor-Usage-<slug>.jsonl`.
fn auto_export_file_name() -> String {
    format!(
        "{AUTO_EXPORT_FILE_PREFIX}{}{AUTO_EXPORT_FILE_SUFFIX}",
        device_slug()
    )
}

/// Defensive per-line cap when importing JSONL. A record line is ~150 bytes;
/// anything past this is treated as corrupt and skipped rather than allocated,
/// bounding memory on a malformed/hostile file.
const MAX_JSONL_LINE_BYTES: usize = 1_048_576;

/// Background auto-export preferences, mirrored from the frontend settings via
/// `set_auto_export_config`. When `enabled` and a `folder` is set, the refresh
/// loop appends new archive records into that folder's JSONL file.
#[derive(Clone, Default)]
pub struct AutoExportConfig {
    pub enabled: bool,
    pub folder: Option<String>,
    /// Lowercased model keys hidden in the UI. Records for these models are
    /// excluded from the exported file so the backup mirrors what the dashboard
    /// shows. Mirrored from the frontend `hiddenModels` setting via
    /// `set_auto_export_config`; a change forces a full rewrite (see that command)
    /// so previously-written hidden rows are dropped and un-hidden rows reappear.
    pub hidden_models: HashSet<String>,
}

/// Normalize a hidden-model list to the comparison form: trimmed, lowercased,
/// de-duplicated, empties dropped. Mirrors the frontend `normalizeHiddenModels`
/// and the archive's normalized `mk`, so export visibility == UI visibility.
pub(crate) fn normalize_hidden_models(models: Vec<String>) -> HashSet<String> {
    models
        .into_iter()
        .map(|m| m.trim().to_lowercase())
        .filter(|m| !m.is_empty())
        .collect()
}

/// True if a record's model is hidden and must be excluded from export.
fn record_hidden(r: &ArchivedHourly, hidden: &HashSet<String>) -> bool {
    !hidden.is_empty() && hidden.contains(&r.mk.to_lowercase())
}

/// Runtime (non-persisted) state for the JSONL auto-export. Defaults on launch
/// so the first enabled tick performs a full reconciliation ("rewrite once");
/// thereafter only new completed-hour records are appended.
#[derive(Default)]
pub struct AutoExportRuntime {
    /// `false` until the once-per-session full reconciliation has written the
    /// complete archive to the current file. Reset (together with `cursors`) on
    /// folder change and after an import so a fresh full rewrite lands.
    pub synced: bool,
    /// Per-source high-water frontier already written to the file. Drives both
    /// the cheap "nothing changed" skip and the incremental append window.
    pub cursors: HashMap<String, ArchiveFrontier>,
    /// The archive's last Claude fold when the file was written: a later one
    /// changed hours behind the cursors, so the file is rewritten whole.
    pub claude_fold: Option<String>,
}

// ── Export wire types (serialize-only) ───────────────────────────────────────

/// One archived bucket as written to an export file: the raw `p` tag is dropped
/// in favor of a resolved `provider` and a computed USD `cost`. `provider` is
/// omitted on JSONL record lines (the line itself carries it) and present on
/// snapshot records (which have no per-line wrapper).
#[derive(Serialize)]
struct ExportRecordRef<'a> {
    d: &'a str,
    h: u8,
    mk: &'a str,
    mn: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    raw_model: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    billed_cost: Option<f64>,
    #[serde(rename = "in")]
    input_tokens: u64,
    out: u64,
    c5: u64,
    c1: u64,
    cr: u64,
    ws: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<&'a str>,
    cost: f64,
}

/// JSONL header (line 1 of the auto-export file).
#[derive(Serialize)]
struct JsonlHeader<'a> {
    format: &'a str,
    format_version: u32,
    exported_at: String,
    app_version: String,
    /// The machine that produced this file: computer name + OS, e.g.
    /// "Zijia's MacBook Pro (macOS)". Each record line also carries its own
    /// `device` (a remote SSH device's lines carry that device's alias).
    device: &'a str,
    /// Stable, frozen slug identifying the producing machine. Survives computer
    /// renames (unlike `device`), so a peer — and this machine itself — can
    /// recognize a file written under a previous file name and avoid merging it
    /// as a duplicate device.
    device_id: &'a str,
}

/// One JSONL record line. `device` is which machine the row came from (this
/// machine for `local:*`, the SSH alias for `device:*`); `provider` is the
/// resolved source tool (claude/codex/cursor, never "all").
#[derive(Serialize)]
struct JsonlLineRef<'a> {
    source_key: &'a str,
    device: &'a str,
    provider: &'a str,
    record: ExportRecordRef<'a>,
}

/// One source's records inside a snapshot document.
#[derive(Serialize)]
struct ExportSourceRef<'a> {
    source_key: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    frontier: Option<&'a str>,
    records: Vec<ExportRecordRef<'a>>,
}

/// The single-document ("snapshot") export file.
#[derive(Serialize)]
struct ExportDocRef<'a> {
    format: &'a str,
    format_version: u32,
    exported_at: String,
    app_version: String,
    /// The machine that produced this file (origin marker).
    device: &'a str,
    /// Stable, frozen slug identifying the producing machine (see JsonlHeader).
    device_id: &'a str,
    sources: Vec<ExportSourceRef<'a>>,
}

// ── Import wire types (deserialize-only, tolerant of old + new shapes) ────────

/// Lenient probe used to detect the JSONL format / version from a single line.
#[derive(Deserialize, Default)]
struct JsonlHeaderProbe {
    #[serde(default)]
    format: String,
    #[serde(default)]
    format_version: u32,
    /// Origin machine label from the header line. Used to recognize a file this
    /// machine wrote under a PREVIOUS file name (after a naming-scheme change) so
    /// it isn't merged back in as a phantom "peer device".
    #[serde(default)]
    device: String,
    /// Stable, frozen origin slug. Primary signal for recognizing our own file
    /// even after a computer rename (the `device` label drifts; this doesn't).
    /// Empty for files written by builds predating the device-id header.
    #[serde(default)]
    device_id: String,
}

/// A record read from either export shape. Accepts both the legacy `p` tag and
/// the new `provider` field (and ignores `cost`), so old and new files import.
#[derive(Deserialize)]
struct ImportRecord {
    d: String,
    #[serde(default)]
    h: u8,
    #[serde(default)]
    mk: String,
    #[serde(default)]
    mn: String,
    #[serde(default)]
    raw_model: Option<String>,
    #[serde(default)]
    billed_cost: Option<f64>,
    #[serde(rename = "in", default)]
    input_tokens: u64,
    #[serde(default)]
    out: u64,
    #[serde(default)]
    c5: u64,
    #[serde(default)]
    c1: u64,
    #[serde(default)]
    cr: u64,
    #[serde(default)]
    ws: u64,
    /// Legacy bucket tag (claude/codex/cursor/all). Present in old exports.
    #[serde(default)]
    p: Option<String>,
    /// New resolved provider (snapshot record-level). Present in new snapshots.
    #[serde(default)]
    provider: Option<String>,
}

impl ImportRecord {
    /// Reconstruct the archive bucket, resolving `p` from (in precedence order):
    /// the legacy `record.p`, the new `record.provider`, the JSONL line-level
    /// provider, then "all" as a last resort. This keeps old files byte-faithful
    /// while letting new files (no `p`) round-trip via their resolved provider.
    fn into_archived(self, line_provider: Option<&str>) -> ArchivedHourly {
        let p = self
            .p
            .or(self.provider)
            .or_else(|| line_provider.map(str::to_string))
            .unwrap_or_else(|| "all".to_string());
        ArchivedHourly {
            d: self.d,
            h: self.h,
            mk: self.mk,
            mn: self.mn,
            raw_model: self.raw_model,
            billed_cost: self.billed_cost.filter(|v| v.is_finite() && *v >= 0.0),
            input_tokens: self.input_tokens,
            out: self.out,
            c5: self.c5,
            c1: self.c1,
            cr: self.cr,
            ws: self.ws,
            p,
        }
    }
}

/// One source's records inside a snapshot document, on import.
#[derive(Deserialize)]
struct ImportSourceBlock {
    source_key: String,
    #[serde(default)]
    records: Vec<ImportRecord>,
}

/// The single-document snapshot, on import.
#[derive(Deserialize)]
struct ImportDoc {
    format: String,
    #[serde(default)]
    format_version: u32,
    #[serde(default)]
    sources: Vec<ImportSourceBlock>,
}

/// One JSONL record line, on import. `device` (if present) is ignored; the
/// line-level `provider` feeds bucket reconstruction when the record lacks `p`.
#[derive(Deserialize)]
struct ImportJsonlLine {
    source_key: String,
    #[serde(default)]
    provider: Option<String>,
    record: ImportRecord,
}

/// `(source_key, reconstructed records)` groups produced by parsing an import
/// payload, ready to feed the shared `import_source` merge loop.
type ImportGroups = Vec<(String, Vec<ArchivedHourly>)>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub path: String,
    pub source_count: usize,
    pub record_count: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub sources: Vec<ImportSourceStats>,
    pub total_seen: usize,
    pub total_new: usize,
    pub total_deduped: usize,
    /// Malformed/oversized lines skipped while parsing a JSONL file (e.g. a torn
    /// final append). Surfaced so a partial import is never silently mistaken
    /// for a complete one.
    pub skipped: usize,
}

/// Validate a source key before any filesystem op (prevents path traversal via
/// the archive's `source_dir` resolver). Only the known local providers and
/// safe device aliases are accepted.
fn is_valid_source_key(key: &str) -> bool {
    match key.split_once(':') {
        Some(("local", "claude"))
        | Some(("local", "codex"))
        | Some(("local", "cursor"))
        | Some(("local", "kimi"))
        | Some(("local", "gemini"))
        | Some(("local", "antigravity")) => true,
        Some(("device", alias)) => {
            !alias.is_empty()
                && alias.len() <= 64
                // Reject the special path components "." / ".." even though the
                // char filter would otherwise allow them (dot is permitted in
                // aliases like "laptop.local"), so source_dir().join(alias)
                // can never resolve to a parent directory.
                && alias != "."
                && alias != ".."
                && alias
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        }
        _ => false,
    }
}

// ── Cost + provider/device derivation (export side) ──────────────────────────

/// USD cost for one bucket, matching the query path's formula
/// (`calculate_cost_for_key * provider_multiplier`). The archive stores the
/// normalized model key plus the original source ID when available. Rounded to
/// micro-dollars to avoid float noise; 0.0 when pricing is unknown.
fn bucket_cost_usd(r: &ArchivedHourly) -> f64 {
    if let Some(cost) = r.billed_cost {
        return cost;
    }
    use crate::usage::pricing::{calculate_cost_for_key, provider_multiplier};
    let raw = calculate_cost_for_key(&r.mk, r.input_tokens, r.out, r.c5, r.c1, r.cr, r.ws)
        * provider_multiplier(r.raw_model.as_deref().unwrap_or(&r.mk));
    (raw * 1_000_000.0).round() / 1_000_000.0
}

/// Build the export view of one record (drops `p`, adds `cost`). `provider` is
/// `Some` for snapshot records (no line wrapper) and `None` for JSONL record
/// lines (the line carries it).
fn export_record<'a>(r: &'a ArchivedHourly, provider: Option<&'a str>) -> ExportRecordRef<'a> {
    ExportRecordRef {
        d: &r.d,
        h: r.h,
        mk: &r.mk,
        mn: &r.mn,
        raw_model: r.raw_model.as_deref(),
        billed_cost: r.billed_cost,
        input_tokens: r.input_tokens,
        out: r.out,
        c5: r.c5,
        c1: r.c1,
        cr: r.cr,
        ws: r.ws,
        provider,
        cost: bucket_cost_usd(r),
    }
}

/// The source tool for a record — always one of "claude" / "codex" / "cursor" /
/// "kimi", never "all". Local rows carry the authoritative integration tag in
/// `p` (and Cursor proxies many model families, so its `p` must win over the
/// model). Aggregated SSH-device rows store `p = "all"`, so for those the tool
/// is recovered from the model family; a third-party/unknown model falls back
/// to "claude".
fn provider_label(record: &ArchivedHourly) -> &str {
    match record.p.as_str() {
        p @ ("claude" | "codex" | "cursor" | "kimi" | "gemini") => p,
        // Rows archived before Antigravity joined the Gemini source.
        "antigravity" => "gemini",
        _ => {
            use crate::models::{detect_model_family, ModelFamily};
            match detect_model_family(record.raw_model.as_deref().unwrap_or(&record.mk)) {
                ModelFamily::OpenAI => "codex",
                ModelFamily::Cursor => "cursor",
                ModelFamily::Moonshot => "kimi",
                ModelFamily::Google => "gemini",
                _ => "claude",
            }
        }
    }
}

/// Resolve the device label for a source: a `device:<alias>` source reports its
/// alias (the remote machine); everything else (`local:*`) reports this machine.
fn source_device(source_key: &str, local_device: &str) -> String {
    match source_key.split_once(':') {
        Some(("device", alias)) => alias.to_string(),
        _ => local_device.to_string(),
    }
}

/// This machine's label: "<computer name> (<OS>)", e.g. "Zijia's MacBook Pro
/// (macOS)". Computed once and cached — the value is stable for the process.
fn device_label() -> &'static str {
    static LABEL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    LABEL
        .get_or_init(|| format!("{} ({})", computer_name(), os_label()))
        .as_str()
}

/// This machine's filename-safe slug, e.g. "Zijia-s-MacBook-Pro-macOS". Used in
/// the per-device file name AND, when a peer reads this file, as the `device:`
/// source alias — so it must satisfy `is_valid_source_key`'s device rules
/// (`[A-Za-z0-9._-]`, ≤64, not "."/".."). Cached for the process.
///
/// FROZEN on first computation (persisted to the device-identity file): a
/// computer rename, home-dir move, or a transient `scutil`/`hostname` lookup
/// failure used to change this value across runs, so the same machine wrote a
/// NEW file name and peers merged its data under a second `device:<slug>` —
/// duplicate device records for one machine. Freezing keeps the local name and
/// the name stored in the sync folder permanently in agreement.
fn device_slug() -> &'static str {
    static SLUG: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SLUG.get_or_init(load_or_create_device_slug).as_str()
}

/// Persisted device identity. Stored in `~/.tokenmonitor/device-identity.json`
/// (alongside the statusline event log) — deliberately OUTSIDE the usage-archive
/// directory so it survives `ArchiveManager::reset()` / "Clear Cache"; re-rolling
/// it would re-introduce the duplicate it prevents.
#[derive(Serialize, Deserialize, Default)]
struct DeviceIdentity {
    /// Frozen, filename-safe device slug. Once written it never changes.
    slug: String,
}

/// Path to the persisted device-identity file, or None if no home dir is known.
/// `TM_DEVICE_IDENTITY_DIR` overrides the directory (keeps tests/CI off the real
/// home dir).
fn device_identity_path() -> Option<std::path::PathBuf> {
    if let Ok(dir) = std::env::var("TM_DEVICE_IDENTITY_DIR") {
        if !dir.is_empty() {
            return Some(std::path::PathBuf::from(dir).join("device-identity.json"));
        }
    }
    dirs::home_dir().map(|h| h.join(".tokenmonitor").join("device-identity.json"))
}

/// Load the frozen device slug, or compute + persist it on first run.
///
/// First-run computation uses the EXACT same algorithm as before, so existing
/// installs keep the slug they already use (no new file name, no migration) — it
/// is merely frozen going forward. Falls back to a freshly computed, unpersisted
/// slug if the identity file can't be read or written.
fn load_or_create_device_slug() -> String {
    let path = device_identity_path();
    if let Some(p) = &path {
        if let Ok(content) = std::fs::read_to_string(p) {
            if let Ok(id) = serde_json::from_str::<DeviceIdentity>(&content) {
                let slug = id.slug.trim().to_string();
                if is_valid_source_key(&format!("device:{slug}")) {
                    return slug;
                }
            }
        }
    }
    let slug = compute_device_slug();
    if let Some(p) = &path {
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match serde_json::to_string(&DeviceIdentity { slug: slug.clone() }) {
            Ok(json) => {
                if let Err(e) = std::fs::write(p, json) {
                    tracing::warn!(error = %e, "Failed to persist device identity");
                }
            }
            Err(e) => tracing::warn!(error = %e, "Failed to serialize device identity"),
        }
    }
    slug
}

/// Compute this machine's filename-safe slug from its name + a stable hash.
fn compute_device_slug() -> String {
    // Human-readable part (capped) + a stable per-machine disambiguator hash.
    // The hash (over the FULL label + home dir) guarantees two machines never
    // share a file name / device alias even if their names truncate to the
    // same 64-char prefix or are identical — which would otherwise reintroduce
    // the cloud-sync conflicted-copy problem. DefaultHasher uses fixed keys, so
    // the value is stable for a given machine across runs.
    let base: String = slugify(device_label()).chars().take(48).collect();
    let base = base.trim_matches('-');
    let seed = format!(
        "{}|{}",
        device_label(),
        dirs::home_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    );
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&seed, &mut hasher);
    let id = std::hash::Hasher::finish(&hasher) as u32;
    if base.is_empty() {
        format!("device-{id:08x}")
    } else {
        format!("{base}-{id:08x}")
    }
}

/// Collapse arbitrary text into a `[A-Za-z0-9._-]` slug (runs of other chars
/// become a single '-', trimmed, capped at 64). Never empty / "." / "..".
fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let mut slug: String = out.trim_matches('-').chars().take(64).collect();
    if slug.is_empty() || slug == "." || slug == ".." {
        slug = "device".to_string();
    }
    slug
}

/// Friendly OS name.
fn os_label() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macOS",
        "windows" => "Windows",
        "linux" => "Linux",
        other => other,
    }
}

/// Best-effort computer name, no extra dependency. macOS uses the user-facing
/// ComputerName; Windows reads COMPUTERNAME; other Unix shells out to `hostname`.
/// Falls back through env vars to "unknown".
fn computer_name() -> String {
    #[cfg(target_os = "windows")]
    if let Ok(n) = std::env::var("COMPUTERNAME") {
        let n = n.trim();
        if !n.is_empty() {
            return n.to_string();
        }
    }

    #[cfg(target_os = "macos")]
    if let Some(n) = run_trimmed("scutil", &["--get", "ComputerName"]) {
        return n;
    }

    #[cfg(unix)]
    if let Some(n) = run_trimmed("hostname", &[]) {
        // Trim a trailing domain (e.g. "host.local" → "host") for readability.
        let short = n.split('.').next().unwrap_or(&n).trim();
        if !short.is_empty() {
            return short.to_string();
        }
    }

    for var in ["HOSTNAME", "COMPUTERNAME", "HOST"] {
        if let Ok(n) = std::env::var(var) {
            let n = n.trim();
            if !n.is_empty() {
                return n.to_string();
            }
        }
    }
    "unknown".to_string()
}

/// Run a command and return its trimmed stdout, or None on any failure.
#[cfg(unix)]
fn run_trimmed(cmd: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(cmd).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

// ── Manual snapshot export (JSON document) ───────────────────────────────────

/// Export every archived source to a single JSON snapshot at `path`.
/// The frontend obtains `path` from a native Save dialog. Returns the written
/// path plus a count summary.
#[tauri::command]
pub async fn export_usage_data(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    hidden_models: Option<Vec<String>>,
) -> Result<ExportResult, String> {
    let hidden = normalize_hidden_models(hidden_models.unwrap_or_default());
    let app_version = app.package_info().version.to_string();
    let _gate = state.compute.lock().await;
    run_export(&state, &path, &hidden, &app_version).await
}

/// Core snapshot routine for the manual Export button. Flushes completed local +
/// SSH-device hours, then writes every archived source to one pretty JSON file.
/// Records whose model is in `hidden` (the UI's hidden-models set) are excluded,
/// so the snapshot reflects what the dashboard currently shows. The caller
/// holds the compute gate.
pub(crate) async fn run_export(
    state: &AppState,
    path: &str,
    hidden: &HashSet<String>,
    app_version: &str,
) -> Result<ExportResult, String> {
    let archive = state
        .parser
        .archive()
        .ok_or_else(|| "Usage archive is not available".to_string())?;

    // Flush completed local + SSH-device hours so the export reflects the latest
    // data. SSH devices are otherwise only archived after a refresh's sample, so
    // a just-synced host could lag without this explicit flush. The sweep first:
    // between samples the file cache may predate what was logged since.
    let horizon = crate::refresh::sweep_before_user_archive(state).await;
    crate::archive_local_usage(state, horizon);
    crate::archive_ssh_device_usage(state).await;

    // Collect owned records first so the borrowed export views can reference them.
    let collected: Vec<(String, Option<String>, Vec<ArchivedHourly>)> = archive
        .list_sources()
        .into_iter()
        .map(|source_key| {
            let frontier = archive.frontier_string(&source_key);
            let records: Vec<ArchivedHourly> = archive
                .read_raw(&source_key)
                .into_iter()
                .filter(|r| !record_hidden(r, hidden))
                .collect();
            (source_key, frontier, records)
        })
        .filter(|(_, _, records)| !records.is_empty())
        .collect();

    let source_count = collected.len();
    let record_count: usize = collected.iter().map(|(_, _, r)| r.len()).sum();

    let sources: Vec<ExportSourceRef> = collected
        .iter()
        .map(|(source_key, frontier, records)| ExportSourceRef {
            source_key,
            frontier: frontier.as_deref(),
            records: records
                .iter()
                .map(|r| export_record(r, Some(provider_label(r))))
                .collect(),
        })
        .collect();

    let doc = ExportDocRef {
        format: EXPORT_FORMAT,
        format_version: EXPORT_FORMAT_VERSION,
        exported_at: chrono::Local::now().to_rfc3339(),
        app_version: app_version.to_string(),
        device: device_label(),
        device_id: device_slug(),
        sources,
    };

    let json = serde_json::to_string_pretty(&doc)
        .map_err(|e| format!("Failed to serialize export: {e}"))?;

    let target = std::path::PathBuf::from(path);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Failed to create export dir: {e}"))?;
    }
    std::fs::write(&target, json.as_bytes()).map_err(|e| format!("Failed to write export: {e}"))?;

    Ok(ExportResult {
        path: path.to_string(),
        source_count,
        record_count,
    })
}

// ── Background JSONL auto-export ─────────────────────────────────────────────

/// How long a pass waits on the auto-export folder: a network share that is
/// unreachable, or an online-only cloud placeholder, may not answer for long.
const FOLDER_IO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Run one auto-export pass if a destination folder is set: merge the peers'
/// files into the archive, then write this machine's own file. Started in the
/// background after a refresh slot's archive, and by the user's own sync
/// actions; a pass never archives, so it exports what the refresh archived.
/// Best-effort: failures are logged and swallowed.
///
/// Returns whether peers' data was merged. The views built before it stay
/// published: the merge is marked as a pending change for the next sample.
///
/// The folder may be a network or cloud-synced share, so its I/O runs on the
/// blocking pool, outside the compute gate, and the pass stops waiting on it
/// after [`FOLDER_IO_TIMEOUT`]. Only the archive work between the read and
/// the write takes the gate, so the caller must not hold it. One pass runs
/// at a time: it holds the runtime throughout, and a pass that finds it held
/// skips.
pub(crate) async fn run_auto_export(app: &AppHandle, state: &AppState) -> bool {
    let app_version = app.package_info().version.to_string();
    auto_export_pass(state, &auto_export_file_name(), &app_version).await
}

/// `run_auto_export` with this machine's file name in the folder and the app
/// version its header carries.
async fn auto_export_pass(state: &AppState, own_file: &str, app_version: &str) -> bool {
    let (enabled, folder, hidden) = {
        let cfg = state.auto_export.read().await;
        (cfg.enabled, cfg.folder.clone(), cfg.hidden_models.clone())
    };
    // A configured FOLDER (not the write toggle) gates sync. Reading peers'
    // files is decoupled from writing our own backup: as long as a folder is set
    // we pull peers in even when "write my file" is off, so peer devices appear
    // without the user having to manually Import. Writing our own file (below)
    // still honors `enabled`.
    let Some(folder) = folder else {
        return false;
    };
    let Some(archive) = state.parser.archive() else {
        return false;
    };
    let Ok(mut rt) = state.auto_export_runtime.clone().try_write_owned() else {
        tracing::debug!("Auto-sync: a pass is already running, skipping this one");
        return false;
    };
    let folder_path = std::path::PathBuf::from(&folder);

    // Devices THIS machine owns besides local:* = ALL its configured SSH hosts,
    // ENABLED OR NOT. The export file is a backup of everything this machine
    // knows, so a host we've synced before is still ours to back up even after
    // it's disabled ("disabled = hidden in the UI", not "dropped from backup").
    // What this intentionally excludes is a file-imported PEER device (present in
    // the archive but never in our SSH config) — that belongs in the peer's own
    // file, not ours.
    let ssh_aliases: HashSet<String> = {
        let hosts = state.ssh_hosts.read().await;
        hosts.iter().map(|h| h.alias.clone()).collect()
    };

    // ── 1. Read every OTHER device's file that changed: folder I/O ──
    // The mtime each peer file had when this archive merged it, in this
    // session or an earlier one: at launch, unchanged files merge nothing.
    let mut peer_mtimes = archive.merged_peers(&folder);
    let scan = {
        let (folder, own_file) = (folder_path.clone(), own_file.to_string());
        let merged_at = peer_mtimes.clone();
        folder_io(state, move || {
            scan_peer_files(&folder, &own_file, &merged_at)
        })
        .await
    };
    let Some(scan) = scan else {
        return false;
    };
    let own_file_present = scan.own_file_present;

    // ── 2. Merge them, and build this machine's file: archive work ──
    let (merged, own_write, claude_fold) = {
        let _gate = state.compute.lock().await;
        // Read before the records: a fold landing meanwhile is seen next pass.
        let claude_fold = archive.last_claude_fold();
        if rt.claude_fold != claude_fold {
            rt.synced = false;
        }
        let merged_before = peer_mtimes.clone();
        let merged = merge_peer_files(&archive, scan, &ssh_aliases, &mut peer_mtimes);
        if peer_mtimes != merged_before {
            archive.save_merged_peers(&folder, &peer_mtimes);
        }
        if merged {
            // Peer data landed in the archive — collapse any duplicate device
            // rows it brought. The next sample drops the views it makes stale.
            crate::cleanup_duplicate_devices(state).await;
            state
                .refresh
                .pending_change
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        // THIS machine's own file (owned sources only) — only when the "sync
        // out / write my backup" toggle is enabled. Reading peers above is
        // unconditional once a folder is set.
        let own_write = enabled.then(|| {
            let owned: Vec<String> = archive
                .list_sources()
                .into_iter()
                .filter(|s| is_own_source(s, &ssh_aliases))
                .collect();
            // This machine's label (computer name + OS). Cached in a OnceLock so
            // the underlying lookup runs at most once per process.
            let local_device = device_label();
            plan_own_file(
                &archive,
                app_version,
                local_device,
                &owned,
                &hidden,
                &rt,
                own_file_present,
            )
        });
        (merged, own_write, claude_fold)
    };

    // ── 3. Write it: folder I/O again ──
    match own_write {
        Some(Ok(OwnFilePlan {
            write,
            cursors,
            records,
        })) => {
            let path = folder_path.join(own_file);
            match folder_io(state, move || write_own_file(&path, &write)).await {
                Some(Ok(())) => {
                    rt.cursors = cursors;
                    rt.claude_fold = claude_fold;
                    rt.synced = true;
                    tracing::debug!(records, "Auto-export wrote this machine's file");
                }
                Some(Err(e)) => {
                    // Rewrite cleanly next time rather than append onto a
                    // possibly-partial file; the cursors stay where they were.
                    rt.synced = false;
                    tracing::warn!(error = %e, folder = folder.as_str(), "Auto-sync write failed");
                }
                // The write may still land: rewrite the whole file next time.
                None => rt.synced = false,
            }
        }
        Some(Err(e)) => {
            tracing::warn!(error = %e, folder = folder.as_str(), "Auto-sync write failed");
        }
        None => {}
    }
    merged
}

/// Trigger one auto-sync pass from the Settings "Sync All" button.
#[tauri::command]
pub async fn sync_remote_devices(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if run_auto_export(&app, &state).await {
        crate::refresh::request_refresh(&state);
    }
    Ok(())
}

/// Run `io` against the auto-export folder on the blocking pool, waiting at
/// most [`FOLDER_IO_TIMEOUT`]. `None` while the folder is still busy with an
/// earlier pass's I/O, or when `io` panicked or overran. One that overran
/// finishes in the background and keeps the folder busy until it does, so
/// the passes meanwhile skip instead of piling up behind it.
async fn folder_io<T: Send + 'static>(
    state: &AppState,
    io: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    use std::sync::atomic::Ordering;
    if state
        .refresh
        .export_folder_busy
        .swap(true, Ordering::SeqCst)
    {
        tracing::debug!("Auto-sync: the folder is still busy with an earlier pass");
        return None;
    }
    // Moved into the task, so the folder stays busy for as long as it runs,
    // and is freed even if the task never starts.
    let busy = FolderBusy(state.refresh.clone());
    let task = tokio::task::spawn_blocking(move || {
        let _busy = busy;
        io()
    });
    match tokio::time::timeout(FOLDER_IO_TIMEOUT, task).await {
        Ok(Ok(value)) => Some(value),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "Auto-sync folder I/O failed");
            None
        }
        Err(_) => {
            tracing::warn!(
                "Auto-sync: no answer from the folder within {FOLDER_IO_TIMEOUT:?}; it finishes in the background"
            );
            None
        }
    }
}

/// Marks the auto-export folder busy until dropped.
struct FolderBusy(std::sync::Arc<crate::refresh::RefreshState>);

impl Drop for FolderBusy {
    fn drop(&mut self) {
        self.0
            .export_folder_busy
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// True if a source belongs to THIS machine (so it's ours to export): the local
/// providers, or a device we sync via SSH. File-imported peer devices (present
/// in the archive but not one of our SSH hosts) are NOT re-exported — otherwise
/// our file would accumulate every peer's data and the files would cross-pollute.
fn is_own_source(source_key: &str, ssh_aliases: &HashSet<String>) -> bool {
    match source_key.split_once(':') {
        Some(("local", _)) => true,
        Some(("device", alias)) => ssh_aliases.contains(alias),
        _ => false,
    }
}

/// Remap a peer file's source into THIS archive.
///
/// Claude/Codex `local:*` becomes `device:<peerSlug>` so that machine's CLI
/// logs sum with ours. Cursor is account-scoped (same cloud usage on every
/// device), so a peer's `local:cursor` merges into our `local:cursor` instead
/// of becoming a second copy. A peer's `device:*` (a machine it syncs) is kept
/// as-is. Returns None for anything unrecognized.
fn remap_peer_source(source_key: &str, peer_slug: &str) -> Option<String> {
    match source_key.split_once(':') {
        Some(("local", "cursor")) => Some(String::from("local:cursor")),
        Some(("local", _)) => Some(format!("device:{peer_slug}")),
        Some(("device", _)) => Some(source_key.to_string()),
        _ => None,
    }
}

/// A peer's export file that changed since it was last merged.
struct PeerFile {
    name: String,
    slug: String,
    mtime: Option<SystemTime>,
    content: String,
}

/// What a read of the sync folder found.
#[derive(Default)]
struct PeerScan {
    /// The folder could be listed; nothing else is set when it could not.
    listed: bool,
    /// This machine's own file is in it.
    own_file_present: bool,
    /// Every peer file in it, by name.
    seen: HashSet<String>,
    /// The peer files changed since their last merge.
    changed: Vec<PeerFile>,
    /// (name, slug) of each file this machine wrote under an older name,
    /// deleted from the folder.
    stale_own: Vec<(String, String)>,
}

/// Read the sync folder for OTHER devices' export files: those whose mtime
/// differs from the one they were last merged at (`merged_at`), and none of
/// ours. A file this machine wrote under an older name is deleted. Only
/// folder I/O: [`merge_peer_files`] merges what this finds.
fn scan_peer_files(
    folder: &Path,
    own_file: &str,
    merged_at: &HashMap<String, Option<SystemTime>>,
) -> PeerScan {
    let read_dir = match std::fs::read_dir(folder) {
        Ok(r) => r,
        Err(_) => return PeerScan::default(),
    };
    let mut scan = PeerScan {
        listed: true,
        ..PeerScan::default()
    };

    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == own_file {
            scan.own_file_present = true;
            continue;
        }
        // Must match our per-device naming and yield a safe device alias.
        let Some(slug) = name
            .strip_prefix(AUTO_EXPORT_FILE_PREFIX)
            .and_then(|s| s.strip_suffix(AUTO_EXPORT_FILE_SUFFIX))
            .map(str::to_string)
        else {
            continue;
        };
        if !is_valid_source_key(&format!("device:{slug}")) {
            continue;
        }
        scan.seen.insert(name.clone());

        // mtime gate: skip a peer file we've already merged at this version. When
        // the filesystem can't report an mtime (None), never gate on it — always
        // re-merge (idempotent dedup makes that safe) so changes aren't missed.
        let mtime = entry.metadata().ok().and_then(|m| m.modified().ok());
        if mtime.is_some() && merged_at.get(&name) == Some(&mtime) {
            continue;
        }

        let content = match std::fs::read_to_string(entry.path()) {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(file = name.as_str(), error = %e, "Auto-export peer read failed");
                continue;
            }
        };

        // Recognize a file THIS machine wrote under a PREVIOUS file name (a
        // computer rename, a transient hostname-lookup failure, or an old naming
        // scheme). Merging it would re-import our own data as a phantom peer
        // device and duplicate it. The frozen `device_id` survives renames and is
        // the reliable signal; fall back to the `device` label for legacy files
        // written before the device_id header existed.
        let header = content
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .and_then(|first| serde_json::from_str::<JsonlHeaderProbe>(first).ok())
            .unwrap_or_default();
        // The label only decides for a legacy file with no id: two machines
        // with the same name have different ids, and must not delete each other.
        let is_own_stale = if header.device_id.is_empty() {
            !header.device.is_empty() && header.device == device_label()
        } else {
            header.device_id == device_slug()
        };
        if is_own_stale {
            // Delete the stale file so peers stop seeing it as a second device,
            // and drop any phantom device:<slug> source a prior build already
            // created from it — unless that slug is a real SSH host we sync (the
            // hashed slug realistically never collides with a user alias, but be
            // safe). This is the cleanup half of the duplicate fix.
            tracing::debug!(file = name.as_str(), "Removing our own stale export file");
            if let Err(e) = std::fs::remove_file(entry.path()) {
                tracing::warn!(
                    file = name.as_str(),
                    error = %e,
                    "Failed to remove stale own export file"
                );
            }
            scan.stale_own.push((name, slug));
            continue;
        }

        scan.changed.push(PeerFile {
            name,
            slug,
            mtime,
            content,
        });
    }
    scan
}

/// Merge what [`scan_peer_files`] found into the archive (idempotent
/// field-wise-max dedup), and drop the phantom device sources this machine's
/// stale files left. `peer_mtimes` holds the mtime each peer file was merged
/// at, by name. Returns true if anything was imported (so the caller can
/// refresh caches + notify the UI). The caller holds the compute gate.
fn merge_peer_files(
    archive: &ArchiveManager,
    scan: PeerScan,
    ssh_aliases: &HashSet<String>,
    peer_mtimes: &mut HashMap<String, Option<SystemTime>>,
) -> bool {
    if !scan.listed {
        return false;
    }
    let now = chrono::Local::now();
    let current_date = now.date_naive();
    let current_hour = now.hour() as u8;
    let mut changed = false;

    for (name, slug) in scan.stale_own {
        // Keep the source when the slug is a real SSH host we sync (the hashed
        // slug realistically never collides with a user alias, but be safe).
        if !ssh_aliases.contains(&slug) {
            archive.remove_source(&format!("device:{slug}"));
            changed = true;
        }
        peer_mtimes.remove(&name);
    }

    for file in scan.changed {
        let (groups, _skipped) = match parse_import_payload(&file.content) {
            Ok(g) => g,
            Err(e) => {
                tracing::warn!(file = file.name.as_str(), error = %e, "Auto-export peer parse failed");
                continue;
            }
        };

        for (source_key, records) in groups {
            let Some(target) = remap_peer_source(&source_key, &file.slug) else {
                continue;
            };
            if !is_valid_source_key(&target) {
                continue;
            }
            if records.is_empty() {
                continue;
            }
            archive.import_source(&target, &records, current_date, current_hour);
            changed = true;
        }

        peer_mtimes.insert(file.name, file.mtime);
    }

    // Forget peers whose files disappeared, so a returning file re-merges.
    peer_mtimes.retain(|k, _| scan.seen.contains(k));

    changed
}

/// What a pass writes to this machine's file.
enum OwnFileWrite {
    /// Replace the whole file with this.
    Rewrite(String),
    /// Append these complete lines (possibly none).
    Append(String),
}

/// What a pass writes to this machine's file, and where each source's
/// cursor stands once it is written.
struct OwnFilePlan {
    write: OwnFileWrite,
    cursors: HashMap<String, ArchiveFrontier>,
    records: usize,
}

/// Plan this machine's file from the archive: a full reconciliation (first
/// run this session, after an import/folder-change, or a missing file), or an
/// append of only the records past each source's cursor. Reads the archive
/// only; [`write_own_file`] does the folder I/O. The caller holds the gate.
fn plan_own_file(
    archive: &ArchiveManager,
    app_version: &str,
    local_device: &str,
    owned: &[String],
    hidden: &HashSet<String>,
    rt: &AutoExportRuntime,
    file_present: bool,
) -> Result<OwnFilePlan, String> {
    // Once-per-session (or post-import / folder-change / hidden-models-change /
    // missing-file) full reconciliation guarantees the file holds everything
    // archived so far, filtered to the currently-visible models.
    if !rt.synced || !file_present {
        return full_export(archive, app_version, local_device, owned, hidden);
    }

    // Incremental: append only completed-hour records past each source's cursor.
    // Iterate OWNED sources only (never re-export a file-imported peer device).
    let mut batch = String::new();
    let mut count = 0usize;
    let mut updates: Vec<(String, ArchiveFrontier)> = Vec::new();
    for source_key in owned {
        let source_key = source_key.as_str();
        let cur = match archive.frontier(source_key) {
            Some(f) => f,
            None => continue, // no completed hours archived yet
        };
        let prior = rt.cursors.get(source_key).copied();
        if prior == Some(cur) {
            continue; // frontier unchanged → nothing new for this source
        }
        let device = source_device(source_key, local_device);
        for record in archive.read_raw(source_key) {
            let Ok(date) = NaiveDate::parse_from_str(&record.d, "%Y-%m-%d") else {
                // A well-formed archive never hits this; a bad date means the
                // record is unaddressable (no (date,hour) key), so log it as a
                // data-integrity signal instead of dropping it silently.
                tracing::warn!(
                    source = source_key,
                    date = record.d.as_str(),
                    "Auto-export skipping archive record with unparseable date"
                );
                continue;
            };
            let is_new = prior.is_none_or(|f| !f.covers(date, record.h));
            if !is_new {
                continue;
            }
            // Skip hidden models so the mirror matches the dashboard. A change to
            // the hidden set resets synced+cursors (see set_auto_export_config),
            // forcing a full export, so previously-appended hidden rows don't
            // linger and un-hidden rows reappear.
            if record_hidden(&record, hidden) {
                continue;
            }
            batch.push_str(&record_line(source_key, &device, &record)?);
            batch.push('\n');
            count += 1;
        }
        updates.push((source_key.to_string(), cur));
    }

    // Advance cursors after a successful (or empty) append. Cursors track each
    // source's completed-hour FRONTIER, not individual record writes, so an
    // empty batch on an advanced frontier (a genuinely empty completed hour) is
    // correct to commit — nothing was lost. Anchoring on the frontier (rather
    // than the max written record) avoids re-emitting/duplicating records when
    // the newest completed hour happens to be empty.
    let mut cursors = rt.cursors.clone();
    cursors.extend(updates);
    // Drop cursors for sources no longer owned (e.g. an SSH host was disabled),
    // keeping the cursor map aligned with what we actually export.
    cursors.retain(|k, _| owned.iter().any(|s| s == k));
    Ok(OwnFilePlan {
        write: OwnFileWrite::Append(batch),
        cursors,
        records: count,
    })
}

/// Write a planned file to `path`. A rewrite is published atomically via a
/// sibling temp file + rename so a crash mid-write never leaves a torn
/// mirror — the previous good file survives until the rename succeeds.
fn write_own_file(path: &Path, write: &OwnFileWrite) -> Result<(), String> {
    match write {
        OwnFileWrite::Append(batch) if batch.is_empty() => Ok(()),
        OwnFileWrite::Append(batch) => append_lines(path, batch),
        OwnFileWrite::Rewrite(content) => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create auto-export dir: {e}"))?;
            }
            let mut tmp = path.as_os_str().to_owned();
            tmp.push(".tmp");
            let tmp = std::path::PathBuf::from(tmp);
            std::fs::write(&tmp, content.as_bytes())
                .map_err(|e| format!("Failed to write auto-export: {e}"))?;
            std::fs::rename(&tmp, path).map_err(|e| format!("Failed to publish auto-export: {e}"))
        }
    }
}

/// Serialize one record as a JSONL line body (no trailing newline). `device` is
/// the originating machine; `provider` is resolved by `provider_label`; the
/// record body drops `p` and carries the computed USD `cost`.
fn record_line(source_key: &str, device: &str, record: &ArchivedHourly) -> Result<String, String> {
    serde_json::to_string(&JsonlLineRef {
        source_key,
        device,
        provider: provider_label(record),
        record: export_record(record, None),
    })
    .map_err(|e| format!("Failed to serialize record: {e}"))
}

/// The entire JSONL file from scratch (header + every archived record), with
/// the per-source cursors it represents.
fn full_export(
    archive: &ArchiveManager,
    app_version: &str,
    local_device: &str,
    owned: &[String],
    hidden: &HashSet<String>,
) -> Result<OwnFilePlan, String> {
    let mut out = String::new();
    let mut count = 0usize;
    let header = JsonlHeader {
        format: EXPORT_FORMAT_JSONL,
        format_version: EXPORT_FORMAT_JSONL_VERSION,
        exported_at: chrono::Local::now().to_rfc3339(),
        app_version: app_version.to_string(),
        device: local_device,
        device_id: device_slug(),
    };
    out.push_str(&serde_json::to_string(&header).map_err(|e| format!("Failed header: {e}"))?);
    out.push('\n');

    let mut cursors = HashMap::new();
    for source_key in owned {
        let source_key = source_key.as_str();
        let records = archive.read_raw(source_key);
        if records.is_empty() {
            continue;
        }
        let device = source_device(source_key, local_device);
        for record in &records {
            // Skip hidden models so the mirror matches the dashboard.
            if record_hidden(record, hidden) {
                continue;
            }
            out.push_str(&record_line(source_key, &device, record)?);
            out.push('\n');
            count += 1;
        }
        if let Some(f) = archive.frontier(source_key) {
            cursors.insert(source_key.to_string(), f);
        }
    }
    Ok(OwnFilePlan {
        write: OwnFileWrite::Rewrite(out),
        cursors,
        records: count,
    })
}

/// Append a batch of complete (newline-terminated) lines, guarding against a
/// torn previous write: if the file doesn't already end in '\n', emit a
/// separating newline first so a partial trailing line becomes its own
/// (import-skippable) line instead of fusing with the first new record.
fn append_lines(path: &Path, batch: &str) -> Result<(), String> {
    // Best-effort: does the file already end in '\n'? Swallow any IO error here
    // (e.g. a concurrent truncation by a cloud-sync daemon between stat and
    // seek) and just skip the separator rather than failing the whole append —
    // a torn tail is recovered by the launch-time full rewrite and tolerated by
    // the importer. Only a genuine write failure below should abort the tick.
    let needs_sep = last_byte(path).is_some_and(|b| b != b'\n');
    let mut out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("Failed to open auto-export for append: {e}"))?;
    if needs_sep {
        out.write_all(b"\n")
            .map_err(|e| format!("Failed to append separator: {e}"))?;
    }
    out.write_all(batch.as_bytes())
        .map_err(|e| format!("Failed to append auto-export: {e}"))?;
    Ok(())
}

/// Last byte of `path`, or None if the file is empty, missing, or unreadable.
/// Intentionally infallible (errors → None) so a concurrent truncation can't
/// turn the trailing-newline probe into a hard append failure.
fn last_byte(path: &Path) -> Option<u8> {
    let mut f = std::fs::File::open(path).ok()?;
    if f.metadata().ok()?.len() == 0 {
        return None;
    }
    f.seek(SeekFrom::End(-1)).ok()?;
    let mut b = [0u8; 1];
    f.read_exact(&mut b).ok()?;
    Some(b[0])
}

// ── Import (reads both the JSON snapshot and JSONL log formats) ──────────────

/// Import a previously exported document, merging each source into the archive
/// with idempotent dedup. Reads BOTH the single-document JSON snapshot and the
/// line-delimited JSONL auto-export log (including their pre-`provider`/`cost`
/// predecessors). The caller (frontend) reads the file contents with the native
/// file picker and passes the text here.
#[tauri::command]
pub async fn import_usage_data(
    app: AppHandle,
    state: State<'_, AppState>,
    json: String,
    file_name: Option<String>,
) -> Result<ImportResult, String> {
    let app_version = app.package_info().version.to_string();
    import_payload(
        &state,
        &json,
        file_name.as_deref(),
        &auto_export_file_name(),
        &app_version,
    )
    .await
}

/// `import_usage_data` with this machine's file name in the auto-export
/// folder and the app version its header carries.
async fn import_payload(
    state: &AppState,
    json: &str,
    file_name: Option<&str>,
    own_file: &str,
    app_version: &str,
) -> Result<ImportResult, String> {
    let archive = state
        .parser
        .archive()
        .ok_or_else(|| "Usage archive is not available".to_string())?;
    let gate = state.compute.lock().await;

    let (sources, skipped) = parse_import_payload(json)?;

    // Decide whether this file is THIS machine's own backup (restore verbatim) or
    // another machine's export. For a peer file, remap its `local:*` blocks to a
    // `device:<slug>` source — exactly like the auto-sync peer merge — so the
    // other machine's usage is attributed to that device instead of being summed
    // into THIS machine's local total. Unknown origin (legacy / header-less file)
    // → verbatim, preserving the original restore behavior.
    let (origin_id, origin_dev) = detect_import_origin(json);
    // The auto-export FILE NAME encodes the writer's frozen device slug
    // (`slugify(label)` + hash). Auto-sync's peer merge keys off THAT slug, so a
    // manual import must use it too: an old-format file (no `device_id` header)
    // would otherwise fall back to `slugify(label)` WITHOUT the hash and land
    // under a SECOND `device:<slug>` for the same machine — the duplicate device.
    let file_slug = file_name.and_then(peer_slug_from_export_filename);
    // The frozen id decides, then the slug in the file name; the label only
    // for a legacy file with neither. Two machines with the same name have
    // different ids, and one's export is not the other's backup.
    let is_own = if !origin_id.is_empty() {
        origin_id == device_slug()
    } else if let Some(slug) = file_slug.as_deref() {
        slug == device_slug()
    } else {
        !origin_dev.is_empty() && origin_dev == device_label()
    };
    let peer_slug: Option<String> = if is_own {
        None
    } else if let Some(slug) = file_slug {
        // Filename slug wins — exactly what auto-sync would attribute this file to.
        Some(slug)
    } else if !origin_id.is_empty() {
        is_valid_source_key(&format!("device:{origin_id}")).then(|| origin_id.clone())
    } else if !origin_dev.is_empty() {
        let raw = slugify(&origin_dev);
        is_valid_source_key(&format!("device:{raw}")).then_some(raw)
    } else {
        None
    };

    // Flush local completed hours first so advancing a frontier on import never
    // hides un-archived live data (see ECL DEC-004). The sweep before it: between
    // samples the file cache may predate what was logged since, and the frontier
    // would then hide that for good.
    let horizon = crate::refresh::sweep_before_user_archive(state).await;
    crate::archive_local_usage(state, horizon);

    let now = chrono::Local::now();
    let current_date = now.date_naive();
    let current_hour = now.hour() as u8;

    let mut result = ImportResult {
        sources: Vec::new(),
        total_seen: 0,
        total_new: 0,
        total_deduped: 0,
        skipped,
    };

    for (source_key, records) in &sources {
        // Verbatim for our own backup; remap local:* → device:<peerSlug> for a
        // peer file (device:* peers pass through unchanged).
        let target_key = match &peer_slug {
            Some(slug) => match remap_peer_source(source_key, slug) {
                Some(t) => t,
                None => continue, // unrecognized source key in a peer file
            },
            None => source_key.clone(),
        };
        if !is_valid_source_key(&target_key) {
            tracing::warn!(
                source = target_key.as_str(),
                "Skipping import block with invalid source key"
            );
            continue;
        }
        let stats = archive.import_source(&target_key, records, current_date, current_hour);
        result.total_seen += stats.seen;
        result.total_new += stats.new_buckets;
        result.total_deduped += stats.deduped;
        result.sources.push(stats);
    }

    // Purge duplicate device sources the merge may have surfaced (defense in
    // depth; the filename-slug remap above already keeps a peer under one alias).
    crate::cleanup_duplicate_devices(state).await;
    // The pass below takes the gate itself, only for its archive work, while
    // it holds the runtime: holding the gate across the reset could deadlock.
    drop(gate);

    // Imports can field-wise-max-bump OLD, already-exported buckets that sit
    // behind the auto-export cursor, so the incremental path would miss them.
    // Force a full reconciliation AND run it now (not just on the next tick),
    // so the mirror reflects the merge immediately regardless of the refresh
    // cadence — including when refresh is Off. This reset is the LAST state
    // mutation before the export, so the export observes the merged archive.
    {
        let mut rt = state.auto_export_runtime.write().await;
        rt.synced = false;
        rt.cursors.clear();
    }
    auto_export_pass(state, own_file, app_version).await;

    // The archive changed where the sweep cannot see it. The refresh this
    // requests drops the views built before the import and publishes it; until
    // then the published views stay.
    state
        .refresh
        .pending_change
        .store(true, std::sync::atomic::Ordering::SeqCst);
    crate::refresh::request_refresh(state);

    Ok(result)
}

/// Best-effort origin `(device_id, device_label)` of an import payload, read
/// from the snapshot document's top-level fields or the JSONL header line.
/// Returns empty strings for a legacy / header-less file. Used to decide whether
/// an imported file is THIS machine's own backup (restore verbatim) or another
/// machine's export (remap its `local:*` to a `device:*` source).
fn detect_import_origin(input: &str) -> (String, String) {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    // Snapshot: a single JSON object carrying top-level device/device_id.
    if let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(input) {
        let id = map.get("device_id").and_then(|v| v.as_str()).unwrap_or("");
        let dev = map.get("device").and_then(|v| v.as_str()).unwrap_or("");
        if !id.is_empty() || !dev.is_empty() {
            return (id.to_string(), dev.to_string());
        }
    }
    // JSONL: header on the first non-empty line.
    if let Some(first) = input.lines().map(str::trim).find(|l| !l.is_empty()) {
        if let Ok(h) = serde_json::from_str::<JsonlHeaderProbe>(first) {
            return (h.device_id, h.device);
        }
    }
    (String::new(), String::new())
}

/// The peer device alias encoded in an auto-export FILE NAME
/// (`TokenMonitor-Usage-<slug>.jsonl` → `<slug>`), or None if the name doesn't
/// follow that convention or yields an invalid alias. Accepts a full path and
/// uses its basename. This is the SAME slug auto-sync's `merge_peer_files` keys
/// off, so importing a `TokenMonitor-Usage-*.jsonl` by hand attributes it to the
/// exact same `device:<slug>` source — never a divergent second device.
fn peer_slug_from_export_filename(name: &str) -> Option<String> {
    let base = std::path::Path::new(name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(name);
    let slug = base
        .strip_prefix(AUTO_EXPORT_FILE_PREFIX)?
        .strip_suffix(AUTO_EXPORT_FILE_SUFFIX)?;
    is_valid_source_key(&format!("device:{slug}")).then(|| slug.to_string())
}

/// Parse an import payload in either supported shape into `(source_key, records)`
/// groups plus the number of malformed JSONL lines skipped.
fn parse_import_payload(input: &str) -> Result<(ImportGroups, usize), String> {
    // Strip a leading UTF-8 BOM (also fixes the pre-existing snapshot BOM case).
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);

    let Some(first) = input.lines().map(str::trim).find(|l| !l.is_empty()) else {
        // Empty / whitespace-only — nothing to import. The frontend renders a
        // zero-record result as "No usage records found in that file".
        return Ok((Vec::new(), 0));
    };

    // Detect the JSONL log from its first line: either the header object or, if
    // the header is missing/torn, a bare {source_key, record} line.
    let is_jsonl = serde_json::from_str::<JsonlHeaderProbe>(first)
        .map(|p| p.format == EXPORT_FORMAT_JSONL)
        .unwrap_or(false)
        || serde_json::from_str::<ImportJsonlLine>(first).is_ok();
    if is_jsonl {
        return parse_jsonl_payload(input);
    }

    // Otherwise the single-document JSON snapshot.
    let doc: ImportDoc =
        serde_json::from_str(input).map_err(|e| format!("Not a valid TokenMonitor export: {e}"))?;
    if doc.format != EXPORT_FORMAT {
        return Err(format!(
            "Unrecognized file format '{}' (expected '{EXPORT_FORMAT}')",
            doc.format
        ));
    }
    if doc.format_version > EXPORT_FORMAT_VERSION {
        return Err(format!(
            "This file was created by a newer TokenMonitor (format {} > {EXPORT_FORMAT_VERSION}). Please update.",
            doc.format_version
        ));
    }
    let groups = doc
        .sources
        .into_iter()
        .map(|block| {
            let records = block
                .records
                .into_iter()
                .map(|r| r.into_archived(None))
                .collect();
            (block.source_key, records)
        })
        .collect();
    Ok((groups, 0))
}

/// Parse the line-delimited JSONL log into `(source_key, records)` groups. Blank
/// lines and the header line are skipped; a line that fails to parse (e.g. a
/// torn final append, or an oversized line) is skipped and counted rather than
/// aborting the whole import.
fn parse_jsonl_payload(input: &str) -> Result<(ImportGroups, usize), String> {
    let mut by_source: HashMap<String, Vec<ArchivedHourly>> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut skipped = 0usize;

    for raw in input.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.len() > MAX_JSONL_LINE_BYTES {
            tracing::warn!(bytes = line.len(), "Skipping oversized JSONL import line");
            skipped += 1;
            continue;
        }
        // Try the record shape FIRST. A record line ({source_key, record}) is
        // unambiguous, and trying it first means a record that happens to carry
        // a stray top-level "format" field can never be mistaken for a header
        // and silently dropped. A real header lacks source_key/record, so it
        // falls through to the header branch below.
        match serde_json::from_str::<ImportJsonlLine>(line) {
            Ok(line) => {
                let ImportJsonlLine {
                    source_key,
                    provider,
                    record,
                } = line;
                let archived = record.into_archived(provider.as_deref());
                if !by_source.contains_key(&source_key) {
                    order.push(source_key.clone());
                }
                by_source.entry(source_key).or_default().push(archived);
                continue;
            }
            Err(record_err) => {
                // Not a record: a header line (skip after a version check) or
                // genuinely corrupt (skip + count).
                if let Ok(probe) = serde_json::from_str::<JsonlHeaderProbe>(line) {
                    if probe.format == EXPORT_FORMAT_JSONL {
                        if probe.format_version > EXPORT_FORMAT_JSONL_VERSION {
                            return Err(format!(
                                "This file was created by a newer TokenMonitor (format {} > {EXPORT_FORMAT_JSONL_VERSION}). Please update.",
                                probe.format_version
                            ));
                        }
                        continue;
                    }
                }
                // Tolerate a corrupt/partial line instead of failing the import.
                tracing::warn!(error = %record_err, "Skipping malformed JSONL import line");
                skipped += 1;
            }
        }
    }

    let groups = order
        .into_iter()
        .map(|k| {
            let records = by_source.remove(&k).unwrap_or_default();
            (k, records)
        })
        .collect();
    Ok((groups, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_record(provider: &str, date: &str, hour: u8) -> ArchivedHourly {
        ArchivedHourly {
            d: date.to_string(),
            h: hour,
            mk: "sonnet-4-6".to_string(),
            mn: "Sonnet 4.6".to_string(),
            billed_cost: None,
            raw_model: None,
            input_tokens: 100,
            out: 200,
            c5: 0,
            c1: 0,
            cr: 0,
            ws: 0,
            p: provider.to_string(),
        }
    }

    fn jsonl_line(source: &str, rec: &ArchivedHourly) -> String {
        record_line(source, "Test-Machine (macOS)", rec).unwrap()
    }

    #[test]
    fn validates_known_source_keys() {
        assert!(is_valid_source_key("local:claude"));
        assert!(is_valid_source_key("local:codex"));
        assert!(is_valid_source_key("local:cursor"));
        assert!(is_valid_source_key("local:kimi"));
        assert!(is_valid_source_key("local:antigravity"));
        assert!(is_valid_source_key("device:my-server"));
        assert!(is_valid_source_key("device:laptop_2.local"));
    }

    #[test]
    fn rejects_unsafe_source_keys() {
        assert!(!is_valid_source_key("local:unknown"));
        assert!(!is_valid_source_key("local:../../etc"));
        assert!(!is_valid_source_key("device:../escape"));
        assert!(!is_valid_source_key("device:a/b"));
        assert!(!is_valid_source_key("device:a\\b"));
        assert!(!is_valid_source_key("device:.."));
        assert!(!is_valid_source_key("device:."));
        assert!(!is_valid_source_key("device:"));
        assert!(!is_valid_source_key("other:x"));
        assert!(!is_valid_source_key("garbage"));
    }

    #[test]
    fn peer_slug_from_export_filename_matches_auto_sync_aliasing() {
        // A conforming auto-export name yields its embedded slug — the SAME slug
        // merge_peer_files derives from the file name, so manual import and
        // auto-sync attribute the file to one device, not two.
        assert_eq!(
            peer_slug_from_export_filename(
                "TokenMonitor-Usage-thomas-Linux-Desktop-Linux-3033b0e0.jsonl"
            )
            .as_deref(),
            Some("thomas-Linux-Desktop-Linux-3033b0e0")
        );
        // A full path works too — basename is used.
        assert_eq!(
            peer_slug_from_export_filename(
                "C:/Users/x/OneDrive/TokenMonitor/TokenMonitor-Usage-srv-a.jsonl"
            )
            .as_deref(),
            Some("srv-a")
        );
        // Non-conforming names / unsafe slugs → None (fall back to header logic).
        assert_eq!(peer_slug_from_export_filename("backup.json"), None);
        assert_eq!(
            peer_slug_from_export_filename("TokenMonitor-Usage-.jsonl"),
            None
        );
        assert_eq!(
            peer_slug_from_export_filename("TokenMonitor-Usage-..jsonl"),
            None
        );
    }

    #[test]
    fn export_line_drops_p_and_adds_cost_and_provider() {
        let rec = sample_record("claude", "2026-06-15", 10);
        let line = record_line("local:claude", "Zijia's MacBook Pro (macOS)", &rec).unwrap();
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["source_key"], "local:claude");
        assert_eq!(v["device"], "Zijia's MacBook Pro (macOS)");
        assert_eq!(v["provider"], "claude");
        assert_eq!(v["record"]["d"], "2026-06-15");
        // p is gone; cost is present (a number, ≥ 0 even when pricing is absent).
        assert!(
            v["record"]["p"].is_null(),
            "record.p must not be serialized"
        );
        assert!(
            v["record"]["cost"].is_number(),
            "record.cost must be present"
        );
        assert!(
            v["record"].get("provider").is_none(),
            "JSONL line carries provider, not the record"
        );
    }

    #[test]
    fn raw_model_round_trips_through_jsonl() {
        let mut rec = sample_record("claude", "2026-06-15", 10);
        rec.raw_model = Some("claude-sonnet-4-6-20260301".to_string());
        rec.billed_cost = Some(1.23);
        let line = jsonl_line("local:claude", &rec);

        let value: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["record"]["raw_model"], "claude-sonnet-4-6-20260301");

        let (groups, skipped) = parse_import_payload(&line).unwrap();
        assert_eq!(skipped, 0);
        assert_eq!(groups[0].1[0].billed_cost, Some(1.23));
        assert_eq!(bucket_cost_usd(&groups[0].1[0]), 1.23);
        assert_eq!(
            groups[0].1[0].raw_model.as_deref(),
            Some("claude-sonnet-4-6-20260301")
        );
    }

    #[test]
    fn device_all_record_resolves_real_provider_never_all() {
        // SSH-device rows are archived with p="all"; the export must surface a
        // concrete provider derived from the model, never "all".
        let mut rec = sample_record("all", "2026-06-15", 10);
        rec.mk = "gpt-5".to_string();
        rec.mn = "GPT-5".to_string();
        let v: serde_json::Value =
            serde_json::from_str(&record_line("device:my-laptop", "my-laptop", &rec).unwrap())
                .unwrap();
        assert_eq!(v["provider"], "codex");
        assert!(v["record"]["p"].is_null());

        rec.mk = "claude-sonnet-4-6".to_string();
        let v2: serde_json::Value =
            serde_json::from_str(&record_line("device:my-laptop", "my-laptop", &rec).unwrap())
                .unwrap();
        assert_eq!(v2["provider"], "claude");
    }

    #[test]
    fn cursor_provider_wins_over_proxied_model_family() {
        // Cursor proxies gpt/claude/etc.; a local:cursor row must stay "cursor"
        // even when its model looks like another vendor.
        let mut rec = sample_record("cursor", "2026-06-15", 10);
        rec.mk = "gpt-4o".to_string();
        let v: serde_json::Value =
            serde_json::from_str(&record_line("local:cursor", "Mac (macOS)", &rec).unwrap())
                .unwrap();
        assert_eq!(v["provider"], "cursor");
    }

    #[test]
    fn normalize_hidden_models_lowercases_dedups_and_drops_empty() {
        let h = normalize_hidden_models(vec![
            " Haiku ".to_string(),
            "haiku".to_string(),
            "".to_string(),
            "GPT-5".to_string(),
        ]);
        assert_eq!(h.len(), 2);
        assert!(h.contains("haiku"));
        assert!(h.contains("gpt-5"));
    }

    #[test]
    fn record_hidden_matches_lowercased_model_key() {
        let hidden = normalize_hidden_models(vec!["Sonnet-4-6".to_string()]);
        let rec = sample_record("claude", "2026-06-15", 10); // mk = "sonnet-4-6"
        assert!(record_hidden(&rec, &hidden), "matches case-insensitively");

        let mut other = sample_record("claude", "2026-06-15", 10);
        other.mk = "opus-4-6".to_string();
        assert!(
            !record_hidden(&other, &hidden),
            "a visible model is not hidden"
        );

        // An empty hidden set never hides anything.
        assert!(!record_hidden(&rec, &normalize_hidden_models(vec![])));
    }

    #[test]
    fn detect_import_origin_reads_jsonl_and_snapshot_headers() {
        // JSONL header carries device_id + device.
        let jsonl = r#"{"format":"tokenmonitor-usage-export-jsonl","format_version":1,"device":"Peer (macOS)","device_id":"peer-abcd1234"}
{"source_key":"local:claude","device":"Peer (macOS)","provider":"claude","record":{"d":"2026-06-15","h":10,"mk":"x","mn":"X","in":1,"out":1,"c5":0,"c1":0,"cr":0,"ws":0,"cost":0.0}}"#;
        let (id, dev) = detect_import_origin(jsonl);
        assert_eq!(id, "peer-abcd1234");
        assert_eq!(dev, "Peer (macOS)");

        // Snapshot doc carries top-level device + device_id.
        let snap = r#"{"format":"tokenmonitor-usage-export","format_version":1,"device":"Snap (Linux)","device_id":"snap-9999","sources":[]}"#;
        let (id, dev) = detect_import_origin(snap);
        assert_eq!(id, "snap-9999");
        assert_eq!(dev, "Snap (Linux)");

        // Header-less / empty → unknown origin (import stays verbatim).
        assert_eq!(
            detect_import_origin("   \n"),
            (String::new(), String::new())
        );
    }

    #[test]
    fn own_source_excludes_foreign_peer_devices() {
        let ssh: HashSet<String> = ["DukeServer".to_string()].into_iter().collect();
        assert!(is_own_source("local:claude", &ssh));
        assert!(is_own_source("local:codex", &ssh));
        assert!(is_own_source("local:cursor", &ssh));
        assert!(is_own_source("device:DukeServer", &ssh)); // a device WE sync via SSH
        assert!(!is_own_source("device:PeerMac", &ssh)); // file-imported peer → not re-exported
        assert!(!is_own_source("garbage", &ssh));
    }

    #[test]
    fn peer_source_remaps_local_to_device() {
        // Claude/Codex local:* becomes device:<peerSlug>; Cursor stays local
        // (account-scoped); a device the peer syncs stays as-is; anything else
        // is dropped.
        assert_eq!(
            remap_peer_source("local:claude", "PeerMac").as_deref(),
            Some("device:PeerMac")
        );
        assert_eq!(
            remap_peer_source("local:codex", "PeerMac").as_deref(),
            Some("device:PeerMac")
        );
        assert_eq!(
            remap_peer_source("local:cursor", "PeerMac").as_deref(),
            Some("local:cursor")
        );
        assert_eq!(
            remap_peer_source("device:DukeServer", "PeerMac").as_deref(),
            Some("device:DukeServer")
        );
        assert_eq!(remap_peer_source("weird", "PeerMac"), None);
    }

    #[test]
    fn slugify_produces_valid_source_alias() {
        let slug = slugify("Zijia's MacBook Pro (macOS)");
        assert_eq!(slug, "Zijia-s-MacBook-Pro-macOS");
        // The slug must be usable as a device:<alias> source key (peers remap to it).
        assert!(is_valid_source_key(&format!("device:{slug}")));
        // Degenerate inputs never yield an empty / path-traversal slug.
        assert_eq!(slugify(""), "device");
        assert_eq!(slugify("///"), "device");
        assert_eq!(slugify(".."), "device");
        assert!(is_valid_source_key(&format!(
            "device:{}",
            slugify("a/b\\c:d")
        )));
    }

    #[test]
    fn source_device_resolves_alias_vs_local() {
        let local = "ThisMac (macOS)";
        assert_eq!(source_device("device:my-laptop", local), "my-laptop");
        assert_eq!(source_device("device:laptop.local", local), "laptop.local");
        assert_eq!(source_device("local:claude", local), local);
        assert_eq!(source_device("local:codex", local), local);
        assert_eq!(source_device("local:cursor", local), local);
    }

    #[test]
    fn parses_new_snapshot_with_provider_no_p() {
        let snapshot = r#"{
            "format":"tokenmonitor-usage-export","format_version":1,
            "device":"Mac (macOS)",
            "sources":[{"source_key":"local:claude","records":[
              {"d":"2026-06-15","h":10,"mk":"opus-4-6","mn":"Opus 4.6","in":1,"out":2,"c5":0,"c1":0,"cr":0,"ws":0,"provider":"claude","cost":1.23}
            ]}]
        }"#;
        let (groups, skipped) = parse_import_payload(snapshot).unwrap();
        assert_eq!(skipped, 0);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, "local:claude");
        assert_eq!(groups[0].1.len(), 1);
        // provider reconstructed into the bucket p (cost ignored).
        assert_eq!(groups[0].1[0].p, "claude");
    }

    #[test]
    fn parses_legacy_snapshot_with_p() {
        // Old snapshot: records carry `p`, no `provider`/`cost`. Must still import
        // with p preserved byte-faithfully.
        let legacy = r#"{
            "format":"tokenmonitor-usage-export","format_version":1,
            "sources":[{"source_key":"device:srv","records":[
              {"d":"2026-06-15","h":10,"mk":"opus-4-6","mn":"Opus 4.6","in":1,"out":2,"c5":0,"c1":0,"cr":0,"ws":0,"p":"all"}
            ]}]
        }"#;
        let (groups, _) = parse_import_payload(legacy).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].1[0].p, "all");
    }

    #[test]
    fn rejects_unknown_snapshot_format() {
        let json = r#"{"format":"something-else","format_version":1,"sources":[]}"#;
        assert!(parse_import_payload(json).is_err());
    }

    #[test]
    fn import_reconstructs_provider_from_jsonl_line() {
        // New JSONL: record has no p; the bucket p is rebuilt from the line-level
        // provider (here derived from the gpt model → codex). The archive layer
        // re-tags device:* rows to "all" on import (see import_source).
        let mut rec = sample_record("all", "2026-06-15", 10);
        rec.mk = "gpt-5".to_string();
        let body = format!("{}\n", record_line("device:srv", "srv", &rec).unwrap());
        let (groups, skipped) = parse_import_payload(&body).unwrap();
        assert_eq!(skipped, 0);
        assert_eq!(groups[0].0, "device:srv");
        assert_eq!(groups[0].1[0].p, "codex");
    }

    #[test]
    fn parses_jsonl_with_header() {
        let header = r#"{"format":"tokenmonitor-usage-export-jsonl","format_version":1,"device":"Mac (macOS)"}"#;
        let r1 = sample_record("claude", "2026-06-15", 10);
        let r2 = sample_record("codex", "2026-06-15", 11);
        let body = format!(
            "{header}\n{}\n{}\n",
            jsonl_line("local:claude", &r1),
            jsonl_line("local:codex", &r2)
        );
        let (groups, skipped) = parse_import_payload(&body).unwrap();
        assert_eq!(skipped, 0);
        assert_eq!(groups.len(), 2);
        let total: usize = groups.iter().map(|(_, r)| r.len()).sum();
        assert_eq!(total, 2);
    }

    #[test]
    fn parses_headerless_jsonl() {
        let r1 = sample_record("claude", "2026-06-15", 10);
        let body = format!("{}\n", jsonl_line("local:claude", &r1));
        let (groups, skipped) = parse_import_payload(&body).unwrap();
        assert_eq!(skipped, 0);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].1.len(), 1);
    }

    #[test]
    fn tolerates_corrupt_trailing_line_in_jsonl() {
        let header = r#"{"format":"tokenmonitor-usage-export-jsonl","format_version":1}"#;
        let good = jsonl_line("local:claude", &sample_record("claude", "2026-06-15", 10));
        // A torn final append: valid prefix, no closing brace.
        let torn = r#"{"source_key":"local:claude","record":{"d":"2026-06-15","h":11"#;
        let body = format!("{header}\n{good}\n{torn}");
        let (groups, skipped) = parse_import_payload(&body).unwrap();
        assert_eq!(skipped, 1, "the torn line should be skipped and counted");
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].1.len(), 1, "the good record still imports");
    }

    #[test]
    fn empty_input_yields_empty_result() {
        let (groups, skipped) = parse_import_payload("   \n  \n").unwrap();
        assert!(groups.is_empty());
        assert_eq!(skipped, 0);
    }

    #[test]
    fn strips_leading_bom_before_parsing() {
        let r1 = sample_record("claude", "2026-06-15", 10);
        let body = format!("\u{feff}{}\n", jsonl_line("local:claude", &r1));
        let (groups, skipped) = parse_import_payload(&body).unwrap();
        assert_eq!(skipped, 0);
        assert_eq!(groups.len(), 1);
    }

    #[test]
    fn oversized_jsonl_line_is_skipped() {
        let header = r#"{"format":"tokenmonitor-usage-export-jsonl","format_version":1}"#;
        let huge = format!(
            r#"{{"source_key":"local:claude","record":"{}"}}"#,
            "x".repeat(MAX_JSONL_LINE_BYTES + 10)
        );
        let body = format!("{header}\n{huge}");
        let (groups, skipped) = parse_import_payload(&body).unwrap();
        assert_eq!(skipped, 1);
        assert!(groups.is_empty());
    }

    #[test]
    fn rejects_newer_jsonl_version() {
        let header = r#"{"format":"tokenmonitor-usage-export-jsonl","format_version":999}"#;
        // Headerless detection fails (it's a header), so it's treated as JSONL and
        // the version guard fires.
        let body = format!("{header}\n");
        assert!(parse_import_payload(&body).is_err());
    }

    #[test]
    fn record_line_with_stray_format_field_is_not_dropped_as_header() {
        // A record line that happens to carry a top-level `format` matching the
        // JSONL tag must still be imported (record shape is tried first).
        let header = r#"{"format":"tokenmonitor-usage-export-jsonl","format_version":1}"#;
        let rec = r#"{"format":"tokenmonitor-usage-export-jsonl","source_key":"local:claude","record":{"d":"2026-06-15","h":10,"mk":"opus-4-6","mn":"Opus 4.6","in":100,"out":200,"c5":0,"c1":0,"cr":0,"ws":0}}"#;
        let body = format!("{header}\n{rec}\n");
        let (groups, skipped) = parse_import_payload(&body).unwrap();
        assert_eq!(skipped, 0);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].1.len(), 1);
    }

    #[test]
    fn jsonl_preserves_invalid_source_key_for_caller_to_reject() {
        // parse_* does not validate source keys — the shared import loop does via
        // is_valid_source_key. Confirm a hostile key survives parsing unchanged.
        let r = sample_record("claude", "2026-06-15", 10);
        let body = format!("{}\n", jsonl_line("device:../escape", &r));
        let (groups, _) = parse_import_payload(&body).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, "device:../escape");
        assert!(!is_valid_source_key(&groups[0].0));
    }

    /// Usage access on, logs and archive under `dir`, listings frozen as the
    /// refresh loop runs. Only the fixture's Claude logs are archived: this
    /// machine's own Cursor and Kimi logs count as scanned this hour.
    fn archive_state(dir: &Path) -> AppState {
        let mut st = AppState::new();
        st.usage_access_enabled
            .store(true, std::sync::atomic::Ordering::SeqCst);
        std::fs::create_dir_all(dir.join("claude")).unwrap();
        st.parser = std::sync::Arc::new(crate::usage::parser::UsageParser::with_dirs(
            dir.join("claude"),
            dir.join("codex"),
        ));
        st.parser.set_listings_frozen(true);
        let archive = ArchiveManager::new(dir);
        let now = chrono::Local::now();
        for provider in ["codex", "cursor", "kimi", "gemini"] {
            let at = crate::archive_horizon(provider, now);
            let source = format!("local:{provider}");
            archive.should_scan(&source, at.date_naive(), at.hour() as u8, 0);
        }
        st.parser.set_archive(archive);
        st
    }

    fn own_file() -> String {
        format!("{AUTO_EXPORT_FILE_PREFIX}this-box{AUTO_EXPORT_FILE_SUFFIX}")
    }

    /// Two days ago at `hour`: long completed.
    fn completed_hour(hour: u32) -> chrono::DateTime<chrono::Local> {
        (chrono::Local::now() - chrono::Duration::days(2))
            .date_naive()
            .and_hms_opt(hour, 0, 0)
            .unwrap()
            .and_local_timezone(chrono::Local)
            .unwrap()
    }

    fn append_claude_line(dir: &Path, at: chrono::DateTime<chrono::Local>) {
        let line = format!(
            r#"{{"type":"assistant","timestamp":"{}","message":{{"model":"claude-sonnet-4-6-20260301","usage":{{"input_tokens":1000,"output_tokens":500}},"stop_reason":"end_turn"}}}}"#,
            at.to_rfc3339()
        );
        std::fs::File::options()
            .create(true)
            .append(true)
            .open(dir.join("claude").join("session.jsonl"))
            .unwrap()
            .write_all(format!("{line}\n").as_bytes())
            .unwrap();
    }

    /// Log a completed hour and build the file cache from it, as a query
    /// between samples does; then log the next completed hour, which only a
    /// sweep sees. Returns their date.
    fn log_behind_the_file_cache(st: &AppState, dir: &Path) -> String {
        append_claude_line(dir, completed_hour(10));
        let day = completed_hour(10).date_naive();
        st.parser
            .get_daily("claude", &day.format("%Y%m%d").to_string());
        append_claude_line(dir, completed_hour(11));
        day.format("%Y-%m-%d").to_string()
    }

    fn archived_hours(st: &AppState, source: &str) -> Vec<(String, u8)> {
        st.parser
            .archive()
            .unwrap()
            .read_raw(source)
            .into_iter()
            .map(|r| (r.d, r.h))
            .collect()
    }

    fn refresh_requested_with_a_pending_change(st: &AppState) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        st.refresh.pending_change.load(SeqCst) && st.refresh.requested.load(SeqCst)
    }

    /// DEC-004: an import that moves a local frontier must not hide the live
    /// hours behind it. They are archived first, from a swept file cache.
    #[tokio::test]
    async fn an_import_archives_the_live_hours_before_it_moves_a_frontier() {
        let dir = tempfile::TempDir::new().unwrap();
        let st = archive_state(dir.path());
        let day = log_behind_the_file_cache(&st, dir.path());

        // A backup newer than both hours: importing it moves the frontier
        // past them. With no device on its line its origin is unknown, so it
        // is restored verbatim into local:claude.
        let yesterday = (chrono::Local::now() - chrono::Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        let mut line: serde_json::Value = serde_json::from_str(&jsonl_line(
            "local:claude",
            &sample_record("claude", &yesterday, 10),
        ))
        .unwrap();
        line.as_object_mut().unwrap().remove("device");
        let json = format!("{line}\n");
        import_payload(&st, &json, None, &own_file(), "0.0.0")
            .await
            .unwrap();

        let archived = archived_hours(&st, "local:claude");
        assert!(
            archived.contains(&(yesterday, 10)),
            "guard: the import landed: {archived:?}"
        );
        assert!(
            archived.contains(&(day.clone(), 10)),
            "the live hours are archived before the frontier moves: {archived:?}"
        );
        assert!(
            archived.contains(&(day, 11)),
            "including what was logged after the file cache was built: {archived:?}"
        );
        assert!(refresh_requested_with_a_pending_change(&st));
    }

    #[tokio::test]
    async fn an_export_archives_what_was_logged_since_the_file_cache_was_built() {
        let dir = tempfile::TempDir::new().unwrap();
        let st = archive_state(dir.path());
        let day = log_behind_the_file_cache(&st, dir.path());
        let view = "usage-view:claude:day:0:test";
        st.parser
            .store_cache(view, st.parser.get_daily("claude", "20260101"));

        let path = dir.path().join("export.json");
        let result = run_export(&st, &path.to_string_lossy(), &HashSet::new(), "0.0.0")
            .await
            .unwrap();

        assert_eq!(result.record_count, 2, "both hours are exported");
        assert!(archived_hours(&st, "local:claude").contains(&(day, 11)));
        assert!(
            st.parser.check_cache_as_stored(view).is_none(),
            "the views built without the sweep's change are dropped"
        );
        assert!(
            refresh_requested_with_a_pending_change(&st),
            "and the refresh that publishes it is requested"
        );
    }

    #[tokio::test]
    async fn an_import_requests_a_refresh_and_keeps_the_views_until_it() {
        let dir = tempfile::TempDir::new().unwrap();
        let st = archive_state(dir.path());
        let view = "usage-view:claude:day:0:test";
        st.parser
            .store_cache(view, st.parser.get_daily("claude", "20260101"));

        let date = (chrono::Local::now() - chrono::Duration::days(3))
            .format("%Y-%m-%d")
            .to_string();
        let json = format!(
            "{}\n",
            jsonl_line("local:claude", &sample_record("claude", &date, 10))
        );
        let own_file = format!("{AUTO_EXPORT_FILE_PREFIX}this-box{AUTO_EXPORT_FILE_SUFFIX}");
        let result = import_payload(&st, &json, None, &own_file, "0.0.0")
            .await
            .unwrap();
        assert_eq!(result.total_new, 1, "guard: the record was imported");

        assert!(
            st.refresh
                .pending_change
                .load(std::sync::atomic::Ordering::SeqCst),
            "the sample drops the views the import made stale"
        );
        assert!(
            st.refresh
                .requested
                .load(std::sync::atomic::Ordering::SeqCst),
            "and runs now"
        );
        assert!(
            st.parser.check_cache_as_stored(view).is_some(),
            "until then the published view stays"
        );
    }

    #[tokio::test]
    async fn a_peer_merge_marks_a_pending_change_and_keeps_the_views() {
        let dir = tempfile::TempDir::new().unwrap();
        let st = archive_state(dir.path());

        // A peer's export in the sync folder; writing our own file is off.
        let folder = dir.path().join("sync");
        std::fs::create_dir_all(&folder).unwrap();
        let date = (chrono::Local::now() - chrono::Duration::days(3))
            .format("%Y-%m-%d")
            .to_string();
        let line = jsonl_line("local:claude", &sample_record("claude", &date, 10));
        std::fs::write(
            folder.join(format!(
                "{AUTO_EXPORT_FILE_PREFIX}peer-box{AUTO_EXPORT_FILE_SUFFIX}"
            )),
            format!("{line}\n"),
        )
        .unwrap();
        st.auto_export.write().await.folder = Some(folder.to_string_lossy().into_owned());

        // A view published before the merge.
        let view = "usage-view:claude:day:0:test";
        st.parser
            .store_cache(view, st.parser.get_daily("claude", "20260101"));

        let own_file = format!("{AUTO_EXPORT_FILE_PREFIX}this-box{AUTO_EXPORT_FILE_SUFFIX}");
        assert!(auto_export_pass(&st, &own_file, "0.0.0").await);
        assert!(
            st.refresh
                .pending_change
                .load(std::sync::atomic::Ordering::SeqCst),
            "the next sample picks the merge up"
        );
        assert!(
            st.parser.check_cache_as_stored(view).is_some(),
            "and until then the published view stays"
        );
        assert!(
            !auto_export_pass(&st, &own_file, "0.0.0").await,
            "an unchanged peer file merges nothing"
        );
    }

    /// The archive remembers the peer files it merged, so the next launch's
    /// first pass merges nothing unchanged and forces no second cycle.
    #[tokio::test]
    async fn a_new_session_does_not_merge_an_unchanged_peer_file_again() {
        let dir = tempfile::TempDir::new().unwrap();
        let folder = dir.path().join("sync");
        std::fs::create_dir_all(&folder).unwrap();
        let date = (chrono::Local::now() - chrono::Duration::days(3))
            .format("%Y-%m-%d")
            .to_string();
        let line = jsonl_line("local:claude", &sample_record("claude", &date, 10));
        std::fs::write(
            folder.join(format!(
                "{AUTO_EXPORT_FILE_PREFIX}peer-box{AUTO_EXPORT_FILE_SUFFIX}"
            )),
            format!("{line}\n"),
        )
        .unwrap();
        let session = || async {
            let st = archive_state(dir.path());
            st.auto_export.write().await.folder = Some(folder.to_string_lossy().into_owned());
            st
        };

        assert!(auto_export_pass(&session().await, &own_file(), "0.0.0").await);
        let next = session().await;
        assert!(!auto_export_pass(&next, &own_file(), "0.0.0").await);

        next.parser.archive().unwrap().reset();
        assert!(
            auto_export_pass(&next, &own_file(), "0.0.0").await,
            "an archive reset forgets what it merged"
        );
    }

    /// The record lines (not the header) of this machine's file.
    fn own_file_records(folder: &Path) -> Vec<String> {
        std::fs::read_to_string(folder.join(own_file()))
            .unwrap()
            .lines()
            .filter(|l| l.contains("\"source_key\""))
            .map(str::to_string)
            .collect()
    }

    #[tokio::test]
    async fn a_pass_writes_this_machines_file_whole_then_appends() {
        let dir = tempfile::TempDir::new().unwrap();
        let st = archive_state(dir.path());
        let archive = st.parser.archive().unwrap();
        let folder = dir.path().join("sync");
        {
            let mut cfg = st.auto_export.write().await;
            cfg.enabled = true;
            cfg.folder = Some(folder.to_string_lossy().into_owned());
        }
        let now = chrono::Local::now();
        let (today, hour) = (now.date_naive(), now.hour() as u8);
        let day = |days: i64| {
            (now - chrono::Duration::days(days))
                .format("%Y-%m-%d")
                .to_string()
        };
        archive.import_source(
            "local:claude",
            &[sample_record("claude", &day(3), 10)],
            today,
            hour,
        );

        assert!(!auto_export_pass(&st, &own_file(), "0.0.0").await);
        assert_eq!(own_file_records(&folder).len(), 1, "the whole archive");
        assert!(st.auto_export_runtime.read().await.synced);

        archive.import_source(
            "local:claude",
            &[sample_record("claude", &day(2), 10)],
            today,
            hour,
        );
        auto_export_pass(&st, &own_file(), "0.0.0").await;
        let lines = own_file_records(&folder);
        assert_eq!(lines.len(), 2, "only the new hour is appended: {lines:?}");
        assert!(lines[1].contains(&day(2)));
        assert!(
            !st.refresh
                .export_folder_busy
                .load(std::sync::atomic::Ordering::SeqCst),
            "the folder is free again"
        );
    }

    #[tokio::test]
    async fn a_fold_reaches_the_export_file_on_the_next_pass() {
        use crate::usage::integrations::{ClaudeRoot, ClaudeRootKind};
        let dir = tempfile::TempDir::new().unwrap();
        let st = archive_state(dir.path());
        append_claude_line(dir.path(), completed_hour(10));
        let archive = st.parser.archive().unwrap();
        let folder = dir.path().join("sync");
        {
            let mut cfg = st.auto_export.write().await;
            cfg.enabled = true;
            cfg.folder = Some(folder.to_string_lossy().into_owned());
        }
        crate::reconcile_claude_roots(&st).unwrap();
        let day = completed_hour(10).date_naive();
        let (e, _, _) = st.parser.load_entries("claude", None);
        archive.archive_completed_hours(&e, "local:claude", "claude", day, 11);
        auto_export_pass(&st, &own_file(), "0.0.0").await;
        let b = dir.path().join("b");
        std::fs::create_dir_all(b.join("claude")).unwrap();
        append_claude_line(&b, completed_hour(9));
        let mut roots = st.parser.claude_roots().to_vec();
        roots.push(ClaudeRoot::new(b.join("claude"), ClaudeRootKind::Root));
        assert!(st.parser.set_claude_roots(roots));
        assert_eq!(crate::reconcile_claude_roots(&st), Ok(true));
        auto_export_pass(&st, &own_file(), "0.0.0").await;
        assert_eq!(
            archive.read_raw("local:claude").len(),
            own_file_records(&folder).len()
        );
    }

    #[tokio::test]
    async fn a_pass_skips_while_the_folder_is_busy_with_an_earlier_one() {
        use std::sync::atomic::Ordering::SeqCst;
        let dir = tempfile::TempDir::new().unwrap();
        let st = archive_state(dir.path());
        let folder = dir.path().join("sync");
        std::fs::create_dir_all(&folder).unwrap();
        let date = (chrono::Local::now() - chrono::Duration::days(3))
            .format("%Y-%m-%d")
            .to_string();
        let line = jsonl_line("local:claude", &sample_record("claude", &date, 10));
        std::fs::write(
            folder.join(format!(
                "{AUTO_EXPORT_FILE_PREFIX}peer-box{AUTO_EXPORT_FILE_SUFFIX}"
            )),
            format!("{line}\n"),
        )
        .unwrap();
        st.auto_export.write().await.folder = Some(folder.to_string_lossy().into_owned());

        // An earlier pass's I/O overran and still runs.
        st.refresh.export_folder_busy.store(true, SeqCst);
        assert!(!auto_export_pass(&st, &own_file(), "0.0.0").await);
        assert!(
            st.refresh.export_folder_busy.load(SeqCst),
            "its claim stays"
        );

        st.refresh.export_folder_busy.store(false, SeqCst);
        assert!(
            auto_export_pass(&st, &own_file(), "0.0.0").await,
            "once it ends, the next pass merges"
        );
        assert!(!st.refresh.export_folder_busy.load(SeqCst));
    }
}
