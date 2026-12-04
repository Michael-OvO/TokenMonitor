//! Resume stateful JSONL decoders only after verifying every previously consumed
//! byte. Size growth, timestamps, and even file identity do not prove an append.
//! A rewrite with a longer replacement must give exactly the cold parser's result.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ring::digest::{Context, Digest, SHA256};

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

struct Checkpoint {
    path: PathBuf,
    format: Format,
    offset: u64,
    digest: Digest,
    state: State,
}

// These states supplement the ordinary file cache. Limit admission on disk
// size and age at the caller, plus a small LRU here; never retain raw logs.
#[derive(Default)]
pub(super) struct AppendCache {
    checkpoints: Mutex<VecDeque<Checkpoint>>,
    recent: Mutex<VecDeque<(Format, PathBuf)>>,
}

impl AppendCache {
    pub(super) fn clear(&self) {
        self.checkpoints
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.recent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    /// The first read is often the only one. Start paying for a digest and
    /// a second decoder state only after this file actually changes.
    pub(super) fn seen_before(&self, format: Format, path: &Path) -> bool {
        let mut recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        let existing = recent.iter().position(|(f, p)| *f == format && p == path);
        if let Some(i) = existing {
            recent.remove(i);
        } else if recent.len() == 64 {
            recent.pop_front();
        }
        recent.push_back((format, path.to_owned()));
        existing.is_some()
    }

    pub(super) fn parse(&self, format: Format, path: &Path) -> io::Result<SessionParseResult> {
        let mut reader = BufReader::with_capacity(128 * 1024, File::open(path)?);
        let previous = {
            let mut cache = self.checkpoints.lock().unwrap_or_else(|e| e.into_inner());
            cache
                .iter()
                .position(|c| c.path == path && c.format == format)
                .and_then(|i| cache.remove(i))
        };
        let mut digest = Context::new(&SHA256);
        let mut state = None;
        let mut offset = 0;
        if let Some(previous) = previous {
            let mut prefix = (&mut reader).take(previous.offset);
            loop {
                let bytes = prefix.fill_buf()?;
                if bytes.is_empty() {
                    break;
                }
                digest.update(bytes);
                let n = bytes.len();
                prefix.consume(n);
            }
            if prefix.limit() == 0 && digest.clone().finish().as_ref() == previous.digest.as_ref() {
                state = Some(previous.state);
                offset = previous.offset;
            } else {
                reader.rewind()?;
                digest = Context::new(&SHA256);
            }
        }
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
            digest.update(&line);
            offset += line.len() as u64;
        }
        let checkpoint = Checkpoint {
            path: path.to_owned(),
            format,
            offset,
            digest: digest.finish(),
            state: state.clone(),
        };
        {
            let mut cache = self.checkpoints.lock().unwrap_or_else(|e| e.into_inner());
            cache.retain(|c| c.path != path || c.format != format);
            if cache.len() >= 4 {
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
}
