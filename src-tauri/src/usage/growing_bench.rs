//! Synthetic integration benchmark. Run `cargo test --lib growing_log_benchmark --
//! --ignored --nocapture --test-threads=1` (set TMPDIR to workspace scratch).
//! Times the full change sweep and next cached entry load (including file
//! validation, parsing, and merging). Fixture writes, assertions, daily
//! aggregation and the independent cold parser are outside the measured interval.
//! Each parser has exactly one synthetic root, no archive and no remote cache.

use super::{ParsedEntry, UsageIntegrationConfig, UsageIntegrationId, UsageParser};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::ops::Range;
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
enum Log {
    Claude,
    Codex,
    Cursor,
    Kimi,
    GeminiLines,
    GeminiDocument,
    Antigravity,
}

const LOGS: [Log; 7] = [
    Log::Claude,
    Log::Codex,
    Log::Cursor,
    Log::Kimi,
    Log::GeminiLines,
    Log::GeminiDocument,
    Log::Antigravity,
];
const EPOCH: i64 = 1_800_000_000;

impl Log {
    fn id(self) -> UsageIntegrationId {
        match self {
            Self::Claude => UsageIntegrationId::Claude,
            Self::Codex => UsageIntegrationId::Codex,
            Self::Cursor => UsageIntegrationId::Cursor,
            Self::Kimi => UsageIntegrationId::Kimi,
            _ => UsageIntegrationId::Gemini,
        }
    }

    fn path(self) -> &'static str {
        match self {
            Self::Claude => "project/session.jsonl",
            Self::Codex => "2027/01/15/rollout.jsonl",
            Self::Cursor => "workspace/chatSessions/session.json",
            Self::Kimi => "workspace/session/agents/main/wire.jsonl",
            Self::GeminiLines => "project/chats/session-bench.jsonl",
            Self::GeminiDocument => "project/chats/session-bench.json",
            Self::Antigravity => "conversations/session.db",
        }
    }

    fn record(self, i: usize) -> Value {
        let seconds = EPOCH + i as i64;
        let ts = chrono::DateTime::from_timestamp(seconds, 0)
            .unwrap()
            .to_rfc3339();
        match self {
            Self::Claude => {
                json!({"type":"assistant","timestamp":ts,"requestId":format!("r{i}"),"message":{"id":format!("m{i}"),"role":"assistant","model":"claude-opus-4-6","usage":{"input_tokens":100,"output_tokens":20,"cache_read_input_tokens":30}}})
            }
            Self::Codex => {
                json!({"type":"event_msg","timestamp":ts,"payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":130*(i+1),"cached_input_tokens":30*(i+1),"output_tokens":20*(i+1)}}}})
            }
            Self::Cursor => {
                json!({"id":format!("c{i}"),"timestamp":ts,"model":"gpt-5","tokenUsage":{"inputTokens":100,"outputTokens":20,"cacheReadTokens":30}})
            }
            Self::Kimi => {
                json!({"type":"usage.record","time":seconds*1000,"model":"kimi-code/kimi-for-coding","usageScope":"turn","usage":{"inputOther":100,"output":20,"inputCacheRead":30}})
            }
            Self::GeminiLines | Self::GeminiDocument => {
                json!({"id":format!("g{i}"),"timestamp":ts,"type":"gemini","model":"gemini-2.5-pro","tokens":{"input":130,"cached":30,"output":20}})
            }
            Self::Antigravity => unreachable!("SQLite is written by grow_db"),
        }
    }

    fn grow(self, path: &Path, batch: Range<usize>, content: &str) {
        match self {
            Self::Antigravity => grow_db(path, batch, content),
            Self::Cursor | Self::GeminiDocument => {
                let messages: Vec<_> = (0..batch.end)
                    .map(|i| {
                        let mut msg = self.record(i);
                        if !content.is_empty() {
                            msg["content"] = json!(content);
                        }
                        msg
                    })
                    .collect();
                let mut writer = BufWriter::new(File::create(path).unwrap());
                serde_json::to_writer(&mut writer, &json!({"messages":messages})).unwrap();
                writer.flush().unwrap();
            }
            _ => {
                let mut writer = BufWriter::new(
                    OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(path)
                        .unwrap(),
                );
                if matches!(self, Self::Codex) && batch.start == 0 {
                    writeln!(
                        writer,
                        r#"{{"type":"turn_context","payload":{{"model":"gpt-5"}}}}"#
                    )
                    .unwrap();
                }
                for i in batch {
                    if !content.is_empty() {
                        let body = match self {
                            Self::Claude => {
                                json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":format!("t{i}"),"content":content}]}})
                            }
                            Self::Codex => {
                                json!({"type":"response_item","payload":{"type":"function_call_output","call_id":format!("t{i}"),"output":content}})
                            }
                            Self::Kimi => json!({"type":"tool.result","content":content}),
                            Self::GeminiLines => {
                                json!({"type":"user","id":format!("u{i}"),"content":content})
                            }
                            _ => unreachable!(),
                        };
                        writeln!(writer, "{body}").unwrap();
                    }
                    writeln!(writer, "{}", self.record(i)).unwrap();
                }
                writer.flush().unwrap();
            }
        }
    }
}

// Antigravity stores protobuf messages in two tables, joined by message id.
fn varint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value >= 128 {
        out.push(value as u8 | 128);
        value >>= 7;
    }
    out.push(value as u8);
    out
}

fn bytes(field: u64, data: &[u8]) -> Vec<u8> {
    [
        varint(field << 3 | 2),
        varint(data.len() as u64),
        data.to_vec(),
    ]
    .concat()
}

fn grow_db(path: &Path, batch: Range<usize>, content: &str) {
    let mut conn = Connection::open(path).unwrap();
    let tx = conn.transaction().unwrap();
    if batch.start == 0 {
        tx.execute_batch("CREATE TABLE steps(idx INTEGER PRIMARY KEY,metadata BLOB); CREATE TABLE gen_metadata(idx INTEGER PRIMARY KEY,data BLOB);").unwrap();
    }
    for i in batch {
        let message = bytes(7, format!("a{i}").as_bytes());
        let stamp = [[8].as_slice(), &varint(EPOCH as u64 + i as u64)].concat();
        let step = [bytes(1, &stamp), bytes(9, &message)].concat();
        // usage fields 2=input, 3=output, 5=cache read, 7=message id.
        let usage = [[16, 100, 24, 20, 40, 30].as_slice(), &message].concat();
        let mut generation = bytes(
            1,
            &[bytes(4, &usage), bytes(19, b"gemini-2.5-pro")].concat(),
        );
        // An opaque length-delimited payload alongside usage metadata.
        if !content.is_empty() {
            generation.extend(bytes(2, content.as_bytes()));
        }
        tx.execute("INSERT INTO steps VALUES (?1,?2)", params![i, step])
            .unwrap();
        tx.execute(
            "INSERT INTO gen_metadata VALUES (?1,?2)",
            params![i, generation],
        )
        .unwrap();
    }
    tx.commit().unwrap();
}

fn check_entry(a: &ParsedEntry, b: &ParsedEntry) {
    assert_eq!(a.timestamp, b.timestamp);
    assert_eq!(a.model, b.model);
    assert_eq!(a.session_key, b.session_key);
    assert_eq!(a.session_meta, b.session_meta);
    assert_eq!(a.unique_hash, b.unique_hash);
    assert_eq!(a.agent_scope, b.agent_scope);
    assert_eq!(a.billed_cost, b.billed_cost);
    let counts = |e: &ParsedEntry| {
        [
            e.input_tokens,
            e.output_tokens,
            e.cache_read_tokens,
            e.cache_creation_5m_tokens,
            e.cache_creation_1h_tokens,
            e.web_search_requests,
        ]
    };
    assert_eq!(counts(a), counts(b));
    assert_eq!(counts(a), [100, 20, 30, 0, 0, 0]);
}

fn workload(log: Log, initial: usize, step: usize, batches: usize, content_bytes: usize) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(log.path());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let id = log.id();
    let new_parser = || {
        UsageParser::from_integrations(vec![UsageIntegrationConfig::new(
            id,
            vec![root.path().to_owned()],
        )])
    };
    let parser = new_parser();
    let mut samples = Vec::new();
    let mut initial_time = Duration::ZERO;
    let mut reads = 0;
    let content = "x".repeat(content_bytes);
    for stage in 0..=batches {
        let count = initial + step * stage;
        log.grow(
            &path,
            if stage == 0 { 0 } else { count - step }..count,
            &content,
        );
        let start = Instant::now();
        if stage > 0 {
            assert!(
                parser.invalidate_if_changed(),
                "{log:?} stage {stage} not detected"
            );
        }
        let actual = parser.load_entries_cached(id.as_str(), None);
        let elapsed = start.elapsed();
        if stage == 0 {
            initial_time = elapsed;
        } else {
            samples.push(elapsed);
            reads += actual.reports.iter().map(|r| r.lines_read).sum::<usize>();
        }
        let fresh = new_parser();
        let expected = fresh.load_entries_cached(id.as_str(), None);
        assert_eq!(actual.entries.len(), count, "{log:?} stage {stage}");
        assert_eq!(expected.entries.len(), count);
        assert!(actual.change_events.is_empty() && expected.change_events.is_empty());
        for (a, b) in actual.entries.iter().zip(expected.entries.iter()) {
            check_entry(a, b);
        }
        let a = parser.get_daily(id.as_str(), "");
        let b = fresh.get_daily(id.as_str(), "");
        let totals =
            |p: &crate::models::UsagePayload| (p.input_tokens, p.output_tokens, p.total_tokens);
        assert_eq!(totals(&a), totals(&b));
        assert_eq!(
            totals(&a),
            (100 * count as u64, 20 * count as u64, 150 * count as u64)
        );
        assert_eq!(a.total_cost, b.total_cost);
    }
    samples.sort();
    eprintln!("{log:?} content_bytes={content_bytes} initial={initial} steps={batches} added/step={step} final_bytes={} cold_ms={:.3} growth_median_ms={:.3} growth_sum_ms={:.3} growth_reported_lines_or_rows={reads}",fs::metadata(&path).unwrap().len(),initial_time.as_secs_f64()*1000.,samples[samples.len()/2].as_secs_f64()*1000.,samples.iter().sum::<Duration>().as_secs_f64()*1000.);
}

#[test]
fn growing_log_parity() {
    for log in LOGS {
        // Exercise the real checkpoint admission threshold even in CI.
        workload(log, 8, 2, 2, 40 * 1024);
    }
}

#[test]
#[ignore = "synthetic growing-file timing benchmark"]
fn growing_log_benchmark() {
    for bytes in [0, 4096] {
        for log in LOGS {
            workload(log, 2048, 32, 9, bytes);
        }
    }
}

/// The refresh loop's reads against this machine's own logs (never written),
/// with what the caches hold after them. `TM_BENCH_STORE` is a *copy* of the
/// app's `parse-store.sqlite`; without one the launch parses everything.
#[test]
#[ignore = "reads this machine's logs"]
fn live_logs_benchmark() {
    let Ok(store) = std::env::var("TM_BENCH_STORE") else {
        return;
    };
    let parser = UsageParser::new();
    parser.set_parse_store(Path::new(&store));
    let today = chrono::Local::now().date_naive();
    let ids = ["claude", "codex", "cursor", "kimi", "gemini"];
    let inventory = |label: &str| {
        let row = std::mem::size_of::<ParsedEntry>();
        let files = parser.file_cache.lock().unwrap();
        let file_rows: usize = files
            .values()
            .flat_map(|f| &f.entries)
            .map(|r| r.len())
            .sum();
        let merged: Vec<_> = parser
            .merge_states
            .lock()
            .unwrap()
            .iter()
            .map(|((id, since), s)| format!("{}:{since:?}={}", id.as_str(), s.entries.len()))
            .collect();
        let loads: Vec<_> = parser
            .entries_cache
            .lock()
            .unwrap()
            .iter()
            .map(|(key, (_, l))| format!("{key}={}", l.entries.len()))
            .collect();
        let footprint = std::process::Command::new("footprint")
            .arg(std::process::id().to_string())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        let footprint = footprint
            .lines()
            .find(|l| l.contains("Footprint:"))
            .unwrap_or_default()
            .trim()
            .to_owned();
        eprintln!("{label}: row={row}B files={} file_rows={file_rows}\n  merged {merged:?}\n  loads {loads:?}\n  {footprint}", files.len());
    };
    let time = |label: &str, f: &dyn Fn()| {
        let t = Instant::now();
        f();
        eprintln!("  {label}: {:.0} ms", t.elapsed().as_secs_f64() * 1000.);
    };
    let budget_since = chrono::Local::now() - chrono::Duration::days(14);
    time("launch day", &|| {
        for id in ids {
            parser.load_entry_parts(id, Some(today));
        }
    });
    time("launch budget", &|| {
        parser.priced_entries_since("claude", budget_since);
        parser.priced_entries_since("codex", budget_since);
    });
    inventory("after launch");
    let cycles = |n: usize| {
        for _ in 0..n {
            std::thread::sleep(Duration::from_secs(6));
            let t = Instant::now();
            // As the refresh's sample does, at its own idle limit.
            parser.evict_idle_entries(Duration::from_secs(600));
            let changes = parser.sweep(false);
            let sweep = t.elapsed();
            let t = Instant::now();
            for id in ids {
                parser.load_entry_parts(id, Some(today));
            }
            let day = t.elapsed();
            let t = Instant::now();
            parser.priced_entries_since("claude", budget_since);
            parser.priced_entries_since("codex", budget_since);
            eprintln!(
                "  cycle changed={} sweep={sweep:.0?} day={day:.0?} budget={:.0?}",
                changes != super::LogChanges::None,
                t.elapsed()
            );
        }
    };
    cycles(7);
    let year = today - chrono::Duration::days(365);
    time("open year", &|| {
        parser.load_entry_parts("all", Some(year));
    });
    inventory("after year");
    cycles(3);
    time("year again", &|| {
        parser.load_entry_parts("all", Some(year));
    });
    std::thread::sleep(Duration::from_secs(5));
    parser.evict_idle_entries(Duration::from_secs(5));
    cycles(2);
    inventory("hidden again");
}
