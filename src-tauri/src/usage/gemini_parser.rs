//! Parser for Gemini CLI chat logs.
//!
//! The CLI records each session under its data home as
//! `~/.gemini/tmp/<project>/chats/session-*.json`: one JSON document whose
//! `messages` array carries a `tokens` object on every model reply:
//!
//! ```json
//! {"id":"…","timestamp":"2026-01-02T03:04:05.000Z","type":"gemini","model":"gemini-2.5-pro",
//!  "tokens":{"input":1200,"output":80,"cached":1000,"thoughts":20,"tool":0,"total":1300}}
//! ```
//!
//! Newer CLIs append the same message objects one per line to a `.jsonl` file
//! and rewrite a message by appending it again under the same `id`, so the
//! last record for an id wins in both shapes.

use chrono::{DateTime, Local};
use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;
use std::path::Path;

use super::parser::{path_to_string, ParsedEntry, SessionParseResult};

// Unlike IgnoredAny, deserialize_any checks Unicode escapes, number ranges and
// the JSON recursion limit just like Value. Don't count malformed tool payloads.
struct Discard;

impl<'de> Deserialize<'de> for Discard {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(Discard)
    }
}

impl<'de> Visitor<'de> for Discard {
    type Value = Self;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_unit<E>(self) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_bool<E>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_str<E>(self, _: &str) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self, A::Error> {
        while seq.next_element::<Self>()?.is_some() {}
        Ok(self)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self, A::Error> {
        // Value has special semantics for serde_json's raw-value wrapper. Let
        // the Value fallback handle it, even inside discarded fields.
        if let Some(first) = map.next_key::<Field>()? {
            if matches!(first, Field::RawValue) {
                return Err(serde::de::Error::custom("raw value wrapper"));
            }
            map.next_value::<Self>()?;
            while map.next_entry::<Self, Self>()?.is_some() {}
        }
        Ok(self)
    }
}

#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "lowercase")]
enum Field {
    Id,
    Type,
    Tokens,
    Timestamp,
    Model,
    Messages,
    #[serde(rename = "$serde_json::private::RawValue")]
    RawValue,
    #[serde(other)]
    Other,
}

// The projected fields remain Values to preserve loose types and duplicate-key
// last-wins behavior. Large content, thoughts and tool results aren't retained.
#[derive(Default)]
struct Record<const DOCUMENT: bool> {
    id: Value,
    kind: Value,
    tokens: Value,
    timestamp: Value,
    model: Value,
    messages: Option<Vec<Record<false>>>,
}

impl<'de, const DOCUMENT: bool> Deserialize<'de> for Record<DOCUMENT> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_map(Self::default())
    }
}

impl<'de, const DOCUMENT: bool> Visitor<'de> for Record<DOCUMENT> {
    type Value = Self;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a Gemini record")
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut map: A) -> Result<Self, A::Error> {
        while let Some(field) = map.next_key()? {
            match field {
                Field::Id => self.id = map.next_value()?,
                Field::Type => self.kind = map.next_value()?,
                Field::Tokens => self.tokens = map.next_value()?,
                Field::Timestamp => self.timestamp = map.next_value()?,
                Field::Model => self.model = map.next_value()?,
                Field::Messages if DOCUMENT => self.messages = Some(map.next_value()?),
                Field::RawValue => return Err(serde::de::Error::custom("raw value wrapper")),
                _ => {
                    map.next_value::<Discard>()?;
                }
            }
        }
        Ok(self)
    }
}

impl Record<false> {
    fn from_value(mut value: Value) -> Self {
        let Some(obj) = value.as_object_mut() else {
            return Self::default();
        };
        Self {
            id: obj.remove("id").unwrap_or_default(),
            kind: obj.remove("type").unwrap_or_default(),
            tokens: obj.remove("tokens").unwrap_or_default(),
            timestamp: obj.remove("timestamp").unwrap_or_default(),
            model: obj.remove("model").unwrap_or_default(),
            messages: None,
        }
    }
}

fn message_entry<const DOCUMENT: bool>(
    message: &Record<DOCUMENT>,
    session_key: &str,
) -> Option<ParsedEntry> {
    if message.kind.as_str()? != "gemini" {
        return None;
    }
    let tokens = &message.tokens;
    let count = |key: &str| tokens.get(key).and_then(Value::as_u64).unwrap_or(0);
    let timestamp = DateTime::parse_from_rfc3339(message.timestamp.as_str()?)
        .ok()?
        .with_timezone(&Local);

    // `input` is the API's promptTokenCount, which includes the cached part.
    let cached = count("cached");
    let input_tokens = count("input").saturating_sub(cached) + count("tool");
    let output_tokens = count("output") + count("thoughts");
    if input_tokens + output_tokens + cached == 0 {
        return None;
    }

    Some(ParsedEntry {
        timestamp,
        model: message
            .model
            .as_str()
            .filter(|model| !model.is_empty())
            .unwrap_or("gemini-unknown")
            .to_string(),
        input_tokens,
        output_tokens,
        cache_creation_5m_tokens: 0,
        cache_creation_1h_tokens: 0,
        cache_read_tokens: cached,
        web_search_requests: 0,
        billed_cost: None,
        unique_hash: None,
        session_key: session_key.to_string(),
        agent_scope: crate::stats::subagent::AgentScope::Main,
        // ponytail: no project attribution; the chat log only has a project
        // hash. Read `~/.gemini/projects.json` if per-project stats matter.
        session_meta: None,
    })
}

/// For confirmed JSONL only: a standalone document (even in a .jsonl file)
/// may instead wrap messages. The caller must establish that distinction.
#[derive(Clone, Default)]
pub(crate) struct GeminiLinesState {
    session_key: String,
    entries: Vec<ParsedEntry>,
    by_id: HashMap<String, usize>,
    records: usize,
    invalid_utf8: bool,
}

impl GeminiLinesState {
    pub(crate) fn new(path: &Path) -> Self {
        Self {
            session_key: format!("gemini-file:{}", path_to_string(path)),
            ..Self::default()
        }
    }

    fn add<const DOCUMENT: bool>(&mut self, record: Record<DOCUMENT>) {
        self.records += 1;
        let Some(entry) = message_entry(&record, &self.session_key) else {
            return;
        };
        if let Value::String(id) = record.id {
            if let Some(&index) = self.by_id.get(&id) {
                self.entries[index] = entry;
                return;
            }
            self.by_id.insert(id, self.entries.len());
        }
        self.entries.push(entry);
    }

    pub(crate) fn push_line(&mut self, line: &[u8]) {
        let Ok(line) = std::str::from_utf8(line) else {
            self.invalid_utf8 = true;
            return;
        };
        if let Ok(record) = serde_json::from_str::<Record<false>>(line) {
            self.add(record);
        } else if let Ok(value) = serde_json::from_str(line) {
            self.add(Record::from_value(value));
        }
    }

    pub(crate) fn finish(mut self, _path: &Path) -> SessionParseResult {
        if self.invalid_utf8 {
            return (Vec::new(), Vec::new(), 0, true);
        }
        self.entries.sort_by_key(|entry| entry.timestamp);
        (self.entries, Vec::new(), self.records, true)
    }
}

fn parse_gemini_session_text(text: &str, path: &Path) -> SessionParseResult {
    let mut state = GeminiLinesState::new(path);
    if let Ok(mut document) = serde_json::from_str::<Record<true>>(text) {
        if let Some(records) = document.messages.take() {
            for record in records {
                state.add(record);
            }
        } else {
            state.add(document);
        }
    } else if let Ok(mut document) = serde_json::from_str::<Value>(text) {
        // Mixed arrays, scalars or a non-array `messages` are valid records too.
        if let Some(Value::Array(records)) = document.get_mut("messages").map(Value::take) {
            for record in records {
                state.add(Record::from_value(record));
            }
        } else {
            state.add(Record::from_value(document));
        }
    } else {
        for line in text.lines() {
            state.push_line(line.as_bytes());
        }
    }
    state.finish(path)
}

pub(crate) fn parse_gemini_session_file(path: &Path) -> SessionParseResult {
    let Ok(text) = std::fs::read_to_string(path) else {
        return (Vec::new(), Vec::new(), 0, true);
    };
    parse_gemini_session_text(&text, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPLY: &str = r#"{"id":"m2","timestamp":"2026-01-02T03:04:05.000Z","type":"gemini","model":"gemini-2.5-pro","tokens":{"input":1200,"output":80,"cached":1000,"thoughts":20,"tool":5,"total":1305}}"#;

    #[test]
    fn json_document_splits_cached_input_and_adds_thoughts() {
        let text = format!(
            r#"{{"sessionId":"s","messages":[{{"id":"m1","timestamp":"2026-01-02T03:04:00.000Z","type":"user","content":"hi"}},{REPLY}]}}"#
        );
        let (entries, _, records, _) = parse_gemini_session_text(&text, Path::new("k"));
        assert_eq!(records, 2);
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        assert_eq!(entry.model, "gemini-2.5-pro");
        assert_eq!(entry.input_tokens, 205);
        assert_eq!(entry.output_tokens, 100);
        assert_eq!(entry.cache_read_tokens, 1000);
    }

    #[test]
    fn jsonl_keeps_the_last_record_per_message_id() {
        let rewritten = REPLY.replace("\"output\":80", "\"output\":90");
        let text = format!("{{\"sessionId\":\"s\"}}\n{REPLY}\n{rewritten}\nnot json\n");
        let (entries, _, _, _) = parse_gemini_session_text(&text, Path::new("k"));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].output_tokens, 110);
    }

    #[test]
    fn document_fallback_preserves_mixed_arrays_and_last_duplicate_key() {
        let text = format!(r#"{{"messages":null,"messages":[[],null,{REPLY},42]}}"#);
        let (entries, _, records, _) = parse_gemini_session_text(&text, Path::new("s.jsonl"));
        assert_eq!((entries.len(), records), (1, 4));
        let text = format!("{{\n\"messages\":[{REPLY}]\n}}");
        let (entries, _, records, _) = parse_gemini_session_text(&text, Path::new("s.jsonl"));
        assert_eq!((entries.len(), records), (1, 1));
    }

    #[test]
    fn malformed_discarded_content_still_invalidates_the_record() {
        let deep = format!("{}null{}", "[".repeat(129), "]".repeat(129));
        for bad in [
            r#""\uD800""#,
            r#"{"\uD800":1}"#,
            "1e999",
            &deep,
            r#"{"$serde_json::private::RawValue":false}"#,
        ] {
            let line = format!(r#"{{"payload":{bad},{}}}"#, &REPLY[1..REPLY.len() - 1]);
            assert!(serde_json::from_str::<Value>(&line).is_err());
            let text = format!("{REPLY}\n{line}");
            let (entries, _, records, _) = parse_gemini_session_text(&text, Path::new("s"));
            assert_eq!((entries.len(), records), (1, 1));
        }
    }

    #[test]
    fn resumed_lines_rewrite_prior_entry_and_reject_invalid_file_utf8() {
        let path = Path::new("s");
        let mut state = GeminiLinesState::new(path);
        state.push_line(REPLY.as_bytes());
        state.push_line(b"42\n");
        let mut resumed = state.clone();
        resumed.push_line(REPLY.replace("\"output\":80", "\"output\":90").as_bytes());
        let (entries, _, records, _) = resumed.finish(path);
        assert_eq!(
            (entries.len(), records, entries[0].output_tokens),
            (1, 3, 110)
        );
        state.push_line(&[0xff, b'\n']);
        let (entries, _, records, _) = state.finish(path);
        assert!(entries.is_empty());
        assert_eq!(records, 0);
    }
}
