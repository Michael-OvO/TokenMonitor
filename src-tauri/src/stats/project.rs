//! Per-project and per-session breakdown for Claude and Codex.
//!
//! A project is the git repository a session ran in (a worktree folds into its
//! main checkout), else the session's working directory. A session is one
//! conversation: subagent rows fold into the conversation that spawned them.

use crate::models::{ChartBucket, ChartSegment};
use crate::stats::subagent::AgentScope;
use crate::usage::parser::ParsedEntry;
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Sessions listed per project; the rest still count toward the project total.
const MAX_SESSIONS_PER_PROJECT: usize = 20;

/// What a log file says about its session, shared by every row it produced.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SessionMeta {
    pub cwd: Option<String>,
    pub title: Option<String>,
}

/// Give every row a parser read from one session file the file's session meta.
pub fn attach_session_meta(
    entries: &mut [ParsedEntry],
    cwd: Option<String>,
    title: Option<String>,
) {
    if cwd.is_none() && title.is_none() {
        return;
    }
    let meta = Arc::new(SessionMeta { cwd, title });
    for entry in entries {
        entry.session_meta = Some(meta.clone());
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionUsage {
    pub key: String,
    pub title: Option<String>,
    pub cost: f64,
    pub tokens: u64,
    pub subagent_cost: f64,
    pub last_active: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectUsage {
    /// Repository root or working directory; None for rows with no directory.
    pub path: Option<String>,
    pub name: String,
    pub cost: f64,
    pub tokens: u64,
    pub session_count: u32,
    pub sessions: Vec<SessionUsage>,
}

#[derive(Default)]
struct SessionAcc {
    cwd: Option<String>,
    title: Option<String>,
    cost: f64,
    tokens: u64,
    subagent_cost: f64,
    last_active: Option<DateTime<Local>>,
}

/// `entries` must be live session rows (archive rows carry no session).
/// `codex_titles` maps a Codex thread id to its name in `session_index.jsonl`.
pub fn aggregate_project_stats<'a>(
    entries: impl super::Rows<'a>,
    codex_titles: &HashMap<String, String>,
) -> Option<Vec<ProjectUsage>> {
    let mut sessions: rustc_hash::FxHashMap<&str, SessionAcc> = Default::default();
    let mut keys = crate::stats::change::ConversationKeys::default();
    for entry in entries.rows() {
        let acc = sessions.entry(keys.get(&entry.session_key).0).or_default();
        let cost = entry.cost_usd();
        acc.cost += cost;
        acc.tokens += entry.total_tokens();
        if entry.agent_scope == AgentScope::Subagent {
            acc.subagent_cost += cost;
        }
        acc.last_active = acc.last_active.max(Some(entry.timestamp));
        if let Some(meta) = &entry.session_meta {
            // The main conversation's directory and title win over a subagent's.
            let main = entry.agent_scope == AgentScope::Main;
            if meta.cwd.is_some() && (main || acc.cwd.is_none()) {
                acc.cwd.clone_from(&meta.cwd);
            }
            if meta.title.is_some() && (main || acc.title.is_none()) {
                acc.title.clone_from(&meta.title);
            }
        }
    }
    if sessions.is_empty() {
        return None;
    }

    let mut projects: HashMap<Option<PathBuf>, ProjectUsage> = HashMap::new();
    for (key, acc) in sessions {
        let root = acc.cwd.as_deref().map(project_root);
        let project = projects
            .entry(root.clone())
            .or_insert_with(|| ProjectUsage {
                path: root.as_ref().map(|r| r.to_string_lossy().into_owned()),
                name: root.as_deref().map(display_name).unwrap_or_default(),
                cost: 0.0,
                tokens: 0,
                session_count: 0,
                sessions: Vec::new(),
            });
        project.cost += acc.cost;
        project.tokens += acc.tokens;
        project.session_count += 1;
        let title = acc.title.or_else(|| {
            key.strip_prefix("codex:")
                .and_then(|id| codex_titles.get(id).cloned())
        });
        project.sessions.push(SessionUsage {
            key: key.to_string(),
            title,
            cost: acc.cost,
            tokens: acc.tokens,
            subagent_cost: acc.subagent_cost,
            last_active: acc.last_active.map(|t| t.to_rfc3339()).unwrap_or_default(),
        });
    }

    // Only "no project" (Cursor, Kimi, SSH rows): nothing to break down.
    if projects.keys().all(Option::is_none) {
        return None;
    }
    let mut projects: Vec<ProjectUsage> = projects.into_values().collect();
    for project in &mut projects {
        project.sessions.sort_by(|a, b| b.cost.total_cmp(&a.cost));
        project.sessions.truncate(MAX_SESSIONS_PER_PROJECT);
    }
    projects.sort_by(|a, b| b.cost.total_cmp(&a.cost));
    Some(projects)
}

/// Projects drawn by name in the chart; the rest share one "Other" segment.
const MAX_CHART_PROJECTS: usize = 7;

/// One row of the project chart: a log row, an archive row, or the share of
/// an archived hour its log rows don't cover.
#[derive(Clone, Copy)]
pub struct ChartRow<'a> {
    pub timestamp: DateTime<Local>,
    pub meta: Option<&'a Arc<SessionMeta>>,
    pub cost: f64,
    pub tokens: u64,
}

impl<'a> From<&'a ParsedEntry> for ChartRow<'a> {
    fn from(entry: &'a ParsedEntry) -> Self {
        ChartRow {
            timestamp: entry.timestamp,
            meta: entry.session_meta.as_ref(),
            cost: entry.cost_usd(),
            tokens: entry.total_tokens(),
        }
    }
}

/// Smaller cost differences are float noise, not a share to chart.
const COST_EPSILON: f64 = 1e-9;

/// The chart rows for one integration's archive rows. Archive rows carry no
/// session, so on their own every archived hour is "No project". Where the
/// hour's log rows are still on disk (`replaced`, the rows the archive stands
/// in for), they are charted by project instead, cell by cell (hour and
/// pricing model key, the key the archive rows are written under):
/// - what the archive row has beyond its log rows stays "No project";
/// - log rows that add up to more than the archive row are scaled down to it,
///   cost and tokens each, so the bars still sum to the model chart;
/// - an archive row with no log rows stays "No project";
/// - log rows with no archive row in their cell stay out, as they are out of
///   the model chart.
///
/// `archive_rows` are the integration's archive rows inside the period; the
/// `replaced` rows are taken whole, since the model chart counts a whole
/// archived hour even when the period ends inside it.
pub fn archived_hour_chart_rows<'a>(
    archive_rows: impl Iterator<Item = &'a ParsedEntry>,
    replaced: impl Iterator<Item = &'a ParsedEntry>,
    out: &mut Vec<ChartRow<'a>>,
) {
    use crate::usage::parser::entry_archive_hour;

    struct Cell<'a> {
        timestamp: DateTime<Local>,
        cost: f64,
        tokens: u64,
        live: Vec<ChartRow<'a>>,
    }
    let mut model_keys = ModelKeys::default();
    let mut cells: rustc_hash::FxHashMap<_, Cell> = Default::default();
    for row in archive_rows {
        let key = (entry_archive_hour(row), model_keys.id(&row.model));
        let cell = cells.entry(key).or_insert_with(|| Cell {
            timestamp: row.timestamp,
            cost: 0.0,
            tokens: 0,
            live: Vec::new(),
        });
        cell.cost += row.cost_usd();
        cell.tokens += row.total_tokens();
    }
    if cells.is_empty() {
        return;
    }
    for row in replaced {
        let key = (entry_archive_hour(row), model_keys.id(&row.model));
        let Some(cell) = cells.get_mut(&key) else {
            continue;
        };
        // One sum per session (and UTC offset, for the repeated DST hour).
        let meta = row.session_meta.as_ref();
        let offset = row.timestamp.offset().local_minus_utc();
        let same = |r: &&mut ChartRow| {
            r.meta.map(Arc::as_ptr) == meta.map(Arc::as_ptr)
                && r.timestamp.offset().local_minus_utc() == offset
        };
        match cell.live.iter_mut().find(same) {
            Some(sum) => {
                sum.cost += row.cost_usd();
                sum.tokens += row.total_tokens();
            }
            None => cell.live.push(ChartRow::from(row)),
        }
    }

    for cell in cells.into_values() {
        let mut leftover = ChartRow {
            timestamp: cell.timestamp,
            meta: None,
            cost: cell.cost,
            tokens: cell.tokens,
        };
        let mut live = cell.live;
        if !live.is_empty() {
            let live_cost: f64 = live.iter().map(|r| r.cost).sum();
            if live_cost > cell.cost + COST_EPSILON {
                let scale = cell.cost / live_cost;
                live.iter_mut().for_each(|r| r.cost *= scale);
                leftover.cost = 0.0;
            } else if cell.cost - live_cost > COST_EPSILON {
                leftover.cost = cell.cost - live_cost;
            } else {
                leftover.cost = 0.0;
            }
            let live_tokens: u64 = live.iter().map(|r| r.tokens).sum();
            if live_tokens > cell.tokens {
                scale_tokens(&mut live, live_tokens, cell.tokens);
                leftover.tokens = 0;
            } else {
                leftover.tokens = cell.tokens - live_tokens;
            }
        }
        out.append(&mut live);
        if leftover.cost > 0.0 || leftover.tokens > 0 {
            out.push(leftover);
        }
    }
}

/// Scale `rows` from `from` tokens in all down to `to`, handing the rounding
/// remainder to the largest row so the sum is exact.
fn scale_tokens(rows: &mut [ChartRow], from: u64, to: u64) {
    let Some(largest) = (0..rows.len()).max_by_key(|&i| rows[i].tokens) else {
        return;
    };
    let mut sum = 0;
    for row in rows.iter_mut() {
        row.tokens = (row.tokens as u128 * to as u128 / from as u128) as u64;
        sum += row.tokens;
    }
    rows[largest].tokens += to - sum;
}

/// Small ids for pricing model keys, so a cell key needs no string: one hash
/// of the raw name per row, and the pricing key is worked out once per name.
#[derive(Default)]
struct ModelKeys<'a> {
    by_name: rustc_hash::FxHashMap<&'a str, u32>,
    by_key: rustc_hash::FxHashMap<String, u32>,
}

impl<'a> ModelKeys<'a> {
    fn id(&mut self, model: &'a str) -> u32 {
        if let Some(&id) = self.by_name.get(model) {
            return id;
        }
        let next = self.by_key.len() as u32;
        let id = *self
            .by_key
            .entry(crate::models::pricing_model_key(model))
            .or_insert(next);
        self.by_name.insert(model, id);
        id
    }
}

/// The chart's time buckets split by project instead of model. Rows without
/// a working directory (Cursor, Kimi, archived hours no log rows cover) are
/// "No project". Segment keys are `project:<root>`, `project:none` and
/// `project:other`.
pub fn project_chart_buckets<'a>(
    rows: impl IntoIterator<Item = ChartRow<'a>>,
    period: &str,
) -> Vec<ChartBucket> {
    use crate::usage::device_aggregation::{
        bucket_key_for_local, bucket_label_for_key, local_hour_key,
    };
    // Rows come in runs of one hour and one session: sum them by local hour
    // and session metadata first, so each pair formats its bucket and looks
    // up its project once rather than once per row.
    let mut by_hour: rustc_hash::FxHashMap<_, ChartRow> = Default::default();
    for row in rows {
        let meta = row.meta.map_or(std::ptr::null(), Arc::as_ptr);
        let cell = by_hour
            .entry((local_hour_key(&row.timestamp), meta))
            .or_insert(ChartRow {
                cost: 0.0,
                tokens: 0,
                ..row
            });
        cell.cost += row.cost;
        cell.tokens += row.tokens;
    }
    // (bucket, project) → (cost, tokens), plus each project's period cost.
    let mut cells: HashMap<(String, Option<PathBuf>), (f64, u64)> = HashMap::new();
    let mut totals: HashMap<Option<PathBuf>, f64> = HashMap::new();
    for row in by_hour.into_values() {
        let (cost, tokens) = (row.cost, row.tokens);
        let root = row.meta.and_then(|m| m.cwd.as_deref()).map(project_root);
        let cell = cells
            .entry((bucket_key_for_local(&row.timestamp, period), root.clone()))
            .or_default();
        cell.0 += cost;
        cell.1 += tokens;
        *totals.entry(root).or_default() += cost;
    }
    let mut ranked: Vec<_> = totals.into_iter().filter(|(r, _)| r.is_some()).collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let named: HashMap<PathBuf, usize> = ranked
        .into_iter()
        .take(MAX_CHART_PROJECTS)
        .enumerate()
        .filter_map(|(rank, (root, _))| Some((root?, rank)))
        .collect();

    // segment key → (name, rank, cost, tokens), per bucket
    type Segments = HashMap<String, (String, usize, f64, u64)>;
    let mut buckets: HashMap<String, Segments> = HashMap::new();
    for ((bucket, root), (cost, tokens)) in cells {
        let (key, name, rank) = match root {
            Some(r) => match named.get(&r) {
                Some(&rank) => (format!("project:{}", r.display()), display_name(&r), rank),
                None => (
                    "project:other".into(),
                    "Other projects".into(),
                    MAX_CHART_PROJECTS,
                ),
            },
            None => (
                "project:none".into(),
                "No project".into(),
                MAX_CHART_PROJECTS + 1,
            ),
        };
        let seg = buckets
            .entry(bucket)
            .or_default()
            .entry(key)
            .or_insert((name, rank, 0.0, 0));
        seg.2 += cost;
        seg.3 += tokens;
    }

    let mut out: Vec<ChartBucket> = buckets
        .into_iter()
        .map(|(sort_key, segs)| {
            let mut segs: Vec<_> = segs.into_iter().collect();
            segs.sort_by_key(|(_, (_, rank, _, _))| *rank);
            ChartBucket {
                label: bucket_label_for_key(&sort_key, period),
                total: segs.iter().map(|(_, s)| s.2).sum(),
                segments: segs
                    .into_iter()
                    .map(|(model_key, (model, _, cost, tokens))| ChartSegment {
                        model,
                        model_key,
                        cost,
                        tokens,
                        pricing_available: true,
                    })
                    .collect(),
                sort_key,
            }
        })
        .collect();
    out.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));
    out
}

fn display_name(root: &Path) -> String {
    root.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.to_string_lossy().into_owned())
}

/// The repository root `cwd` belongs to, else `cwd` itself (also for paths
/// that only exist on a remote host). Reads `.git` and, for a worktree, its
/// `gitdir`/`commondir` pointers; never runs git.
// ponytail: cached for the process lifetime, so a repo created after the first
// lookup keeps its old grouping until restart.
fn project_root(cwd: &str) -> PathBuf {
    static CACHE: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(root) = cache.lock().ok().and_then(|c| c.get(cwd).cloned()) {
        return root;
    }
    let root = resolve_repo_root(Path::new(cwd)).unwrap_or_else(|| PathBuf::from(cwd));
    // One spelling per directory, so a worktree and its main checkout compare
    // equal. macOS rewrites `/var` to `/private/var`; Windows expands 8.3 names
    // (`RUNNER~1` → `runneradmin`). A missing directory keeps the recorded text.
    let root = std::fs::canonicalize(&root)
        .map(|p| strip_verbatim(&p))
        .unwrap_or(root);
    if let Ok(mut cache) = cache.lock() {
        cache.insert(cwd.to_string(), root.clone());
    }
    root
}

fn resolve_repo_root(cwd: &Path) -> Option<PathBuf> {
    for dir in cwd.ancestors().take(64) {
        let dotgit = dir.join(".git");
        if dotgit.is_dir() {
            return Some(dir.to_path_buf());
        }
        if dotgit.is_file() {
            // A worktree: `.git` reads `gitdir: <main>/.git/worktrees/<name>`,
            // whose `commondir` points back at `<main>/.git`.
            let text = std::fs::read_to_string(&dotgit).ok()?;
            let gitdir = dir.join(text.trim().strip_prefix("gitdir:")?.trim());
            let common = std::fs::read_to_string(gitdir.join("commondir"))
                .map(|c| normalize_lexical(&gitdir.join(c.trim())))
                .unwrap_or(gitdir);
            // `..` is collapsed in memory. A failed canonicalize would leave
            // that `..` in place, and a path ending in `..` has no file name,
            // so the worktree would not fold into the main repo.
            return match common.file_name() {
                Some(name) if name == ".git" => common.parent().map(Path::to_path_buf),
                _ => Some(dir.to_path_buf()),
            };
        }
    }
    None
}

/// Collapse `.` and `..` without reading the filesystem.
fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `canonicalize` on Windows returns `\\?\C:\…`; show the plain form.
fn strip_verbatim(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

/// Thread names from Codex's `session_index.jsonl`; a later rename wins.
pub fn read_codex_titles(index: &Path) -> HashMap<String, String> {
    #[derive(Deserialize)]
    struct Row {
        id: String,
        thread_name: String,
    }
    let Ok(text) = std::fs::read_to_string(index) else {
        return HashMap::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str::<Row>(line).ok())
        .map(|row| (row.id, row.thread_name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(session_key: &str, scope: AgentScope, meta: &Arc<SessionMeta>) -> ParsedEntry {
        ParsedEntry {
            timestamp: Local::now(),
            model: "claude-sonnet-4-5".into(),
            input_tokens: 1000,
            output_tokens: 100,
            cache_creation_5m_tokens: 0,
            cache_creation_1h_tokens: 0,
            cache_read_tokens: 0,
            web_search_requests: 0,
            billed_cost: None,
            unique_hash: None,
            session_key: session_key.into(),
            agent_scope: scope,
            session_meta: Some(meta.clone()),
        }
    }

    fn meta(cwd: &Path, title: Option<&str>) -> Arc<SessionMeta> {
        Arc::new(SessionMeta {
            cwd: Some(cwd.to_string_lossy().into_owned()),
            title: title.map(str::to_string),
        })
    }

    #[test]
    fn groups_worktrees_and_subagents_into_project_and_session() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("repo");
        let wt = dir.path().join("wt");
        std::fs::create_dir_all(main.join(".git/worktrees/wt")).unwrap();
        std::fs::create_dir_all(main.join("sub")).unwrap();
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(main.join(".git/worktrees/wt/commondir"), "../..\n").unwrap();
        let gitdir = main.join(".git/worktrees/wt");
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();

        let a = meta(&main.join("sub"), Some("Fix bug"));
        let a_sub = meta(&main.join("sub"), None);
        let b = meta(&wt, None);
        let entries = vec![
            entry("claude:a:main", AgentScope::Main, &a),
            entry("claude:a:subagent:x", AgentScope::Subagent, &a_sub),
            entry("codex:b", AgentScope::Main, &b),
        ];
        let titles = HashMap::from([("b".to_string(), "Codex task".to_string())]);

        let projects = aggregate_project_stats(&entries, &titles).unwrap();
        assert_eq!(projects.len(), 1, "worktree folds into its main repo");
        let p = &projects[0];
        assert_eq!(p.name, "repo");
        assert_eq!(p.session_count, 2, "subagent folds into its conversation");
        let a = p.sessions.iter().find(|s| s.key == "claude:a").unwrap();
        assert_eq!(a.title.as_deref(), Some("Fix bug"));
        assert!(a.subagent_cost > 0.0 && a.subagent_cost < a.cost);
        let b = p.sessions.iter().find(|s| s.key == "codex:b").unwrap();
        assert_eq!(b.title.as_deref(), Some("Codex task"));
    }

    /// Another spelling of the main checkout (symlink, or a Windows junction)
    /// and a worktree whose `gitdir` is the canonical path are one project.
    #[test]
    fn worktree_folds_into_main_repo_seen_through_another_path() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("repo");
        let via = dir.path().join("via");
        let wt = dir.path().join("wt");
        std::fs::create_dir_all(main.join(".git/worktrees/wt")).unwrap();
        std::fs::create_dir_all(main.join("sub")).unwrap();
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(main.join(".git/worktrees/wt/commondir"), "../..\n").unwrap();
        let gitdir =
            strip_verbatim(&std::fs::canonicalize(main.join(".git/worktrees/wt")).unwrap());
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        link_dir(&main, &via);

        let entries = vec![
            entry(
                "claude:direct:main",
                AgentScope::Main,
                &meta(&main.join("sub"), None),
            ),
            entry(
                "claude:via:main",
                AgentScope::Main,
                &meta(&via.join("sub"), None),
            ),
            entry("codex:wt", AgentScope::Main, &meta(&wt, None)),
        ];
        let projects = aggregate_project_stats(&entries, &HashMap::new()).unwrap();
        assert_eq!(
            projects.len(),
            1,
            "symlink and worktree share the main repo"
        );
        assert_eq!(projects[0].name, "repo");
        assert_eq!(projects[0].session_count, 3);
    }

    fn link_dir(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        {
            // A directory symlink needs admin; a junction does not, and
            // `canonicalize` still follows it to the real checkout.
            let output = std::process::Command::new("cmd")
                .arg("/C")
                .arg("mklink")
                .arg("/J")
                .arg(link)
                .arg(target)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "create junction: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    #[test]
    fn missing_directory_falls_back_to_cwd_and_no_meta_to_unassigned() {
        let remote = meta(Path::new("/nonexistent/host/proj"), None);
        let mut bare = entry("ssh:box", AgentScope::Main, &remote);
        bare.session_meta = None;
        let entries = vec![entry("claude:r:main", AgentScope::Main, &remote), bare];
        let projects = aggregate_project_stats(&entries, &HashMap::new()).unwrap();
        assert!(projects.iter().any(|p| p.name == "proj"));
        assert!(projects.iter().any(|p| p.path.is_none()));
    }

    #[test]
    fn chart_buckets_split_each_day_by_project() {
        let a = meta(Path::new("/nonexistent/alpha"), None);
        let b = meta(Path::new("/nonexistent/beta"), None);
        let mut archived = entry("archive:local", AgentScope::Main, &a);
        archived.session_meta = None;
        let entries = [
            entry("claude:1:main", AgentScope::Main, &a),
            entry("claude:1:main", AgentScope::Main, &a),
            entry("codex:2", AgentScope::Main, &b),
            archived,
        ];
        let buckets = project_chart_buckets(entries.iter().map(ChartRow::from), "month");
        assert_eq!(buckets.len(), 1, "all rows are today");
        let segs: Vec<_> = buckets[0]
            .segments
            .iter()
            .map(|s| s.model.as_str())
            .collect();
        assert_eq!(
            segs,
            ["alpha", "beta", "No project"],
            "costliest first, no project last"
        );
        assert_eq!(buckets[0].segments[0].tokens, 2 * 1100);
        assert_eq!(
            buckets[0].segments[0].model_key,
            "project:/nonexistent/alpha"
        );
        let sum: f64 = buckets[0].segments.iter().map(|s| s.cost).sum();
        assert!((buckets[0].total - sum).abs() < 1e-9);
    }

    #[test]
    fn reads_latest_codex_thread_name() {
        let dir = tempfile::tempdir().unwrap();
        let index = dir.path().join("session_index.jsonl");
        std::fs::write(
            &index,
            "{\"id\":\"t1\",\"thread_name\":\"Old\",\"updated_at\":\"x\"}\nnot json\n{\"id\":\"t1\",\"thread_name\":\"New\"}\n",
        )
        .unwrap();
        assert_eq!(read_codex_titles(&index)["t1"], "New");
    }

    fn at(hour: u32, minute: u32) -> DateTime<Local> {
        use chrono::TimeZone;
        Local
            .with_ymd_and_hms(2026, 1, 15, hour, minute, 0)
            .single()
            .unwrap()
    }

    fn row(
        ts: DateTime<Local>,
        model: &str,
        tokens: u64,
        session_key: &str,
        meta: Option<&Arc<SessionMeta>>,
    ) -> ParsedEntry {
        ParsedEntry {
            timestamp: ts,
            model: model.into(),
            input_tokens: tokens,
            output_tokens: 0,
            cache_creation_5m_tokens: 0,
            cache_creation_1h_tokens: 0,
            cache_read_tokens: 0,
            web_search_requests: 0,
            billed_cost: None,
            unique_hash: None,
            session_key: session_key.into(),
            agent_scope: AgentScope::Main,
            session_meta: meta.cloned(),
        }
    }

    fn archive(ts: DateTime<Local>, model: &str, tokens: u64) -> ParsedEntry {
        row(ts, model, tokens, "archive:local:claude", None)
    }

    /// (cost, tokens) per project name, `None` for "No project".
    fn by_project(rows: &[ChartRow]) -> HashMap<Option<String>, (f64, u64)> {
        let mut out: HashMap<Option<String>, (f64, u64)> = HashMap::new();
        for r in rows {
            let name = r.meta.and_then(|m| m.cwd.clone());
            let cell = out.entry(name).or_default();
            cell.0 += r.cost;
            cell.1 += r.tokens;
        }
        out
    }

    fn totals(rows: &[ChartRow]) -> (f64, u64) {
        (
            rows.iter().map(|r| r.cost).sum(),
            rows.iter().map(|r| r.tokens).sum(),
        )
    }

    fn swap<'a>(archived: &'a [ParsedEntry], live: &'a [ParsedEntry]) -> Vec<ChartRow<'a>> {
        let mut out = Vec::new();
        archived_hour_chart_rows(archived.iter(), live.iter(), &mut out);
        out
    }

    fn assert_cost_eq(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    const SONNET: &str = "claude-sonnet-4-5";

    #[test]
    fn archived_hour_with_all_its_logs_is_charted_by_project() {
        let a = meta(Path::new("/nonexistent/alpha"), None);
        let b = meta(Path::new("/nonexistent/beta"), None);
        let archived = [archive(at(10, 0), SONNET, 3000)];
        let live = [
            row(at(10, 5), SONNET, 1000, "claude:1:main", Some(&a)),
            row(at(10, 6), SONNET, 1000, "claude:1:main", Some(&a)),
            row(at(10, 30), SONNET, 1000, "claude:2:main", Some(&b)),
        ];
        let rows = swap(&archived, &live);
        let projects = by_project(&rows);
        assert_eq!(projects.len(), 2, "no \"No project\" share: {projects:?}");
        assert_eq!(projects[&Some("/nonexistent/alpha".into())].1, 2000);
        assert_eq!(projects[&Some("/nonexistent/beta".into())].1, 1000);
        let (cost, tokens) = totals(&rows);
        assert_cost_eq(cost, archived[0].cost_usd());
        assert_eq!(tokens, 3000);
    }

    #[test]
    fn deleted_logs_leave_their_share_as_no_project() {
        let a = meta(Path::new("/nonexistent/alpha"), None);
        let archived = [archive(at(10, 0), SONNET, 4000)];
        let live = [row(at(10, 5), SONNET, 1000, "claude:1:main", Some(&a))];
        let rows = swap(&archived, &live);
        let projects = by_project(&rows);
        assert_eq!(projects[&None].1, 3000);
        assert_cost_eq(
            projects[&None].0,
            archived[0].cost_usd() - live[0].cost_usd(),
        );
        let (cost, tokens) = totals(&rows);
        assert_cost_eq(cost, archived[0].cost_usd());
        assert_eq!(tokens, 4000);
    }

    #[test]
    fn archived_hour_without_logs_stays_no_project() {
        let archived = [archive(at(10, 0), SONNET, 4000)];
        let rows = swap(&archived, &[]);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].meta.is_none());
        assert_eq!(rows[0].tokens, 4000);
        assert_cost_eq(rows[0].cost, archived[0].cost_usd());
    }

    #[test]
    fn replaced_logs_with_no_archive_row_for_their_model_stay_out() {
        // The archive replaced them (their hour is archived), but no archive
        // row stands for their model, so the model chart doesn't count them.
        let a = meta(Path::new("/nonexistent/alpha"), None);
        let archived = [archive(at(10, 0), SONNET, 1000)];
        let live = [
            row(at(10, 5), SONNET, 1000, "claude:1:main", Some(&a)),
            row(
                at(10, 6),
                "claude-opus-4-6",
                5000,
                "claude:1:main",
                Some(&a),
            ),
            row(at(11, 6), SONNET, 5000, "claude:1:main", Some(&a)),
        ];
        let rows = swap(&archived, &live);
        assert_eq!(totals(&rows).1, 1000);
        assert_eq!(by_project(&rows).len(), 1);
    }

    #[test]
    fn logs_above_the_archive_are_scaled_down_to_it() {
        let a = meta(Path::new("/nonexistent/alpha"), None);
        let b = meta(Path::new("/nonexistent/beta"), None);
        let archived = [archive(at(10, 0), SONNET, 2000)];
        let live = [
            row(at(10, 5), SONNET, 2000, "claude:1:main", Some(&a)),
            row(at(10, 6), SONNET, 1000, "claude:2:main", Some(&b)),
        ];
        let rows = swap(&archived, &live);
        let projects = by_project(&rows);
        assert!(!projects.contains_key(&None));
        // 2/3 and 1/3 of the archive, the rounding remainder to the largest.
        assert_eq!(projects[&Some("/nonexistent/alpha".into())].1, 1334);
        assert_eq!(projects[&Some("/nonexistent/beta".into())].1, 666);
        let (cost, tokens) = totals(&rows);
        assert_cost_eq(cost, archived[0].cost_usd());
        assert_eq!(tokens, 2000);
    }

    #[test]
    fn cost_and_tokens_differences_are_settled_separately() {
        // Cost above the archive (a billed amount lower than the log rows'),
        // tokens below it: cost is scaled down, the token gap is "No project".
        let a = meta(Path::new("/nonexistent/alpha"), None);
        let mut archived = archive(at(10, 0), SONNET, 3000);
        let live = [row(at(10, 5), SONNET, 1000, "claude:1:main", Some(&a))];
        archived.billed_cost = Some(live[0].cost_usd() / 2.0);
        let archived = [archived];
        let rows = swap(&archived, &live);
        let projects = by_project(&rows);
        assert_cost_eq(
            projects[&Some("/nonexistent/alpha".into())].0,
            live[0].cost_usd() / 2.0,
        );
        assert_eq!(projects[&None], (0.0, 2000));
        let (cost, tokens) = totals(&rows);
        assert_cost_eq(cost, archived[0].cost_usd());
        assert_eq!(tokens, 3000);
    }

    #[test]
    fn fast_and_standard_archive_rows_each_keep_their_own_logs() {
        // One hour, two archive rows (the archive keys on the pricing model,
        // speed included) whose display model is the same.
        let a = meta(Path::new("/nonexistent/alpha"), None);
        let b = meta(Path::new("/nonexistent/beta"), None);
        let archived = [
            archive(at(10, 0), "claude-opus-4-6", 1000),
            archive(at(10, 0), "claude-opus-4-6-fast", 1000),
        ];
        let live = [
            row(
                at(10, 5),
                "claude-opus-4-6",
                1000,
                "claude:1:main",
                Some(&a),
            ),
            row(
                at(10, 6),
                "claude-opus-4-6-fast",
                1000,
                "claude:2:main",
                Some(&b),
            ),
        ];
        let rows = swap(&archived, &live);
        let projects = by_project(&rows);
        assert!(!projects.contains_key(&None), "{projects:?}");
        assert_eq!(projects[&Some("/nonexistent/alpha".into())].1, 1000);
        assert_eq!(projects[&Some("/nonexistent/beta".into())].1, 1000);
        let (cost, tokens) = totals(&rows);
        assert_cost_eq(cost, archived[0].cost_usd() + archived[1].cost_usd());
        assert_eq!(tokens, 2000);

        // Each speed is settled against its own archive row: the standard
        // logs above theirs are scaled down, the deleted fast logs' row stays
        // "No project" (one cell for both would have let the one cover the
        // other).
        let live = [row(
            at(10, 5),
            "claude-opus-4-6",
            2000,
            "claude:1:main",
            Some(&a),
        )];
        let projects = by_project(&swap(&archived, &live));
        assert_eq!(projects[&Some("/nonexistent/alpha".into())].1, 1000);
        assert_eq!(projects[&None].1, 1000);
    }

    #[test]
    fn an_unpriced_model_keeps_its_token_leftover() {
        let a = meta(Path::new("/nonexistent/alpha"), None);
        let model = "no-such-model-for-pricing";
        let archived = [archive(at(10, 0), model, 3000)];
        let live = [row(at(10, 5), model, 1000, "claude:1:main", Some(&a))];
        assert_eq!(archived[0].cost_usd(), 0.0);
        let rows = swap(&archived, &live);
        assert_eq!(by_project(&rows)[&None], (0.0, 2000));
        assert_eq!(totals(&rows).1, 3000);
    }

    #[test]
    fn archive_rows_of_one_cell_are_summed_before_their_logs_stand_in() {
        let a = meta(Path::new("/nonexistent/alpha"), None);
        let archived = [
            archive(at(10, 0), SONNET, 1000),
            archive(at(10, 0), SONNET, 2000),
        ];
        let live = [row(at(10, 5), SONNET, 3000, "claude:1:main", Some(&a))];
        let rows = swap(&archived, &live);
        let projects = by_project(&rows);
        assert_eq!(projects.len(), 1, "{projects:?}");
        let (cost, tokens) = totals(&rows);
        assert_cost_eq(cost, archived[0].cost_usd() + archived[1].cost_usd());
        assert_eq!(tokens, 3000);
    }

    #[test]
    fn replaced_logs_count_for_the_whole_archived_hour() {
        // A period can end inside an archived hour: the model chart still
        // counts the whole archive row, so the whole hour's logs stand in.
        let a = meta(Path::new("/nonexistent/alpha"), None);
        let archived = [archive(at(11, 0), SONNET, 2000)];
        let live = [
            row(at(11, 10), SONNET, 1000, "claude:1:main", Some(&a)),
            row(at(11, 50), SONNET, 1000, "claude:1:main", Some(&a)),
        ];
        let rows = swap(&archived, &live);
        assert_eq!(by_project(&rows).len(), 1);
        assert_eq!(totals(&rows).1, 2000);
        // An archive row the period left out takes its logs with it.
        assert!(swap(&[], &live).is_empty());
    }
}
