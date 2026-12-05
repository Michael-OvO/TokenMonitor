//! Parsed session files kept on disk between launches.
//!
//! A year of Claude Code logs runs to gigabytes, nearly all of it file
//! contents carried in tool results; the rows the app keeps from them are a
//! few tens of megabytes. Without this store every launch re-read all of it
//! on the first long view. A file's rows and change events are stored under
//! its path, at the size and modification time it was parsed at, and are used
//! again only while both still match. Only files that have gone quiet are
//! written, so the logs being appended to never churn the store.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local};
use rusqlite::{params, Connection, OptionalExtension};

use super::parser::{Interner, ParsedEntry};
use crate::stats::change::{ChangeEventKind, FileCategory, ParsedChangeEvent};
use crate::stats::project::SessionMeta;
use crate::stats::subagent::AgentScope;

/// Bump when a parser's output for the same file changes, or the encoding
/// does: every stored file is then parsed again once.
const FORMAT_VERSION: u32 = 1;

/// A file is stored once it has gone this long without a write.
pub(crate) const QUIET_FOR: Duration = Duration::from_secs(10 * 60);

/// One file's parse, as the store hands it back.
pub(crate) struct StoredParse {
    pub entries: Vec<ParsedEntry>,
    pub change_events: Vec<ParsedChangeEvent>,
}

/// The size and modification time a file was parsed at.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub len: u64,
    pub modified: SystemTime,
}

/// A freshly parsed file to store: path, stamp, rows and change events.
pub(crate) type ToSave = (PathBuf, Stamp, Arc<[ParsedEntry]>, Arc<[ParsedChangeEvent]>);

#[derive(Clone)]
pub(crate) struct ParseStore {
    conn: Arc<Mutex<Connection>>,
}

impl ParseStore {
    /// Opens (or creates) the store at `path`. A store written by another
    /// format version is emptied. Paths whose files are gone are dropped in
    /// the background.
    pub(crate) fn open(path: &Path) -> Option<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).ok()?;
        }
        let conn = Connection::open(path)
            .or_else(|_| {
                // An unreadable store is only a cache: start it over.
                std::fs::remove_file(path).ok();
                Connection::open(path)
            })
            .ok()?;
        let store = Self::init(conn)?;
        let pruner = store.clone();
        std::thread::Builder::new()
            .name("parse-store-prune".into())
            .spawn(move || pruner.prune_missing())
            .ok();
        Some(store)
    }

    fn init(conn: Connection) -> Option<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS files (
                 path TEXT PRIMARY KEY,
                 len INTEGER NOT NULL,
                 modified_ns INTEGER NOT NULL,
                 body BLOB NOT NULL
             );",
        )
        .ok()?;
        let version: Option<i64> = conn
            .query_row("SELECT value FROM meta WHERE key = 'format'", [], |r| {
                r.get(0)
            })
            .optional()
            .ok()?;
        if version != Some(FORMAT_VERSION as i64) {
            conn.execute_batch("DELETE FROM files;").ok()?;
            conn.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('format', ?1)",
                params![FORMAT_VERSION as i64],
            )
            .ok()?;
        }
        Some(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    #[cfg(test)]
    pub(crate) fn open_in_memory() -> Option<Self> {
        Self::init(Connection::open_in_memory().ok()?)
    }

    /// The stored bodies of those `files` still at the stamp they were
    /// stored at, by index into `files`. Decode them with [`decode`].
    pub(crate) fn lookup(&self, files: &[(&Path, Stamp)]) -> Vec<(usize, Vec<u8>)> {
        let Ok(conn) = self.conn.lock() else {
            return Vec::new();
        };
        let Ok(mut query) =
            conn.prepare_cached("SELECT len, modified_ns, body FROM files WHERE path = ?1")
        else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for (i, (path, stamp)) in files.iter().enumerate() {
            let Some(key) = path.to_str() else { continue };
            let row = query
                .query_row(params![key], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Vec<u8>>(2)?,
                    ))
                })
                .optional();
            if let Ok(Some((len, modified_ns, body))) = row {
                if len as u64 == stamp.len && Some(modified_ns) == nanos(stamp.modified) {
                    found.push((i, body));
                }
            }
        }
        found
    }

    /// Stores each file's parse at its stamp, replacing what was there.
    pub(crate) fn save(&self, files: &[(PathBuf, Stamp, Vec<u8>)]) {
        if files.is_empty() {
            return;
        }
        let Ok(mut conn) = self.conn.lock() else {
            return;
        };
        let Ok(tx) = conn.transaction() else { return };
        {
            let Ok(mut insert) = tx.prepare_cached(
                "INSERT OR REPLACE INTO files (path, len, modified_ns, body) VALUES (?1, ?2, ?3, ?4)",
            ) else {
                return;
            };
            for (path, stamp, body) in files {
                let (Some(key), Some(modified_ns)) = (path.to_str(), nanos(stamp.modified)) else {
                    continue;
                };
                insert
                    .execute(params![key, stamp.len as i64, modified_ns, body])
                    .ok();
            }
        }
        tx.commit().ok();
    }

    /// Encodes and stores `files` on a thread of their own, off the path of
    /// the query that parsed them: the next launch is what reads them.
    pub(crate) fn save_in_background(&self, files: Vec<ToSave>) {
        if files.is_empty() {
            return;
        }
        let store = self.clone();
        std::thread::Builder::new()
            .name("parse-store-save".into())
            .spawn(move || {
                use rayon::prelude::*;
                let bodies: Vec<_> = files
                    .into_par_iter()
                    .map(|(path, stamp, entries, events)| {
                        let body = encode(&entries, &events);
                        (path, stamp, body)
                    })
                    .collect();
                store.save(&bodies);
            })
            .ok();
    }

    /// Empties the store (the user's cache reset).
    pub(crate) fn clear(&self) {
        if let Ok(conn) = self.conn.lock() {
            conn.execute_batch("DELETE FROM files;").ok();
        }
    }

    /// Drops the files that no longer exist: a session log Claude Code
    /// cleaned up would otherwise stay stored for good.
    fn prune_missing(&self) {
        let paths: Vec<String> = match self.conn.lock() {
            Ok(conn) => conn
                .prepare("SELECT path FROM files")
                .and_then(|mut q| {
                    q.query_map([], |r| r.get::<_, String>(0))
                        .map(|rows| rows.flatten().collect())
                })
                .unwrap_or_default(),
            Err(_) => return,
        };
        let gone: Vec<String> = paths
            .into_iter()
            .filter(|p| !Path::new(p).exists())
            .collect();
        if gone.is_empty() {
            return;
        }
        if let Ok(mut conn) = self.conn.lock() {
            if let Ok(tx) = conn.transaction() {
                for path in &gone {
                    tx.execute("DELETE FROM files WHERE path = ?1", params![path])
                        .ok();
                }
                tx.commit().ok();
            }
        }
    }
}

fn nanos(time: SystemTime) -> Option<i64> {
    i64::try_from(time.duration_since(UNIX_EPOCH).ok()?.as_nanos()).ok()
}

/// Whether a file last written at `modified` has gone quiet by `now`.
pub(crate) fn is_quiet(modified: SystemTime, now: SystemTime) -> bool {
    now.duration_since(modified)
        .is_ok_and(|age| age >= QUIET_FOR)
}

// ── Encoding ────────────────────────────────────────────────────────────────
//
// A body is a string table, a session-meta table, then the rows and change
// events, every integer a LEB128 varint. Rows name their strings and meta by
// index, so a file's rows share one copy of each on the way back in, as the
// parsers' interning gives them.

#[derive(Default)]
struct Strings<'a> {
    order: Vec<&'a str>,
    index: rustc_hash::FxHashMap<&'a str, u64>,
}

impl<'a> Strings<'a> {
    fn id(&mut self, s: &'a str) -> u64 {
        if let Some(&i) = self.index.get(s) {
            return i;
        }
        let i = self.order.len() as u64;
        self.order.push(s);
        self.index.insert(s, i);
        i
    }
}

fn put_u(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn put_i(out: &mut Vec<u8>, v: i64) {
    put_u(out, ((v << 1) ^ (v >> 63)) as u64);
}

fn put_opt(out: &mut Vec<u8>, v: Option<u64>) {
    put_u(out, v.map_or(0, |v| v + 1));
}

fn put_time(out: &mut Vec<u8>, t: &DateTime<Local>) {
    put_i(out, t.timestamp());
    put_u(out, t.timestamp_subsec_nanos() as u64);
}

fn scope_code(scope: AgentScope) -> u64 {
    match scope {
        AgentScope::Main => 0,
        AgentScope::Subagent => 1,
    }
}

/// One file's rows and change events as a store body.
pub(crate) fn encode(entries: &[ParsedEntry], change_events: &[ParsedChangeEvent]) -> Vec<u8> {
    let mut strings = Strings::default();
    let mut metas: Vec<&SessionMeta> = Vec::new();
    let mut meta_ids: rustc_hash::FxHashMap<*const SessionMeta, u64> = Default::default();
    let mut rows = Vec::with_capacity(entries.len() * 24);
    put_u(&mut rows, entries.len() as u64);
    for e in entries {
        put_time(&mut rows, &e.timestamp);
        put_u(&mut rows, strings.id(&e.model));
        for v in [
            e.input_tokens,
            e.output_tokens,
            e.cache_creation_5m_tokens,
            e.cache_creation_1h_tokens,
            e.cache_read_tokens,
            e.web_search_requests,
        ] {
            put_u(&mut rows, v);
        }
        match e.billed_cost {
            Some(cost) => {
                rows.push(1);
                rows.extend_from_slice(&cost.to_le_bytes());
            }
            None => rows.push(0),
        }
        let hash = e.unique_hash.as_deref().map(|h| strings.id(h));
        put_opt(&mut rows, hash);
        put_u(&mut rows, strings.id(&e.session_key));
        put_u(&mut rows, scope_code(e.agent_scope));
        let meta = e.session_meta.as_ref().map(|m| {
            *meta_ids.entry(Arc::as_ptr(m)).or_insert_with(|| {
                metas.push(m);
                metas.len() as u64 - 1
            })
        });
        put_opt(&mut rows, meta);
    }
    put_u(&mut rows, change_events.len() as u64);
    for ev in change_events {
        put_time(&mut rows, &ev.timestamp);
        put_u(&mut rows, strings.id(&ev.model));
        put_u(&mut rows, strings.id(&ev.provider));
        put_u(&mut rows, strings.id(&ev.path));
        put_u(
            &mut rows,
            match ev.kind {
                ChangeEventKind::PatchEdit => 0,
                ChangeEventKind::FullWrite => 1,
            },
        );
        put_u(&mut rows, ev.added_lines);
        put_u(&mut rows, ev.removed_lines);
        put_u(
            &mut rows,
            match ev.category {
                FileCategory::Code => 0,
                FileCategory::Docs => 1,
                FileCategory::Config => 2,
                FileCategory::Other => 3,
            },
        );
        let key = ev.dedupe_key.as_deref().map(|k| strings.id(k));
        put_opt(&mut rows, key);
        put_u(&mut rows, scope_code(ev.agent_scope));
        put_u(&mut rows, strings.id(&ev.session_key));
    }

    let mut out = Vec::with_capacity(rows.len() + strings.order.len() * 32);
    put_u(&mut out, strings.order.len() as u64);
    for s in &strings.order {
        put_u(&mut out, s.len() as u64);
        out.extend_from_slice(s.as_bytes());
    }
    let meta_strings = |out: &mut Vec<u8>, s: &Option<String>| match s {
        Some(s) => {
            put_u(out, s.len() as u64 + 1);
            out.extend_from_slice(s.as_bytes());
        }
        None => put_u(out, 0),
    };
    put_u(&mut out, metas.len() as u64);
    for m in &metas {
        meta_strings(&mut out, &m.cwd);
        meta_strings(&mut out, &m.title);
    }
    out.extend_from_slice(&rows);
    out
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn u(&mut self) -> Option<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = *self.bytes.get(self.at)?;
            self.at += 1;
            v |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }

    fn i(&mut self) -> Option<i64> {
        let v = self.u()?;
        Some(((v >> 1) as i64) ^ -((v & 1) as i64))
    }

    fn opt(&mut self) -> Option<Option<u64>> {
        Some(self.u()?.checked_sub(1))
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let slice = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(slice)
    }

    fn str(&mut self, n: usize) -> Option<&'a str> {
        std::str::from_utf8(self.take(n)?).ok()
    }

    fn time(&mut self) -> Option<DateTime<Local>> {
        let secs = self.i()?;
        let nanos = u32::try_from(self.u()?).ok()?;
        Some(DateTime::from_timestamp(secs, nanos)?.with_timezone(&Local))
    }

    fn scope(&mut self) -> Option<AgentScope> {
        match self.u()? {
            0 => Some(AgentScope::Main),
            1 => Some(AgentScope::Subagent),
            _ => None,
        }
    }
}

/// A store body back as rows and change events; `None` if it is damaged.
pub(crate) fn decode(body: &[u8]) -> Option<StoredParse> {
    let mut r = Reader { bytes: body, at: 0 };
    let mut interned = Interner::default();
    let n = r.u()? as usize;
    let mut strings: Vec<Arc<str>> = Vec::with_capacity(n.min(body.len()));
    for _ in 0..n {
        let len = r.u()? as usize;
        strings.push(interned.get(r.str(len)?));
    }
    let string = |i: u64| strings.get(i as usize).cloned();
    let n = r.u()? as usize;
    let mut metas: Vec<Arc<SessionMeta>> = Vec::with_capacity(n.min(body.len()));
    for _ in 0..n {
        let field = |r: &mut Reader| -> Option<Option<String>> {
            match r.u()? {
                0 => Some(None),
                len => Some(Some(r.str(len as usize - 1)?.to_string())),
            }
        };
        let cwd = field(&mut r)?;
        let title = field(&mut r)?;
        metas.push(Arc::new(SessionMeta { cwd, title }));
    }

    let n = r.u()? as usize;
    let mut entries = Vec::with_capacity(n.min(body.len()));
    for _ in 0..n {
        let timestamp = r.time()?;
        let model = string(r.u()?)?;
        let mut tokens = [0u64; 6];
        for t in &mut tokens {
            *t = r.u()?;
        }
        let billed_cost = match *r.take(1)?.first()? {
            0 => None,
            _ => Some(f64::from_le_bytes(r.take(8)?.try_into().ok()?)),
        };
        let unique_hash = match r.opt()? {
            Some(i) => Some(string(i)?),
            None => None,
        };
        let session_key = string(r.u()?)?;
        let agent_scope = r.scope()?;
        let session_meta = match r.opt()? {
            Some(i) => Some(metas.get(i as usize)?.clone()),
            None => None,
        };
        entries.push(ParsedEntry {
            timestamp,
            model,
            input_tokens: tokens[0],
            output_tokens: tokens[1],
            cache_creation_5m_tokens: tokens[2],
            cache_creation_1h_tokens: tokens[3],
            cache_read_tokens: tokens[4],
            web_search_requests: tokens[5],
            billed_cost,
            unique_hash,
            session_key,
            agent_scope,
            session_meta,
        });
    }

    let n = r.u()? as usize;
    let mut change_events = Vec::with_capacity(n.min(body.len()));
    for _ in 0..n {
        let timestamp = r.time()?;
        let model = string(r.u()?)?.to_string();
        let provider = string(r.u()?)?.to_string();
        let path = string(r.u()?)?.to_string();
        let kind = match r.u()? {
            0 => ChangeEventKind::PatchEdit,
            1 => ChangeEventKind::FullWrite,
            _ => return None,
        };
        let added_lines = r.u()?;
        let removed_lines = r.u()?;
        let category = match r.u()? {
            0 => FileCategory::Code,
            1 => FileCategory::Docs,
            2 => FileCategory::Config,
            3 => FileCategory::Other,
            _ => return None,
        };
        let dedupe_key = match r.opt()? {
            Some(i) => Some(string(i)?.to_string()),
            None => None,
        };
        let agent_scope = r.scope()?;
        let session_key = string(r.u()?)?.to_string();
        change_events.push(ParsedChangeEvent {
            timestamp,
            model,
            provider,
            path,
            kind,
            added_lines,
            removed_lines,
            category,
            dedupe_key,
            agent_scope,
            session_key,
        });
    }
    (r.at == body.len()).then_some(StoredParse {
        entries,
        change_events,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(model: &str, session: &str, meta: Option<Arc<SessionMeta>>) -> ParsedEntry {
        ParsedEntry {
            timestamp: DateTime::parse_from_rfc3339("2026-03-21T10:00:00.123456789+00:00")
                .unwrap()
                .with_timezone(&Local),
            model: model.into(),
            input_tokens: 100,
            output_tokens: 1 << 40,
            cache_creation_5m_tokens: 0,
            cache_creation_1h_tokens: 7,
            cache_read_tokens: 300,
            web_search_requests: 2,
            billed_cost: None,
            unique_hash: Some("msg_1:req_1".into()),
            session_key: session.into(),
            agent_scope: AgentScope::Subagent,
            session_meta: meta,
        }
    }

    fn event() -> ParsedChangeEvent {
        ParsedChangeEvent {
            timestamp: Local::now(),
            model: "opus-4-6".into(),
            provider: "claude".into(),
            path: "/src/main.rs".into(),
            kind: ChangeEventKind::FullWrite,
            added_lines: 12,
            removed_lines: 3,
            category: FileCategory::Code,
            dedupe_key: None,
            agent_scope: AgentScope::Main,
            session_key: "claude:s:main".into(),
        }
    }

    fn row(e: &ParsedEntry) -> String {
        format!(
            "{:?} {} {} {} {} {} {} {} {:?} {:?} {} {:?} {:?}",
            e.timestamp,
            e.model,
            e.input_tokens,
            e.output_tokens,
            e.cache_creation_5m_tokens,
            e.cache_creation_1h_tokens,
            e.cache_read_tokens,
            e.web_search_requests,
            e.billed_cost,
            e.unique_hash,
            e.session_key,
            e.agent_scope,
            e.session_meta,
        )
    }

    #[test]
    fn a_body_decodes_to_the_rows_and_events_it_was_made_from() {
        let meta = Arc::new(SessionMeta {
            cwd: Some("/work".into()),
            title: None,
        });
        let mut billed = entry("gpt-5", "codex:p", None);
        billed.billed_cost = Some(0.125);
        billed.unique_hash = None;
        billed.agent_scope = AgentScope::Main;
        let entries = vec![
            entry("claude-opus-4-6", "claude:s:main", Some(meta.clone())),
            entry("claude-opus-4-6", "claude:s:main", Some(meta)),
            billed,
        ];
        let events = vec![event()];
        let back = decode(&encode(&entries, &events)).unwrap();
        let rows = |v: &[ParsedEntry]| v.iter().map(row).collect::<Vec<_>>();
        assert_eq!(rows(&back.entries), rows(&entries));
        // Shared on the way back in, as the parser shares them.
        assert!(Arc::ptr_eq(&back.entries[0].model, &back.entries[1].model));
        assert!(Arc::ptr_eq(
            back.entries[0].session_meta.as_ref().unwrap(),
            back.entries[1].session_meta.as_ref().unwrap()
        ));
        assert_eq!(format!("{:?}", back.change_events), format!("{:?}", events));
    }

    #[test]
    fn a_damaged_body_is_refused() {
        let body = encode(&[entry("m", "s", None)], &[event()]);
        for cut in 0..body.len() {
            assert!(decode(&body[..cut]).is_none(), "cut at {cut}");
        }
        let mut longer = body.clone();
        longer.push(0);
        assert!(decode(&longer).is_none());
    }

    #[test]
    fn a_file_is_found_only_at_the_stamp_it_was_stored_at() {
        let store = ParseStore::open_in_memory().unwrap();
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let stamp = Stamp {
            len: 10,
            modified: at,
        };
        let path = PathBuf::from("/logs/a.jsonl");
        store.save(&[(path.clone(), stamp, vec![1, 2, 3])]);
        let grown = Stamp { len: 11, ..stamp };
        let touched = Stamp {
            // The finest step every platform keeps: Windows counts 100 ns ticks.
            modified: at + Duration::from_nanos(100),
            ..stamp
        };
        let other = Path::new("/logs/b.jsonl");
        let found = store.lookup(&[
            (path.as_path(), grown),
            (path.as_path(), stamp),
            (path.as_path(), touched),
            (other, stamp),
        ]);
        assert_eq!(found, vec![(1, vec![1, 2, 3])]);
        store.clear();
        assert!(store.lookup(&[(path.as_path(), stamp)]).is_empty());
    }

    #[test]
    fn quiet_means_unwritten_for_the_quiet_period() {
        let now = SystemTime::now();
        assert!(!is_quiet(now - Duration::from_secs(60), now));
        assert!(is_quiet(now - QUIET_FOR, now));
        // A clock set back leaves the file looking fresh, so it is not stored.
        assert!(!is_quiet(now + Duration::from_secs(60), now));
    }
}
