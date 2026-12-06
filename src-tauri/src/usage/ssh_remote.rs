use std::collections::HashMap;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use tokio::process::Command;

use crate::usage::device_aggregation::{local_zone_stamp, RecordIndex};

/// Windows: CREATE_NO_WINDOW flag prevents a console window from flashing.
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Per-host sync state tracked by the cache manager.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshHostStatus {
    pub alias: String,
    pub enabled: bool,
    pub last_sync: Option<String>,
    pub last_error: Option<String>,
    pub entry_count: u32,
    /// Remote server UTC offset, e.g. `"+0800"`, detected via `date +%z`.
    pub remote_tz: Option<String>,
}

/// Configuration for a user-managed SSH host (persisted in settings).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SshHostConfig {
    pub alias: String,
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub include_in_stats: bool,
}

pub(crate) fn default_true() -> bool {
    true
}

/// Result of a test_connection call.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SshTestResult {
    pub success: bool,
    pub message: String,
    pub duration_ms: u64,
}

/// Combined result of a sync operation (with pre-test).
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshSyncResult {
    /// Whether the connection test passed.
    pub test_success: bool,
    /// Human-readable test message (e.g., "Connected in 42ms").
    pub test_message: String,
    /// Connection test latency in milliseconds.
    pub test_duration_ms: u64,
    /// Number of new records synced (0 if test failed or no new data).
    pub records_synced: u32,
    /// Diagnostic hint when records_synced is 0 (helps the user understand why).
    pub diagnostic: Option<String>,
}

/// A compact usage record extracted from a remote JSONL file.
/// This is the ONLY data we transfer over SSH — not the full conversation.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CompactUsageRecord {
    pub ts: String,
    #[serde(rename = "m")]
    pub model: String,
    #[serde(rename = "in")]
    pub input_tokens: u64,
    #[serde(rename = "out")]
    pub output_tokens: u64,
    /// cache_creation 5-minute tier (0 when the log has no breakdown)
    #[serde(rename = "c5", default)]
    pub cache_5m: u64,
    /// cache_creation 1-hour tier (all writes land here when breakdown is missing)
    #[serde(rename = "c1", default)]
    pub cache_1h: u64,
    /// cache_read_input_tokens
    #[serde(rename = "cr", default)]
    pub cache_read: u64,
    #[serde(rename = "sp", default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<String>,
    /// Claude `message.id:requestId`. Streamed chunks share it; the one with most output wins.
    #[serde(rename = "k", default, skip_serializing_if = "Option::is_none")]
    pub dedupe_key: Option<String>,
}

impl CompactUsageRecord {
    pub fn billing_model(&self) -> String {
        match self.speed.as_deref() {
            Some(speed @ ("fast" | "priority")) if !self.model.ends_with(&format!("-{speed}")) => {
                format!("{}-{speed}", self.model)
            }
            _ => self.model.clone(),
        }
    }
}

fn compact_record_key(r: &CompactUsageRecord) -> String {
    if let Some(k) = &r.dedupe_key {
        return k.clone();
    }
    format!(
        "{}:{}:{}:{}",
        r.ts, r.model, r.input_tokens, r.output_tokens
    )
}

fn compact_ts_epoch(ts: &str) -> Option<u64> {
    chrono::DateTime::parse_from_rfc3339(ts)
        .or_else(|_| chrono::DateTime::parse_from_str(ts, "%Y-%m-%dT%H:%M:%S%.f%z"))
        .ok()
        .and_then(|dt| u64::try_from(dt.timestamp()).ok())
}

fn max_remote_epoch(
    records: &[CompactUsageRecord],
    family: crate::models::ModelFamily,
) -> Option<u64> {
    records
        .iter()
        .filter(|r| crate::models::detect_model_family(&r.model) == family)
        .filter_map(|r| compact_ts_epoch(&r.ts))
        .max()
}

/// Merge freshly fetched records into the cache. A record sharing a key with a
/// cached one replaces it when it carries more output (a later streamed chunk).
/// Returns how many records were inserted or replaced.
fn merge_records(cached: &mut Vec<CompactUsageRecord>, fresh: &[CompactUsageRecord]) -> u32 {
    let mut index: std::collections::HashMap<String, usize> = cached
        .iter()
        .enumerate()
        .map(|(i, r)| (compact_record_key(r), i))
        .collect();
    let mut changed = 0;
    for r in fresh {
        match index.get(&compact_record_key(r)) {
            Some(&i) if r.output_tokens > cached[i].output_tokens => {
                cached[i] = r.clone();
                changed += 1;
            }
            Some(_) => {}
            None => {
                index.insert(compact_record_key(r), cached.len());
                cached.push(r.clone());
                changed += 1;
            }
        }
    }
    changed
}

/// ponytail: 2s back-margin so exclusive `ts>S` / `-newer` doesn't skip
/// same-second appends. Never moves the marker backwards.
fn next_last_sync_epoch(previous: Option<u64>, observed_max: u64) -> u64 {
    const BACK_MARGIN_SECS: u64 = 2;
    previous
        .unwrap_or(0)
        .max(observed_max.saturating_sub(BACK_MARGIN_SECS))
}

/// Test SSH connectivity to a host using `ssh <host> echo ok`.
pub async fn test_connection(alias: &str) -> SshTestResult {
    let start = std::time::Instant::now();

    let mut cmd = Command::new("ssh");
    cmd.args([
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "LogLevel=ERROR",
        "--",
        alias,
        "echo",
        "ok",
    ])
    .kill_on_drop(true);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let result = cmd.output().await;

    let duration_ms = start.elapsed().as_millis() as u64;

    match result {
        Ok(output) => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            if stdout.trim().contains("ok") {
                SshTestResult {
                    success: true,
                    message: format!("Connected in {duration_ms}ms"),
                    duration_ms,
                }
            } else {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let msg = if stderr.trim().is_empty() {
                    format!("Exit code {}", output.status.code().unwrap_or(-1))
                } else {
                    stderr.trim().to_string()
                };
                SshTestResult {
                    success: false,
                    message: msg,
                    duration_ms,
                }
            }
        }
        Err(e) => SshTestResult {
            success: false,
            message: format!("Failed to execute ssh: {e}"),
            duration_ms,
        },
    }
}

// ── Remote extraction script ────────────────────────────────────────────────
//
// Runs on the remote machine to extract ONLY usage metadata from JSONL files.
// Tries jq first (fastest), then python3/python fallback.
// Output: one compact JSON per line, ~120 bytes each (vs ~5KB for full entries).
//
// Estimated transfer: ~500MB raw → ~2-5MB compact.

/// Build the remote extraction script.
///
/// The script auto-discovers Claude project directories on the remote host:
/// 1. All `~/.claude*/projects/` directories (covers `.claude`, `.claude-code`, etc.)
/// 2. `$XDG_CONFIG_HOME/claude/projects/` (or `~/.config/claude/projects/`)
/// 3. Any additional directories listed in the remote `$CLAUDE_CONFIG_DIR` env var
///    for .jsonl files, extracts assistant entries with usage data, and outputs
///    compact JSON records.
fn build_extraction_script(claude_since: Option<u64>, codex_since: Option<u64>) -> String {
    let newer_filter = claude_since
        .map(|ts| format!(" -newer /tmp/.tm-marker-{ts}"))
        .unwrap_or_default();

    let touch_cmd = claude_since
        .map(|ts| format!("touch -d @{ts} /tmp/.tm-marker-{ts} 2>/dev/null; "))
        .unwrap_or_default();

    // Claude: auto-discover all directories that look like Claude config roots.
    // 1. Glob ~/.claude* for any dir with a projects/ subdir (covers .claude,
    //    .claude-code, etc.)
    // 2. Check XDG config dir
    // 3. Source shell rc files and honour $CLAUDE_CONFIG_DIR (comma-separated)
    let claude_find = format!(
        "{{ \
           for f in ~/.bashrc ~/.bash_profile ~/.profile ~/.zshrc; do \
             [ -f \"$f\" ] && . \"$f\" 2>/dev/null; \
           done; \
           _TM_DIRS=''; \
           for _cd in \"$HOME\"/.claude*; do \
             [ -d \"$_cd/projects\" ] && _TM_DIRS=\"$_TM_DIRS $_cd/projects\"; \
           done; \
           _xdg=\"${{XDG_CONFIG_HOME:-$HOME/.config}}/claude/projects\"; \
           [ -d \"$_xdg\" ] && _TM_DIRS=\"$_TM_DIRS $_xdg\"; \
           if [ -n \"$CLAUDE_CONFIG_DIR\" ]; then \
             IFS=','; for _cd in $CLAUDE_CONFIG_DIR; do \
               _cd=$(echo \"$_cd\" | sed 's/^[[:space:]]*//;s/[[:space:]]*$//'); \
               [ -z \"$_cd\" ] && continue; \
               case \"$_cd\" in */projects) _TM_DIRS=\"$_TM_DIRS $_cd\" ;; *) _TM_DIRS=\"$_TM_DIRS $_cd/projects\" ;; esac; \
             done; unset IFS; \
           fi; \
           for d in $_TM_DIRS; do \
             find \"$d\" -name '*.jsonl'{newer_filter} -type f 2>/dev/null; \
           done; \
         }}"
    );

    // Codex: search session directory.
    // NOTE: Codex session files are written once and their mtime is never
    // updated, so the `-newer` filter (based on last-sync time) would
    // permanently skip them once Claude data advances the sync timestamp.
    // We always find ALL Codex files and filter by timestamp in the Python
    // extraction script instead.
    let codex_find = "for d in ~/.codex*; do \\
           [ -d \"$d\" ] && find \"$d\" -name '*.jsonl' -type f 2>/dev/null; \
         done"
        .to_string();

    // Claude python extraction — uses explicit \n + indentation to avoid
    // Rust's trailing-backslash line continuation eating the leading spaces.
    let claude_py = concat!(
        "import json,sys\n",
        "best={}\n",
        "for f in sys.argv[1:]:\n",
        " try:\n",
        "  for line in open(f):\n",
        "   try:\n",
        "    d=json.loads(line)\n",
        "    if d.get('type')=='assistant':\n",
        "     msg=d.get('message',{})\n",
        "     mid=msg.get('id','')\n",
        "     rid=d.get('requestId','')\n",
        "     dk=mid+':'+rid if rid else mid\n",
        "     u=msg.get('usage')\n",
        "     if u:\n",
        "      cc=u.get('cache_creation')\n",
        "      r={'ts':d.get('timestamp',''),",
        "'m':msg.get('model',''),",
        "'in':u.get('input_tokens',0),",
        "'out':u.get('output_tokens',0),",
        "'c5':((cc.get('ephemeral_5m_input_tokens') or 0) if isinstance(cc,dict) else 0),",
        "'c1':((cc.get('ephemeral_1h_input_tokens') or 0) if isinstance(cc,dict) else u.get('cache_creation_input_tokens',0)),",
        "'cr':u.get('cache_read_input_tokens',0)}\n",
        "      if u.get('speed')=='fast':r['sp']='fast'\n",
        "      if not dk:print(json.dumps(r));continue\n",
        "      r['k']=dk\n",
        "      if dk not in best or r['out']>=best[dk]['out']:best[dk]=r\n",
        "   except Exception:pass\n",
        " except Exception as e:import sys;print('PARSE_ERR:'+str(e),file=sys.stderr)\n",
        "for r in best.values():print(json.dumps(r))\n",
    );

    // Codex python extraction — stateful: tracks model from turn_context,
    // extracts token deltas from last_token_usage / total_token_usage.
    // Normalizes cached_input out of input_tokens (Codex includes cached in input).
    //
    // Because Codex files are not filtered by -newer (mtime never changes),
    // we pass `since_epoch` into the script and skip records whose timestamp
    // is at or before the cutoff.  This avoids duplicating already-cached data.
    let since_iso_filter = codex_since
        .and_then(|ts| {
            // Convert epoch to ISO-8601 string with UTC offset for Python comparison.
            // Including the timezone offset (+0000) ensures correct lexicographic
            // comparison even when remote timestamps carry a different offset.
            chrono::DateTime::from_timestamp(ts as i64, 0).map(|dt| {
                let formatted = dt.format("%Y-%m-%dT%H:%M:%S+0000").to_string();
                format!("S='{formatted}'\n")
            })
        })
        .unwrap_or_else(|| "S=''\n".to_string());

    // The script must still track cumulative state (pi/po/pc) for ALL records
    // to compute correct deltas, but only *print* records whose timestamp is
    // after the cutoff.  Skipping records entirely would corrupt the running
    // totals used for delta calculation.
    let codex_py = format!(
        "import json,sys\n\
         {since_iso_filter}\
         for f in sys.argv[1:]:\n\
         {S1}try:\n\
         {S2}m='';pi=0;po=0;pc=0\n\
         {S2}for line in open(f):\n\
         {S3}try:\n\
         {S4}d=json.loads(line)\n\
         {S4}t=d.get('type','')\n\
         {S4}if t=='turn_context':p=d.get('payload',{{}});m=p.get('model','');sp=p.get('service_tier');m=m+'-'+sp if sp in ('fast','priority') and not m.endswith('-'+sp) else m\n\
         {S4}elif t=='event_msg':\n\
         {S5}p=d.get('payload',{{}})\n\
         {S5}if p.get('type')=='token_count':\n\
         {S6}nf=p.get('info') or {{}}\n\
         {S6}tu=nf.get('total_token_usage')\n\
         {S6}lu=nf.get('last_token_usage')\n\
         {S6}ts=d.get('timestamp','')\n\
         {S6}if tu:\n\
         {S7}i=tu.get('input_tokens',0);o=tu.get('output_tokens',0);c=tu.get('cached_input_tokens',0)\n\
         {S7}di=max(0,i-pi);do2=max(0,o-po);dc=max(0,c-pc)\n\
         {S7}pi=i;po=o;pc=c\n\
         {S7}if (not S or ts>S) and (di>0 or do2>0):print(json.dumps({{'ts':ts,'m':m,'in':max(0,di-dc),'out':do2,'c5':0,'cr':dc}}))\n\
         {S6}elif lu:\n\
         {S7}i=lu.get('input_tokens',0);o=lu.get('output_tokens',0);c=lu.get('cached_input_tokens',0)\n\
         {S7}if not S or ts>S:print(json.dumps({{'ts':ts,'m':m,'in':max(0,i-c),'out':o,'c5':0,'cr':c}}))\n\
         {S3}except Exception:pass\n\
         {S1}except Exception as e:import sys;print('PARSE_ERR:'+str(e),file=sys.stderr)\n",
        since_iso_filter = since_iso_filter,
        S1 = " ",
        S2 = "  ",
        S3 = "   ",
        S4 = "    ",
        S5 = "     ",
        S6 = "      ",
        S7 = "       ",
    );

    format!(
        "echo \"TZ_OFFSET:$(date +%z)\" 2>/dev/null; \
         {touch_cmd}\
         CLAUDE_FILES=$({claude_find}); \
         CODEX_FILES=$({codex_find}); \
         [ -z \"$CLAUDE_FILES\" ] && [ -z \"$CODEX_FILES\" ] && exit 0; \
         if [ -n \"$CLAUDE_FILES\" ]; then \
           if command -v python3 >/dev/null 2>&1; then \
             echo \"$CLAUDE_FILES\" | tr '\\n' '\\0' | xargs -0 python3 -c \"{claude_py}\"; \
           else \
             echo \"$CLAUDE_FILES\" | xargs grep -lh '\"usage\"' 2>/dev/null | xargs grep -h '\"assistant\"' 2>/dev/null; \
           fi; \
         fi; \
         if [ -n \"$CODEX_FILES\" ]; then \
           if command -v python3 >/dev/null 2>&1; then \
             echo \"$CODEX_FILES\" | tr '\\n' '\\0' | xargs -0 python3 -c \"{codex_py}\"; \
           elif command -v python >/dev/null 2>&1; then \
             echo \"$CODEX_FILES\" | tr '\\n' '\\0' | xargs -0 python -c \"{codex_py}\"; \
           fi; \
         fi"
    )
}

/// Result of fetching remote usage: records + optional timezone offset.
pub struct FetchRemoteResult {
    pub records: Vec<CompactUsageRecord>,
    /// The remote server's UTC offset, e.g. `"+0800"`, `"-0500"`, `"+0000"`.
    /// Detected via `date +%z` on the remote host.
    pub remote_tz: Option<String>,
}

/// Fetch compact usage records from a remote host.
///
/// Runs the extraction script via SSH and parses the output.
/// Returns compact records (jq/python path) or raw JSONL lines (grep fallback),
/// plus the detected remote timezone offset.
pub async fn fetch_remote_usage(
    alias: &str,
    claude_since: Option<u64>,
    codex_since: Option<u64>,
) -> Result<FetchRemoteResult, String> {
    let script = build_extraction_script(claude_since, codex_since);
    let output = ssh_command(alias, &script).await?;

    if output.trim().is_empty() {
        return Ok(FetchRemoteResult {
            records: Vec::new(),
            remote_tz: None,
        });
    }

    let mut records = Vec::new();
    let mut remote_tz: Option<String> = None;

    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        // Parse the TZ_OFFSET marker emitted by `date +%z` at script start.
        if let Some(tz) = line.strip_prefix("TZ_OFFSET:") {
            let tz = tz.trim();
            if !tz.is_empty() {
                remote_tz = Some(tz.to_string());
            }
            continue;
        }

        // Try compact format first (jq/python output).
        if let Ok(record) = serde_json::from_str::<CompactUsageRecord>(line) {
            // Skip synthetic/internal models.
            if !record.model.starts_with('<') {
                records.push(record);
            }
            continue;
        }

        // Fallback: try parsing as full Claude JSONL entry (grep output).
        if let Some(record) = parse_full_entry_to_compact(line) {
            records.push(record);
        }
    }

    Ok(FetchRemoteResult { records, remote_tz })
}

/// Parse a full Claude JSONL line into a compact record.
/// Used for the grep fallback path.
fn parse_full_entry_to_compact(line: &str) -> Option<CompactUsageRecord> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;

    if value.get("type")?.as_str()? != "assistant" {
        return None;
    }

    let message = value.get("message")?;
    let usage = message.get("usage")?;

    let model = message.get("model")?.as_str().unwrap_or("unknown");
    // Skip synthetic/internal models (same filter as parser.rs).
    if model.starts_with('<') {
        return None;
    }

    let speed = usage
        .get("speed")
        .and_then(|v| v.as_str())
        .filter(|s| *s == "fast")
        .map(String::from);

    let total_cw = usage
        .get("cache_creation_input_tokens")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let breakdown = usage.get("cache_creation").and_then(|bd| {
        if bd.is_null() {
            None
        } else {
            Some((
                bd.get("ephemeral_5m_input_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                bd.get("ephemeral_1h_input_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
            ))
        }
    });
    let (cache_5m, cache_1h) =
        super::claude_parser::split_claude_cache_creation(total_cw, breakdown);

    Some(CompactUsageRecord {
        ts: value.get("timestamp")?.as_str()?.to_string(),
        model: model.to_string(),
        input_tokens: usage.get("input_tokens")?.as_u64().unwrap_or(0),
        output_tokens: usage.get("output_tokens")?.as_u64().unwrap_or(0),
        cache_5m,
        cache_1h,
        cache_read: usage
            .get("cache_read_input_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        speed,
        dedupe_key: message.get("id").and_then(|v| v.as_str()).map(|mid| {
            match value.get("requestId").and_then(|v| v.as_str()) {
                Some(rid) => format!("{mid}:{rid}"),
                None => mid.to_string(),
            }
        }),
    })
}

/// Run a command on a remote host via SSH.
///
/// On Windows, passing complex shell scripts as a command-line argument to SSH
/// causes quoting issues (Windows `CreateProcess` double-escapes inner quotes).
/// To avoid this, we pass the script via stdin with `bash -s` on the remote.
async fn ssh_command(alias: &str, script: &str) -> Result<String, String> {
    use tokio::io::AsyncWriteExt;

    let mut cmd = Command::new("ssh");
    cmd.args([
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=10",
        // A connection that dies silently mid-sync ends in ~30 s, not never.
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=2",
        "-o",
        "LogLevel=ERROR",
        "--",
        alias,
        "bash -s",
    ])
    .stdin(std::process::Stdio::piped())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .kill_on_drop(true);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn ssh: {e}"))?;

    // Write script to stdin and close it so the remote bash exits.
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(script.as_bytes())
            .await
            .map_err(|e| format!("Failed to write to ssh stdin: {e}"))?;
        // stdin is dropped here, closing the pipe.
    }

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| format!("Failed to wait for ssh: {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr);

    // Log stderr diagnostics even on success (e.g. Python PARSE_ERR lines).
    if !stderr.trim().is_empty() && output.status.success() {
        tracing::debug!("SSH stderr for {alias} (exit 0): {}", stderr.trim());
    }

    if output.status.success() {
        return Ok(stdout);
    }

    // Log stderr when exit code is non-zero.
    if !stderr.trim().is_empty() {
        tracing::warn!("SSH stderr for {alias}: {}", stderr.trim());
    }

    let msg = if stderr.trim().is_empty() {
        format!(
            "SSH exited with code {}",
            output.status.code().unwrap_or(-1)
        )
    } else {
        stderr.trim().to_string()
    };
    Err(format!("SSH command failed: {msg}"))
}

/// Whether an ssh failure needs the user before a retry can work: a changed or
/// unknown host key. An unresolved hostname (offline, VPN down) or rejected
/// keys (a locked agent) often clear by themselves, so they are retried.
pub fn is_permanent_ssh_failure(error: &str) -> bool {
    error
        .to_ascii_lowercase()
        .contains("host key verification failed")
}

/// Bound one host's sync, background or manual. Dropping the
/// timed-out future kills its ssh child (`kill_on_drop`).
pub async fn with_host_timeout<F: std::future::Future>(
    fut: F,
) -> Result<F::Output, tokio::time::error::Elapsed> {
    tokio::time::timeout(Duration::from_secs(60), fut).await
}

// ── Cache manager ───────────────────────────────────────────────────────────
//
// Stores compact usage records per host, not raw JSONL files.
// Cache structure:
//   {app_data_dir}/remote-cache/{hostname}/
//     .last-sync-claude    — epoch timestamp for Claude provider
//     .last-sync-codex     — epoch timestamp for Codex provider
//     usage.jsonl           — compact records (appended on each sync)

/// One host's parsed `usage.jsonl` and the file version it was read at.
#[derive(Clone)]
pub struct CachedRecords {
    /// `cached_records_stamp` of the version read.
    pub stamp: u64,
    /// Its mtime: the sync that wrote it, so the remote rows of that hour and
    /// later ones may be missing. `None` when there was no file.
    pub written_at: Option<SystemTime>,
    pub records: Arc<Vec<CompactUsageRecord>>,
    /// The same records by time, each timestamp converted once.
    pub index: Arc<RecordIndex>,
}

type RecordsMemo = HashMap<String, CachedRecords>;

#[derive(Clone)]
pub struct SshCacheManager {
    base_dir: PathBuf,
    /// Shared by clones. Frozen between refresh samples: only
    /// `revalidate_records_memo`, `invalidate_records` and `reset_all_caches`
    /// drop entries, so a sync's rewrite shows up at the next sample.
    records_memo: Arc<Mutex<RecordsMemo>>,
}

impl SshCacheManager {
    pub fn new(app_data_dir: &Path) -> Self {
        Self {
            base_dir: app_data_dir.join("remote-cache"),
            records_memo: Arc::default(),
        }
    }

    pub fn reset_all_caches(&self) {
        if self.base_dir.exists() {
            if let Err(e) = std::fs::remove_dir_all(&self.base_dir) {
                tracing::warn!("Failed to remove remote cache dir {:?}: {e}", self.base_dir);
            }
        }
        // After the removal, so a load racing it can't re-memoise deleted records.
        self.records_memo.lock().unwrap().clear();
    }

    /// Get the cache directory for a specific host.
    ///
    /// Validates that the resolved path stays within `base_dir` to prevent
    /// path traversal attacks via crafted alias values.
    fn host_cache_dir(&self, alias: &str) -> Result<PathBuf, String> {
        // The alias must be one plain directory name: `join` keeps `..` as it
        // is and replaces the base with an absolute path.
        let plain = !alias.is_empty()
            && alias != "."
            && alias != ".."
            && !alias.contains(['/', '\\', '\0'])
            // `C:name` carries a drive prefix, which also replaces the base.
            && !(cfg!(windows) && alias.contains(':'));
        if !plain {
            return Err(format!("unsafe host alias: {alias:?}"));
        }
        Ok(self.base_dir.join(alias))
    }

    /// Path to the compact usage cache file for a host.
    fn usage_cache_path(&self, alias: &str) -> Result<PathBuf, String> {
        Ok(self.host_cache_dir(alias)?.join("usage.jsonl"))
    }

    /// Migrate legacy `.last-sync` to per-provider files if needed.
    ///
    /// Copies the old unified timestamp to both `.last-sync-claude` and
    /// `.last-sync-codex` (only when neither exists yet), then removes
    /// the old file.
    pub fn migrate_legacy_sync_marker(&self, alias: &str) {
        let dir = match self.host_cache_dir(alias) {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!("migrate_legacy_sync_marker: {e}");
                return;
            }
        };
        let legacy = dir.join(".last-sync");
        if !legacy.exists() {
            return;
        }
        let claude_marker = dir.join(".last-sync-claude");
        let codex_marker = dir.join(".last-sync-codex");
        if claude_marker.exists() || codex_marker.exists() {
            // Already migrated — clean up the legacy file.
            if let Err(e) = std::fs::remove_file(&legacy) {
                tracing::warn!("Failed to remove legacy sync marker: {e}");
            }
            return;
        }
        if let Ok(content) = std::fs::read_to_string(&legacy) {
            // Only migrate Claude's timestamp; leave Codex empty so it
            // does a full first sync (Codex data was never synced before).
            if let Err(e) = std::fs::write(&claude_marker, content.trim()) {
                tracing::warn!("Failed to write claude sync marker: {e}");
            }
        }
        if let Err(e) = std::fs::remove_file(&legacy) {
            tracing::warn!("Failed to remove legacy sync marker: {e}");
        }
    }

    /// Validate that a provider name is safe for use in filenames.
    fn validate_provider(provider: &str) -> Result<(), String> {
        if !matches!(provider, "claude" | "codex") {
            return Err(format!("Invalid provider: {provider}"));
        }
        Ok(())
    }

    /// Read the persisted remote timezone offset for a host.
    pub fn host_timezone(&self, alias: &str) -> Option<String> {
        let dir = self.host_cache_dir(alias).ok()?;
        let path = dir.join(".timezone");
        std::fs::read_to_string(path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Persist the remote timezone offset for a host.
    fn set_host_timezone(&self, alias: &str, tz: &str) -> Result<(), String> {
        let dir = self.host_cache_dir(alias)?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("mkdir: {e}"))?;
        let path = dir.join(".timezone");
        std::fs::write(path, tz).map_err(|e| format!("write timezone: {e}"))
    }

    /// Read the last-sync timestamp for a host and provider.
    pub fn last_sync_epoch(&self, alias: &str, provider: &str) -> Option<u64> {
        Self::validate_provider(provider).ok()?;
        let dir = self.host_cache_dir(alias).ok()?;
        let marker = dir.join(format!(".last-sync-{provider}"));
        std::fs::read_to_string(marker)
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
    }

    /// Write the last-sync timestamp for a host and provider.
    ///
    /// Marker is the max observed *remote* timestamp (not local wall clock).
    /// Remote clocks behind local would otherwise skip every later record.
    fn set_last_sync(&self, alias: &str, provider: &str, epoch: u64) -> Result<(), String> {
        Self::validate_provider(provider)?;
        let dir = self.host_cache_dir(alias)?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("mkdir: {e}"))?;

        let marker = dir.join(format!(".last-sync-{provider}"));
        std::fs::write(marker, epoch.to_string()).map_err(|e| format!("write: {e}"))
    }

    /// Get status for all configured hosts.
    pub fn host_statuses(&self, configs: &[SshHostConfig]) -> Vec<SshHostStatus> {
        configs
            .iter()
            .map(|cfg| {
                // Display the most recent sync time across providers.
                let claude_ts = self.last_sync_epoch(&cfg.alias, "claude");
                let codex_ts = self.last_sync_epoch(&cfg.alias, "codex");
                let latest_ts = claude_ts.max(codex_ts);
                let last_sync = latest_ts.map(|ts| {
                    chrono::DateTime::from_timestamp(ts as i64, 0)
                        .map(|dt| dt.to_rfc3339())
                        .unwrap_or_default()
                });

                let entry_count = match self.count_cached_records(&cfg.alias) {
                    Ok(count) => count,
                    Err(e) => {
                        tracing::warn!("Failed to count cached records for {}: {e}", cfg.alias);
                        0
                    }
                };

                let remote_tz = self.host_timezone(&cfg.alias);

                SshHostStatus {
                    alias: cfg.alias.clone(),
                    enabled: cfg.enabled,
                    last_sync,
                    last_error: None,
                    entry_count,
                    remote_tz,
                }
            })
            .collect()
    }

    /// Sync a single host: fetch compact usage data, append to cache.
    ///
    /// Returns the number of new records synced.
    pub async fn sync_host(&self, alias: &str) -> Result<u32, String> {
        self.migrate_legacy_sync_marker(alias);

        let claude_since = self.last_sync_epoch(alias, "claude");
        let codex_since = self.last_sync_epoch(alias, "codex");

        // Fetch compact usage records from remote.
        let result = fetch_remote_usage(alias, claude_since, codex_since).await?;

        // Persist remote timezone regardless of whether records were found.
        if let Some(tz) = &result.remote_tz {
            if let Err(e) = self.set_host_timezone(alias, tz) {
                tracing::warn!("Failed to persist timezone for {alias}: {e}");
            }
        }

        let records = result.records;

        if records.is_empty() {
            // Don't update last-sync when no records found — the remote
            // may have data that failed to extract.  Only advance the
            // timestamp after a successful non-empty fetch so future
            // syncs can retry with the full file scan.
            return Ok(0);
        }

        // Append new records to the cache file, deduplicating against existing cache.
        let cache_path = self.usage_cache_path(alias)?;
        let dir = self.host_cache_dir(alias)?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("mkdir: {e}"))?;

        let mut cached = self.load_cached_records(alias)?;
        let new_count = merge_records(&mut cached, &records);

        use crate::models::{detect_model_family, ModelFamily};
        let has_claude = records
            .iter()
            .any(|r| detect_model_family(&r.model) == ModelFamily::Anthropic);
        let has_codex = records
            .iter()
            .any(|r| detect_model_family(&r.model) == ModelFamily::OpenAI);

        if new_count > 0 {
            let mut lines = String::new();
            for record in &cached {
                if let Ok(json) = serde_json::to_string(record) {
                    lines.push_str(&json);
                    lines.push('\n');
                }
            }
            let tmp = cache_path.with_extension("jsonl.tmp");
            std::fs::write(&tmp, lines).map_err(|e| format!("write cache: {e}"))?;
            std::fs::rename(&tmp, &cache_path).map_err(|e| format!("write cache: {e}"))?;
        }

        // Only advance a provider's timestamp when that provider had data.
        // Use max remote record time, not local now — clock skew would skip forever.
        if has_claude {
            if let Some(max_ts) = max_remote_epoch(&records, crate::models::ModelFamily::Anthropic)
            {
                let prev = self.last_sync_epoch(alias, "claude");
                self.set_last_sync(alias, "claude", next_last_sync_epoch(prev, max_ts))?;
            }
        }
        if has_codex {
            if let Some(max_ts) = max_remote_epoch(&records, crate::models::ModelFamily::OpenAI) {
                let prev = self.last_sync_epoch(alias, "codex");
                self.set_last_sync(alias, "codex", next_last_sync_epoch(prev, max_ts))?;
            }
        }

        Ok(new_count)
    }

    /// Count cached records without parsing JSON (line count).
    pub fn count_cached_records(&self, alias: &str) -> Result<u32, String> {
        let cache_path = self.usage_cache_path(alias)?;
        let file = match std::fs::File::open(&cache_path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(format!("Failed to read cache for {alias}: {e}")),
        };
        let count = std::io::BufReader::new(file)
            .lines()
            .filter(|l| l.as_ref().is_ok_and(|s| !s.trim().is_empty()))
            .count() as u32;
        Ok(count)
    }

    /// Load all cached compact records for a host.
    pub fn load_cached_records(&self, alias: &str) -> Result<Vec<CompactUsageRecord>, String> {
        let cache_path = self.usage_cache_path(alias)?;
        let file = match std::fs::File::open(&cache_path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("Failed to read cache for {alias}: {e}")),
        };
        Ok(std::io::BufReader::new(file)
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| serde_json::from_str::<CompactUsageRecord>(&line).ok())
            .collect())
    }

    /// Content stamp of a host's usage cache (mtime nanos ^ length), 0 when missing.
    pub fn cached_records_stamp(&self, alias: &str) -> u64 {
        self.cached_records_version(alias).0
    }

    /// `cached_records_stamp` and the file's mtime, from one stat.
    fn cached_records_version(&self, alias: &str) -> (u64, Option<SystemTime>) {
        let Some(meta) = self
            .usage_cache_path(alias)
            .ok()
            .and_then(|path| std::fs::metadata(path).ok())
        else {
            return (0, None);
        };
        let modified = meta.modified().ok();
        let mtime = modified
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as u64);
        (mtime ^ meta.len(), modified)
    }

    /// A host's cached records, parsed once and shared until the memo drops them.
    pub fn load_cached_records_shared(
        &self,
        alias: &str,
    ) -> Result<Arc<Vec<CompactUsageRecord>>, String> {
        self.load_cached_records_stamped(alias)
            .map(|cached| cached.records)
    }

    /// `load_cached_records_shared` plus the version those records were read
    /// at, so a caller keying work by content sees the same version it reads.
    pub fn load_cached_records_stamped(&self, alias: &str) -> Result<CachedRecords, String> {
        if let Some(hit) = self.records_memo.lock().unwrap().get(alias) {
            return Ok(hit.clone());
        }
        // Stat before reading: a rewrite in between leaves an older version
        // that the next revalidation drops, never a current one on older records.
        let (stamp, written_at) = self.cached_records_version(alias);
        let records = Arc::new(self.load_cached_records(alias)?);
        let cached = CachedRecords {
            stamp,
            written_at,
            index: Arc::new(RecordIndex::new(records.clone())),
            records,
        };
        self.records_memo
            .lock()
            .unwrap()
            .insert(alias.to_string(), cached.clone());
        Ok(cached)
    }

    /// `load_cached_records_shared`, indexed by time.
    pub fn load_record_index(&self, alias: &str) -> Result<Arc<RecordIndex>, String> {
        self.load_cached_records_stamped(alias)
            .map(|cached| cached.index)
    }

    /// Drop memoised records whose cache file was rewritten, created or removed
    /// since they were read, and all of them once the time zone changed: their
    /// local times were converted in the old one. Returns whether any were
    /// dropped.
    pub fn revalidate_records_memo(&self) -> bool {
        let zone = local_zone_stamp();
        let mut memo = self.records_memo.lock().unwrap();
        let before = memo.len();
        memo.retain(|alias, cached| {
            cached.index.zone == zone && self.cached_records_stamp(alias) == cached.stamp
        });
        memo.len() != before
    }

    /// Forget a host's memoised records (a manual sync just rewrote them).
    pub fn invalidate_records(&self, alias: &str) {
        self.records_memo.lock().unwrap().remove(alias);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(ts: &str, model: &str) -> CompactUsageRecord {
        CompactUsageRecord {
            ts: ts.to_string(),
            model: model.to_string(),
            input_tokens: 1,
            output_tokens: 1,
            cache_5m: 0,
            cache_1h: 0,
            cache_read: 0,
            speed: None,
            dedupe_key: None,
        }
    }

    #[test]
    fn merge_keeps_final_streamed_chunk() {
        let mut partial = rec("2026-01-01T00:00:00Z", "claude-sonnet-4");
        partial.dedupe_key = Some("msg_1:req_1".into());
        let mut fin = partial.clone();
        fin.output_tokens = 500;
        let mut cached = vec![partial.clone()];
        assert_eq!(merge_records(&mut cached, &[fin.clone()]), 1);
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].output_tokens, 500);
        // Re-seeing the partial chunk (another sync) must not downgrade or duplicate.
        assert_eq!(merge_records(&mut cached, &[partial]), 0);
        assert_eq!(cached[0].output_tokens, 500);
    }

    #[test]
    fn ssh_claude_cache_split_matches_local_parser() {
        let with_breakdown = r#"{"type":"assistant","timestamp":"2026-03-15T12:00:00+00:00","message":{"model":"claude-sonnet-4-6","usage":{"input_tokens":1,"output_tokens":2,"cache_creation_input_tokens":50,"cache_read_input_tokens":3,"cache_creation":{"ephemeral_5m_input_tokens":20,"ephemeral_1h_input_tokens":30}}}}"#;
        let r = parse_full_entry_to_compact(with_breakdown).unwrap();
        assert_eq!(r.cache_5m, 20);
        assert_eq!(r.cache_1h, 30);

        let no_breakdown = r#"{"type":"assistant","timestamp":"2026-03-15T12:00:00+00:00","message":{"model":"claude-sonnet-4-6","usage":{"input_tokens":1,"output_tokens":2,"cache_creation_input_tokens":50,"cache_read_input_tokens":3}}}"#;
        let r = parse_full_entry_to_compact(no_breakdown).unwrap();
        assert_eq!(
            r.cache_5m, 0,
            "missing breakdown must not dump all writes into 5m"
        );
        assert_eq!(r.cache_1h, 50);
    }

    #[test]
    fn last_sync_uses_max_remote_ts_not_local_clock() {
        let records = vec![
            rec("2026-03-15T12:00:00+00:00", "claude-sonnet-4-6"),
            rec("2026-03-15T12:00:05+00:00", "claude-opus-4-6"),
            rec("2026-03-15T13:00:00+00:00", "gpt-5.4"),
        ];
        let claude = max_remote_epoch(&records, crate::models::ModelFamily::Anthropic).unwrap();
        let expected = compact_ts_epoch("2026-03-15T12:00:05+00:00").unwrap();
        assert_eq!(claude, expected);
        assert_eq!(next_last_sync_epoch(None, claude), expected - 2);
        assert_eq!(
            next_last_sync_epoch(Some(expected + 100), claude),
            expected + 100
        );
    }

    #[test]
    fn cached_records_stamp_tracks_the_cache_file() {
        let tmp = tempfile::TempDir::new().unwrap();
        let mgr = SshCacheManager::new(tmp.path());
        assert_eq!(mgr.cached_records_stamp("host"), 0);

        let path = mgr.usage_cache_path("host").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "a\n").unwrap();
        let first = mgr.cached_records_stamp("host");
        assert_ne!(first, 0);
        assert_eq!(mgr.cached_records_stamp("host"), first);

        std::fs::write(&path, "a\nb\n").unwrap();
        assert_ne!(mgr.cached_records_stamp("host"), first);
    }

    fn jsonl(records: &[CompactUsageRecord]) -> String {
        records
            .iter()
            .map(|r| serde_json::to_string(r).unwrap() + "\n")
            .collect()
    }

    #[test]
    fn shared_records_are_reused_until_revalidated() {
        let tmp = tempfile::TempDir::new().unwrap();
        let mgr = SshCacheManager::new(tmp.path());
        let path = mgr.usage_cache_path("host").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let a = rec("2026-03-15T12:00:00+00:00", "claude-sonnet-4-6");
        let b = rec("2026-03-15T13:00:00+00:00", "claude-opus-4-6");
        std::fs::write(&path, jsonl(std::slice::from_ref(&a))).unwrap();

        let first = mgr.load_cached_records_shared("host").unwrap();
        assert_eq!(first.len(), 1);
        // Clones share the memo.
        let again = mgr.clone().load_cached_records_shared("host").unwrap();
        assert!(Arc::ptr_eq(&first, &again));

        // A sync's tmp+rename rewrite stays invisible until the next revalidation.
        let tmp_path = path.with_extension("jsonl.tmp");
        std::fs::write(&tmp_path, jsonl(&[a, b])).unwrap();
        std::fs::rename(&tmp_path, &path).unwrap();
        let still = mgr.load_cached_records_shared("host").unwrap();
        assert!(Arc::ptr_eq(&first, &still));

        assert!(mgr.revalidate_records_memo());
        let second = mgr.load_cached_records_shared("host").unwrap();
        assert_eq!(second.len(), 2);
        assert!(!mgr.revalidate_records_memo());
    }

    #[test]
    fn shared_records_of_a_missing_file_are_empty() {
        let tmp = tempfile::TempDir::new().unwrap();
        let mgr = SshCacheManager::new(tmp.path());
        assert!(mgr.load_cached_records_shared("host").unwrap().is_empty());
        // Still missing is not a change, or every sample would clear the caches.
        assert!(!mgr.revalidate_records_memo());

        // The first sync creating the file is.
        let path = mgr.usage_cache_path("host").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, jsonl(&[rec("2026-03-15T12:00:00+00:00", "gpt-5.4")])).unwrap();
        assert!(mgr.load_cached_records_shared("host").unwrap().is_empty());
        assert!(mgr.revalidate_records_memo());
        assert_eq!(mgr.load_cached_records_shared("host").unwrap().len(), 1);
    }

    #[test]
    fn invalidate_and_reset_drop_shared_records() {
        let tmp = tempfile::TempDir::new().unwrap();
        let mgr = SshCacheManager::new(tmp.path());
        let path = mgr.usage_cache_path("host").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, jsonl(&[rec("2026-03-15T12:00:00+00:00", "gpt-5.4")])).unwrap();

        let first = mgr.load_cached_records_shared("host").unwrap();
        mgr.invalidate_records("host");
        let reloaded = mgr.load_cached_records_shared("host").unwrap();
        assert!(!Arc::ptr_eq(&first, &reloaded));
        assert_eq!(reloaded.len(), 1);

        mgr.reset_all_caches();
        assert!(mgr.load_cached_records_shared("host").unwrap().is_empty());
    }

    #[test]
    fn only_failures_the_user_must_fix_are_permanent() {
        assert!(is_permanent_ssh_failure(
            "SSH command failed: Host key verification failed."
        ));
        for transient in [
            "SSH command failed: ssh: connect to host 10.0.0.1 port 22: Connection timed out",
            "SSH command failed: Connection closed by 10.0.0.1 port 22",
            // Offline or off the VPN, and a locked agent: they clear by themselves.
            "SSH command failed: ssh: Could not resolve hostname dukeserver: No such host is known.",
            "SSH command failed: user@host: Permission denied (publickey).",
        ] {
            assert!(!is_permanent_ssh_failure(transient), "{transient}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn per_host_timeout_bounds_a_hung_sync() {
        let start = tokio::time::Instant::now();
        let result = with_host_timeout(std::future::pending::<()>()).await;
        assert!(result.is_err());
        let waited = start.elapsed();
        assert!(waited >= std::time::Duration::from_secs(60));
        assert!(waited < std::time::Duration::from_secs(61));
    }
}
