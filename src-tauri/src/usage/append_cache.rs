//! Resume stateful JSONL decoders where they stopped, reading only what a log
//! gained. Size growth and timestamps do not prove an append, so the bytes just
//! before the stop are compared first: an edit anywhere earlier that changes a
//! length shifts them. Only a same-length edit further back passes, and
//! [`REREAD_EVERY`] bounds how long one can go unseen. Reading the whole prefix
//! again to rule it out cost a live session's full size at every refresh.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ring::digest::{digest, Digest, SHA256};

use super::claude_parser::ClaudeSessionState;
use super::codex_parser::CodexSessionState;
use super::gemini_parser::GeminiLinesState;
use super::kimi_parser::KimiSessionState;
use super::parser::SessionParseResult;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Format {
    Claude,
    Codex,
    Kimi,
    GeminiLines,
}

#[derive(Clone)]
enum State {
    Claude(ClaudeSessionState),
    Codex(CodexSessionState),
    Kimi(KimiSessionState),
    GeminiLines(GeminiLinesState),
}

impl State {
    fn new(format: Format, path: &Path) -> Self {
        match format {
            Format::Claude => Self::Claude(ClaudeSessionState::new(path)),
            Format::Codex => Self::Codex(CodexSessionState::new(path)),
            Format::Kimi => Self::Kimi(KimiSessionState::new(path)),
            Format::GeminiLines => Self::GeminiLines(GeminiLinesState::new(path)),
        }
    }

    fn push_line(&mut self, line: &[u8]) {
        match self {
            Self::Claude(s) => s.push_line(line),
            Self::Codex(s) => s.push_line(line),
            Self::Kimi(s) => s.push_line(line),
            Self::GeminiLines(s) => s.push_line(line),
        }
    }

    fn finish(self, path: &Path) -> SessionParseResult {
        match self {
            Self::Claude(s) => s.finish(path),
            Self::Codex(s) => s.finish(path),
            Self::Kimi(s) => s.finish(path),
            Self::GeminiLines(s) => s.finish(path),
        }
    }
}

/// A log is read from its start again once its last whole read is this old,
/// and as long again for every [`REREAD_BYTES`] it holds: a session can grow
/// to gigabytes, which take many seconds to read.
pub(crate) const REREAD_EVERY: Duration = Duration::from_secs(3_600);
const REREAD_BYTES: u64 = 256 * 1024 * 1024;

/// How much of a log is compared before its reading resumes.
const TAIL: u64 = 64 * 1024;

/// Where reading a log stopped, and what the bytes before that were.
pub(crate) struct ResumePoint {
    offset: u64,
    tail: Digest,
    /// When the log was last read from its start.
    read_whole: Instant,
}

impl ResumePoint {
    /// The point at `offset` of `file`; `after` is the one reading resumed
    /// from, if it did not start over.
    pub(crate) fn at(file: &mut File, offset: u64, after: Option<&Self>) -> io::Result<Self> {
        Ok(Self {
            offset,
            tail: tail_digest(file, offset)?,
            read_whole: after.map_or_else(Instant::now, |point| point.read_whole),
        })
    }

    /// Moves `file` to where the reading stopped. `false`, with the file at
    /// its start, when it no longer holds what was read or is due a re-read.
    pub(crate) fn resume(&self, file: &mut File) -> io::Result<bool> {
        let due = REREAD_EVERY * (1 + self.offset / REREAD_BYTES) as u32;
        let holds = self.read_whole.elapsed() < due
            && file.metadata()?.len() >= self.offset
            && tail_digest(file, self.offset)?.as_ref() == self.tail.as_ref();
        file.seek(SeekFrom::Start(if holds { self.offset } else { 0 }))?;
        Ok(holds)
    }

    pub(crate) fn offset(&self) -> u64 {
        self.offset
    }
}

fn tail_digest(file: &mut File, offset: u64) -> io::Result<Digest> {
    let start = offset.saturating_sub(TAIL);
    file.seek(SeekFrom::Start(start))?;
    let mut tail = vec![0; (offset - start) as usize];
    file.read_exact(&mut tail)?;
    Ok(digest(&SHA256, &tail))
}

struct Checkpoint {
    path: PathBuf,
    format: Format,
    resume: ResumePoint,
    state: State,
    used_at: Instant,
}

/// Logs resumed at once: several sessions, each with its subagents.
const MAX_CHECKPOINTS: usize = 32;

// These states supplement the ordinary file cache. Limit admission on disk
// size and age at the caller, plus a small LRU here; never retain raw logs.
#[derive(Default)]
pub(super) struct AppendCache {
    checkpoints: Mutex<VecDeque<Checkpoint>>,
}

impl AppendCache {
    pub(super) fn clear(&self) {
        self.checkpoints
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    /// Drops the states of logs that stopped growing.
    pub(super) fn evict_idle(&self) {
        self.checkpoints
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|c| c.used_at.elapsed() < REREAD_EVERY);
    }

    pub(super) fn parse(&self, format: Format, path: &Path) -> io::Result<SessionParseResult> {
        let mut file = File::open(path)?;
        let previous = {
            let mut cache = self.checkpoints.lock().unwrap_or_else(|e| e.into_inner());
            cache
                .iter()
                .position(|c| c.path == path && c.format == format)
                .and_then(|i| cache.remove(i))
        };
        let previous = match previous {
            Some(p) if p.resume.resume(&mut file)? => Some(p),
            _ => None,
        };
        let (state, after) = match previous {
            Some(p) => (Some(p.state), Some(p.resume)),
            None => (None, None),
        };
        let mut offset = after.as_ref().map_or(0, ResumePoint::offset);
        let mut reader = BufReader::with_capacity(128 * 1024, file);
        if state.is_none() && format == Format::GeminiLines && !proven_jsonl(reader.fill_buf()?) {
            // Even a .jsonl file can contain one pretty-printed document.
            // If its format is ambiguous, use the normal document parser.
            return Ok(super::gemini_parser::parse_gemini_session_file(path));
        }
        let mut state = state.unwrap_or_else(|| State::new(format, path));
        let mut line = Vec::new();
        let mut decoded = 0;
        loop {
            line.clear();
            if reader.read_until(b'\n', &mut line)? == 0 {
                break;
            }
            decoded += 1;
            // A valid unterminated line counts in this snapshot, just as in
            // the full reader. Re-decode it next time: it may be incomplete.
            if line.last() != Some(&b'\n') {
                break;
            }
            state.push_line(&line);
            offset += line.len() as u64;
        }
        let checkpoint = Checkpoint {
            path: path.to_owned(),
            format,
            resume: ResumePoint::at(reader.get_mut(), offset, after.as_ref())?,
            state: state.clone(),
            used_at: Instant::now(),
        };
        {
            let mut cache = self.checkpoints.lock().unwrap_or_else(|e| e.into_inner());
            cache.retain(|c| c.path != path || c.format != format);
            if cache.len() >= MAX_CHECKPOINTS {
                cache.pop_front();
            }
            cache.push_back(checkpoint);
        }
        if !line.is_empty() {
            state.push_line(&line);
        }
        let (entries, changes, _, opened) = state.finish(path);
        Ok((entries, changes, decoded, opened))
    }
}

/// A complete JSON object followed by more nonblank content cannot become
/// one valid JSON document by appending. Only inspect complete lines here.
fn proven_jsonl(prefix: &[u8]) -> bool {
    let Some(last_lf) = prefix.iter().rposition(|&b| b == b'\n') else {
        return false;
    };
    let mut lines = prefix[..last_lf]
        .split(|&b| b == b'\n')
        .map(<[u8]>::trim_ascii)
        .filter(|s| !s.is_empty());
    let Some(first) = lines.next() else {
        return false;
    };
    lines.next().is_some()
        && first.starts_with(b"{")
        && serde_json::from_slice::<serde::de::IgnoredAny>(first).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn gemini_ambiguous_prefix_uses_full_document_reader() {
        assert!(!proven_jsonl(b"{\n  \"messages\":[]\n}\n"));
        assert!(!proven_jsonl(b"{\"messages\":[]}\n\n"));
        assert!(proven_jsonl(b" \r\n{\"sessionId\":1}\r\n{}\n"));
    }

    #[test]
    fn resume_redecodes_partial_lines_and_rejects_prefix_edits_or_truncation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let cache = AppendCache::default();
        let turn = |n| {
            format!(r#"{{"type":"usage.record","time":1780410897480,"usage":{{"output":{n}}}}}"#)
        };
        let verify = |text: String, expected: &[u64], decoded| {
            fs::write(&path, text).unwrap();
            let (entries, _, lines, _) = cache.parse(Format::Kimi, &path).unwrap();
            assert_eq!(
                entries.iter().map(|e| e.output_tokens).collect::<Vec<_>>(),
                expected
            );
            assert_eq!(lines, decoded);
        };
        let a = turn(1);
        let b = turn(2);
        verify(format!("{a}\r\n{}", &b[..8]), &[1], 2);
        verify(format!("{a}\r\n{b}"), &[1, 2], 1);
        verify(format!("{a}\r\n{b}\n"), &[1, 2], 1);
        // Same file, longer content, and an edit at byte zero's record.
        verify(format!("{}\r\n{b}\n{a}\n", turn(9)), &[9, 2, 1], 3);
        verify(format!("{b}\n"), &[2], 1);
        cache.clear();
        verify(format!("{b}\n{a}\n"), &[2, 1], 2);
    }

    #[test]
    fn resume_reads_only_what_a_long_log_gained_and_sees_a_line_removed_far_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let cache = AppendCache::default();
        let turn = |n: usize| {
            format!(r#"{{"type":"usage.record","time":1780410897480,"usage":{{"output":{n}}}}}"#)
                + "\n"
        };
        // Several times the compared tail.
        let lines: Vec<String> = (1..=4000).map(turn).collect();
        fs::write(&path, lines.concat()).unwrap();
        assert!(fs::metadata(&path).unwrap().len() > 4 * TAIL);
        assert_eq!(cache.parse(Format::Kimi, &path).unwrap().2, 4000);
        fs::write(&path, lines.concat() + &turn(5000)).unwrap();
        let (entries, _, decoded, _) = cache.parse(Format::Kimi, &path).unwrap();
        assert_eq!((entries.len(), decoded), (4001, 1));
        // The second line gone, and more logged since.
        let rewritten =
            lines[0].clone() + &lines[2..].concat() + &(5001..5010).map(turn).collect::<String>();
        fs::write(&path, rewritten).unwrap();
        let (entries, _, decoded, _) = cache.parse(Format::Kimi, &path).unwrap();
        assert_eq!((entries.len(), decoded), (4008, 4008));
        assert_eq!(entries[1].output_tokens, 3);
    }

    #[test]
    fn a_checkpoint_is_not_resumed_once_a_whole_read_is_due() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        fs::write(&path, "one\ntwo\n").unwrap();
        let mut file = File::open(&path).unwrap();
        let mut point = ResumePoint::at(&mut file, 4, None).unwrap();
        assert!(point.resume(&mut file).unwrap());
        assert_eq!(file.stream_position().unwrap(), 4);
        let Some(long_ago) = Instant::now().checked_sub(REREAD_EVERY) else {
            return;
        };
        point.read_whole = long_ago;
        assert!(!point.resume(&mut file).unwrap());
        assert_eq!(file.stream_position().unwrap(), 0);
        // Resuming does not put the whole read off.
        let next = ResumePoint::at(&mut file, 8, Some(&point)).unwrap();
        assert!(!next.resume(&mut file).unwrap());
    }
}
