use crate::stats::change::{classify_file, ChangeEventKind, ParsedChangeEvent};
use crate::stats::subagent::AgentScope;
use chrono::{DateTime, Local};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;

use super::parser::{
    glob_jsonl_files, modified_since, path_to_string, push_sample_path, ParsedEntry,
    ProviderReadDebug,
};

// ─────────────────────────────────────────────────────────────────────────────
// Claude JSONL serde types
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct ClaudeJsonlEntry {
    #[serde(rename = "type", default)]
    entry_type: String,
    #[serde(default)]
    timestamp: String,
    #[serde(rename = "requestId")]
    request_id: Option<String>,
    /// Kept as raw text: it often carries whole files (`originalFile`), and
    /// it is read only for a result that completes a pending Edit/Write.
    #[serde(rename = "toolUseResult")]
    tool_use_result: Option<Box<serde_json::value::RawValue>>,
    message: Option<ClaudeJsonlMessage>,
    #[serde(rename = "isSidechain", default)]
    is_sidechain: Option<bool>,
    #[serde(rename = "sessionId", default)]
    session_id: Option<String>,
    #[serde(rename = "agentId", default)]
    agent_id: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
}

/// `custom-title` (a /rename), `agent-name` and `ai-title` lines name the session.
#[derive(Deserialize)]
struct ClaudeTitleLine {
    #[serde(rename = "type")]
    entry_type: String,
    #[serde(rename = "customTitle")]
    custom_title: Option<String>,
    #[serde(rename = "agentName")]
    agent_name: Option<String>,
    #[serde(rename = "aiTitle")]
    ai_title: Option<String>,
}

#[derive(Deserialize)]
struct ClaudeJsonlMessage {
    model: Option<String>,
    usage: Option<ClaudeJsonlUsage>,
    id: Option<String>,
    #[serde(default)]
    content: Vec<ClaudeContentBlock>,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum ClaudeContentBlock {
    #[serde(rename = "tool_use")]
    ToolUse {
        id: Option<String>,
        name: String,
        input: serde_json::Value,
    },
    #[serde(rename = "tool_result")]
    ToolResult {
        #[serde(rename = "tool_use_id")]
        tool_use_id: String,
        #[serde(default)]
        is_error: Option<bool>,
        #[serde(default)]
        content: serde_json::Value,
    },
    #[serde(other)]
    Other,
}

/// Input fields for the Edit tool_use.
#[derive(Deserialize)]
struct EditToolInput {
    file_path: String,
    old_string: String,
    new_string: String,
}

/// Input fields for the Write tool_use.
#[derive(Deserialize)]
struct WriteToolInput {
    file_path: String,
    content: Option<String>,
}

#[derive(Deserialize, Default)]
struct ClaudeToolUseResult {
    #[serde(rename = "filePath")]
    file_path: Option<String>,
    #[serde(rename = "oldString")]
    old_string: Option<String>,
    #[serde(rename = "newString")]
    new_string: Option<String>,
    #[serde(rename = "originalFile")]
    original_file: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(rename = "structuredPatch", default)]
    structured_patch: Vec<ClaudeStructuredPatchChunk>,
}

#[derive(Deserialize, Default)]
struct ClaudeStructuredPatchChunk {
    #[serde(default)]
    lines: Vec<String>,
}

#[derive(Deserialize)]
struct ClaudeJsonlUsage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation: Option<CacheCreationBreakdown>,
    server_tool_use: Option<ServerToolUse>,
    speed: Option<String>,
}

#[derive(Deserialize)]
struct ServerToolUse {
    web_search_requests: Option<u64>,
}

#[derive(Deserialize)]
struct CacheCreationBreakdown {
    ephemeral_5m_input_tokens: Option<u64>,
    ephemeral_1h_input_tokens: Option<u64>,
}

// ─────────────────────────────────────────────────────────────────────────────
// Claude-specific helper functions
// ─────────────────────────────────────────────────────────────────────────────

fn create_claude_unique_hash(entry: &ClaudeJsonlEntry) -> Option<String> {
    let message_id = entry.message.as_ref()?.id.as_ref()?;
    match entry.request_id.as_ref() {
        Some(request_id) => Some(format!("{message_id}:{request_id}")),
        None => Some(message_id.clone()),
    }
}

fn claude_scope_priority(scope: AgentScope) -> u8 {
    match scope {
        AgentScope::Main => 0,
        AgentScope::Subagent => 1,
    }
}

/// Split cache creation into 5m/1h. Breakdown present → use it; missing →
/// all into 1h (Claude Code's default). SSH compact records must use this too.
pub(crate) fn split_claude_cache_creation(
    total_cw: u64,
    breakdown: Option<(u64, u64)>,
) -> (u64, u64) {
    match breakdown {
        Some((five_m, one_h)) => (five_m, one_h),
        None => (0, total_cw),
    }
}

pub(crate) fn should_prefer_claude_entry(candidate: &ParsedEntry, existing: &ParsedEntry) -> bool {
    if candidate.output_tokens != existing.output_tokens {
        return candidate.output_tokens > existing.output_tokens;
    }

    let candidate_scope = claude_scope_priority(candidate.agent_scope);
    let existing_scope = claude_scope_priority(existing.agent_scope);
    if candidate_scope != existing_scope {
        // Main (0) wins a token/output tie over Subagent (1).
        return candidate_scope < existing_scope;
    }

    if candidate.timestamp != existing.timestamp {
        return candidate.timestamp > existing.timestamp;
    }

    if candidate.session_key != existing.session_key {
        return candidate.session_key < existing.session_key;
    }

    if candidate.model != existing.model {
        return candidate.model < existing.model;
    }

    false
}

pub(crate) fn should_prefer_claude_change_event(
    candidate: &ParsedChangeEvent,
    existing: &ParsedChangeEvent,
) -> bool {
    let candidate_lines = candidate.added_lines + candidate.removed_lines;
    let existing_lines = existing.added_lines + existing.removed_lines;
    if candidate_lines != existing_lines {
        return candidate_lines > existing_lines;
    }

    let candidate_scope = claude_scope_priority(candidate.agent_scope);
    let existing_scope = claude_scope_priority(existing.agent_scope);
    if candidate_scope != existing_scope {
        // Same rule as usage entries: Main (0) wins a tie over Subagent (1).
        return candidate_scope < existing_scope;
    }

    if candidate.timestamp != existing.timestamp {
        return candidate.timestamp > existing.timestamp;
    }

    if candidate.path != existing.path {
        return candidate.path < existing.path;
    }

    if candidate.model != existing.model {
        return candidate.model < existing.model;
    }

    false
}

fn create_claude_tool_dedupe_key(
    unique_hash: Option<&String>,
    tool_id: Option<&String>,
    block_index: usize,
) -> Option<String> {
    let hash = unique_hash?;
    let suffix = tool_id.as_ref().map(|id| id.as_str()).unwrap_or_else(|| "");
    if suffix.is_empty() {
        Some(format!("{hash}:{block_index}"))
    } else {
        Some(format!("{hash}:{suffix}"))
    }
}

#[derive(Clone)]
struct PendingClaudeTool {
    model_key: String,
    timestamp: DateTime<Local>,
    path: String,
    kind: ChangeEventKind,
    fallback_added_lines: u64,
    fallback_removed_lines: u64,
    confirmed_text_counts: Option<(u64, u64)>,
    dedupe_key: Option<String>,
    agent_scope: AgentScope,
    session_key: String,
}

// ─────────────────────────────────────────────────────────────────────────────
// Claude change event / tool extraction helpers
// ─────────────────────────────────────────────────────────────────────────────

/// Count lines in a string (an empty string has 0 lines).
fn count_lines(s: &str) -> u64 {
    if s.is_empty() {
        0
    } else {
        s.lines().count() as u64
    }
}

/// When no structured diff exists, exclude the identical leading/trailing
/// context carried by old/new replacement strings.
fn count_replacement_lines(old: &str, new: &str) -> (u64, u64) {
    let old: Vec<_> = old.lines().collect();
    let new: Vec<_> = new.lines().collect();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (
        (new.len() - prefix - suffix) as u64,
        (old.len() - prefix - suffix) as u64,
    )
}

fn confirms_text_tool_result(content: &serde_json::Value, pending: &PendingClaudeTool) -> bool {
    let expected = match pending.kind {
        ChangeEventKind::FullWrite => format!("File created successfully at: {}", pending.path),
        ChangeEventKind::PatchEdit => {
            format!("The file {} has been updated successfully.", pending.path)
        }
    };
    let matches = |text: &str| {
        text.trim().strip_prefix(&expected).is_some_and(|suffix| {
            suffix.is_empty() || suffix.trim_start().starts_with("(file state is current")
        })
    };
    if let Some(text) = content.as_str() {
        matches(text)
    } else {
        content.as_array().is_some_and(|blocks| {
            blocks.iter().any(|block| {
                block.get("type").and_then(serde_json::Value::as_str) == Some("text")
                    && block
                        .get("text")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(matches)
            })
        })
    }
}

/// Returns true for provider-internal paths that should not be counted as user edits.
fn is_provider_internal_path(path: &str) -> bool {
    path.contains("/.claude/plans/")
}

fn count_claude_structured_patch_lines(
    chunks: &[ClaudeStructuredPatchChunk],
) -> Option<(u64, u64)> {
    if chunks.is_empty() {
        return None;
    }

    // These are already hunk contents, without file headers. A content line
    // beginning `---` or `+++` is still a removal or addition.
    let counts =
        chunks
            .iter()
            .flat_map(|chunk| &chunk.lines)
            .fold((0, 0), |(added, removed), line| {
                (
                    added + u64::from(line.starts_with('+')),
                    removed + u64::from(line.starts_with('-')),
                )
            });
    Some(counts)
}

fn extract_claude_tool_result_counts(
    tool_result: &ClaudeToolUseResult,
    pending: &PendingClaudeTool,
) -> (u64, u64) {
    if let Some(counts) = count_claude_structured_patch_lines(&tool_result.structured_patch) {
        return counts;
    }

    if let (Some(old), Some(new)) = (
        tool_result.old_string.as_deref(),
        tool_result.new_string.as_deref(),
    ) {
        return count_replacement_lines(old, new);
    }

    if let (Some(old), Some(new)) = (
        tool_result.original_file.as_deref(),
        tool_result.content.as_deref(),
    ) {
        return count_replacement_lines(old, new);
    }

    if pending.kind == ChangeEventKind::FullWrite {
        if let Some(content) = tool_result.content.as_deref() {
            return (count_lines(content), 0);
        }
    }

    (pending.fallback_added_lines, pending.fallback_removed_lines)
}

// ─────────────────────────────────────────────────────────────────────────────
// Claude session file parser
// ─────────────────────────────────────────────────────────────────────────────

pub(crate) type ClaudeParseResult = (Vec<ParsedEntry>, Vec<ParsedChangeEvent>, usize, bool);

pub(crate) fn parse_claude_session_file(path: &Path) -> ClaudeParseResult {
    tracing::debug!(path = %path.display(), "opening file (claude session)");
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!("Failed to open session file {}: {e}", path.display());
            }
            return (Vec::new(), Vec::new(), 0, false);
        }
    };

    let mut reader = BufReader::new(file);
    let mut state = ClaudeSessionState::new(path);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) => state.push_line(&line),
            Err(e) => {
                tracing::warn!("Failed to read session file {}: {e}", path.display());
                return (Vec::new(), Vec::new(), state.lines_read + 1, false);
            }
        }
    }
    state.finish(path)
}

/// State after reading a prefix, before emitting unmatched tool calls or
/// attaching the latest session metadata. Neither operation may change a
/// checkpoint: a later line can complete a pending tool or rename the session.
#[derive(Clone)]
pub(crate) struct ClaudeSessionState {
    entries: Vec<ParsedEntry>,
    change_events: Vec<ParsedChangeEvent>,
    pending_tools: Vec<Option<PendingClaudeTool>>,
    pending_tool_indices: HashMap<String, usize>,
    completed_tool_ids: HashSet<String>,
    lines_read: usize,
    parse_failures: usize,
    cwd: Option<String>,
    // custom-title, agent-name, ai-title: the first set one names the session.
    titles: [Option<String>; 3],
    fallback_session_key: String,
}

impl ClaudeSessionState {
    pub(crate) fn new(path: &Path) -> Self {
        Self {
            entries: Vec::new(),
            change_events: Vec::new(),
            pending_tools: Vec::new(),
            pending_tool_indices: HashMap::new(),
            completed_tool_ids: HashSet::new(),
            lines_read: 0,
            parse_failures: 0,
            cwd: None,
            titles: Default::default(),
            fallback_session_key: format!("claude:file:{}", path_to_string(path)),
        }
    }

    /// Consume one physical line, including LF/CRLF if present. A final line
    /// without LF can be parsed for a snapshot, but not in a saved checkpoint.
    pub(crate) fn push_line(&mut self, line: &[u8]) {
        let Ok(line) = std::str::from_utf8(line) else {
            self.lines_read += 1;
            return;
        };
        let Self {
            entries,
            change_events,
            pending_tools,
            pending_tool_indices,
            completed_tool_ids,
            lines_read,
            parse_failures,
            cwd,
            titles,
            fallback_session_key,
        } = self;
        *lines_read += 1;

        if line.contains("Title\"") || line.contains("\"agentName\"") {
            if let Ok(t) = serde_json::from_str::<ClaudeTitleLine>(line) {
                let slot = match t.entry_type.as_str() {
                    "custom-title" => Some((0, t.custom_title)),
                    "agent-name" => Some((1, t.agent_name)),
                    "ai-title" => Some((2, t.ai_title)),
                    _ => None,
                };
                if let Some((i, Some(title))) = slot {
                    titles[i] = Some(title).filter(|t| !t.trim().is_empty());
                    return;
                }
            }
        }

        // Fast pre-filter: skip lines that can't contain assistant/tool_result data
        if !line.contains("\"assistant\"") && !line.contains("\"tool_result\"") {
            return;
        }

        let entry: ClaudeJsonlEntry = match serde_json::from_str(line) {
            Ok(entry) => entry,
            Err(_) => {
                *parse_failures += 1;
                return;
            }
        };
        if entry.cwd.is_some() {
            cwd.clone_from(&entry.cwd);
        }
        let ts = match chrono::DateTime::parse_from_rfc3339(&entry.timestamp) {
            Ok(ts) => ts.with_timezone(&Local),
            Err(_) => return,
        };

        match entry.entry_type.as_str() {
            "assistant" => {
                let msg = match &entry.message {
                    Some(message) => message,
                    None => return,
                };
                let model = match &msg.model {
                    Some(model) if !model.starts_with('<') => model.clone(), // skip <synthetic> etc.
                    _ => return,
                };

                let agent_scope = if entry.is_sidechain == Some(true) {
                    AgentScope::Subagent
                } else {
                    AgentScope::Main
                };
                let session_key = match (&entry.session_id, &entry.agent_id, entry.is_sidechain) {
                    (Some(sid), Some(aid), Some(true)) => format!("claude:{sid}:subagent:{aid}"),
                    (Some(sid), _, _) => format!("claude:{sid}:main"),
                    _ => fallback_session_key.clone(),
                };

                let model_key = crate::models::normalized_model_key(&model);
                let unique_hash = create_claude_unique_hash(&entry);
                for (block_index, block) in msg.content.iter().enumerate() {
                    let pending = match block {
                        ClaudeContentBlock::ToolUse { id, name, input } if name == "Edit" => {
                            EditToolInput::deserialize(input).ok().and_then(|edit| {
                                if is_provider_internal_path(&edit.file_path) {
                                    return None;
                                }
                                let replacement_counts =
                                    count_replacement_lines(&edit.old_string, &edit.new_string);
                                Some((
                                    id.clone(),
                                    PendingClaudeTool {
                                        model_key: model_key.clone(),
                                        timestamp: ts,
                                        path: edit.file_path.clone(),
                                        kind: ChangeEventKind::PatchEdit,
                                        fallback_added_lines: replacement_counts.0,
                                        fallback_removed_lines: replacement_counts.1,
                                        confirmed_text_counts: Some(replacement_counts),
                                        dedupe_key: create_claude_tool_dedupe_key(
                                            unique_hash.as_ref(),
                                            id.as_ref(),
                                            block_index,
                                        ),
                                        agent_scope,
                                        session_key: session_key.clone(),
                                    },
                                ))
                            })
                        }
                        ClaudeContentBlock::ToolUse { id, name, input } if name == "Write" => {
                            WriteToolInput::deserialize(input).ok().and_then(|write| {
                                if is_provider_internal_path(&write.file_path) {
                                    return None;
                                }
                                Some((
                                    id.clone(),
                                    PendingClaudeTool {
                                        model_key: model_key.clone(),
                                        timestamp: ts,
                                        path: write.file_path.clone(),
                                        kind: ChangeEventKind::FullWrite,
                                        fallback_added_lines: 0,
                                        fallback_removed_lines: 0,
                                        confirmed_text_counts: write
                                            .content
                                            .as_deref()
                                            .map(|content| (count_lines(content), 0)),
                                        dedupe_key: create_claude_tool_dedupe_key(
                                            unique_hash.as_ref(),
                                            id.as_ref(),
                                            block_index,
                                        ),
                                        agent_scope,
                                        session_key: session_key.clone(),
                                    },
                                ))
                            })
                        }
                        _ => None,
                    };

                    if let Some((tool_id, pending)) = pending {
                        if tool_id
                            .as_ref()
                            .is_some_and(|id| completed_tool_ids.contains(id))
                        {
                            continue;
                        }
                        let idx = pending_tools.len();
                        pending_tools.push(Some(pending));
                        if let Some(tool_id) = tool_id {
                            if let Some(previous) = pending_tool_indices.insert(tool_id, idx) {
                                pending_tools[previous] = None;
                            }
                        }
                    }
                }

                if let Some(usage) = msg.usage.as_ref() {
                    // Append "-fast" to the raw model name when speed is "fast"
                    // so it gets a distinct model key and pricing.
                    let effective_model = if usage.speed.as_deref() == Some("fast") {
                        format!("{model}-fast")
                    } else {
                        model
                    };

                    let total_cw = usage.cache_creation_input_tokens.unwrap_or(0);
                    let (cw_5m, cw_1h) = split_claude_cache_creation(
                        total_cw,
                        usage.cache_creation.as_ref().map(|bd| {
                            (
                                bd.ephemeral_5m_input_tokens.unwrap_or(0),
                                bd.ephemeral_1h_input_tokens.unwrap_or(0),
                            )
                        }),
                    );

                    let web_search_requests = usage
                        .server_tool_use
                        .as_ref()
                        .and_then(|s| s.web_search_requests)
                        .unwrap_or(0);

                    entries.push(ParsedEntry {
                        timestamp: ts,
                        model: effective_model,
                        input_tokens: usage.input_tokens.unwrap_or(0),
                        output_tokens: usage.output_tokens.unwrap_or(0),
                        cache_creation_5m_tokens: cw_5m,
                        cache_creation_1h_tokens: cw_1h,
                        cache_read_tokens: usage.cache_read_input_tokens.unwrap_or(0),
                        web_search_requests,
                        billed_cost: None,
                        unique_hash,
                        session_key: session_key.clone(),
                        agent_scope,
                        session_meta: None,
                    });
                }
            }
            "user" => {
                let Some(msg) = entry.message.as_ref() else {
                    return;
                };
                // Read on the first result that completes a pending tool.
                let mut tool_result: Option<Option<ClaudeToolUseResult>> = None;

                for block in &msg.content {
                    let ClaudeContentBlock::ToolResult {
                        tool_use_id,
                        is_error,
                        content,
                    } = block
                    else {
                        continue;
                    };
                    let Some(idx) = pending_tool_indices.remove(tool_use_id) else {
                        continue;
                    };
                    let Some(pending) = pending_tools.get_mut(idx).and_then(Option::take) else {
                        continue;
                    };
                    completed_tool_ids.insert(tool_use_id.clone());
                    if *is_error == Some(true) {
                        continue;
                    }
                    let tool_result = tool_result.get_or_insert_with(|| {
                        entry.tool_use_result.as_ref().and_then(|raw| {
                            serde_json::from_str::<ClaudeToolUseResult>(raw.get()).ok()
                        })
                    });

                    let path = tool_result
                        .as_ref()
                        .and_then(|result| result.file_path.clone())
                        .filter(|path| !is_provider_internal_path(path))
                        .unwrap_or_else(|| pending.path.clone());
                    let (added_lines, removed_lines) = if let Some(result) = tool_result.as_ref() {
                        extract_claude_tool_result_counts(result, &pending)
                    } else if confirms_text_tool_result(content, &pending) {
                        pending.confirmed_text_counts.unwrap_or((0, 0))
                    } else {
                        (pending.fallback_added_lines, pending.fallback_removed_lines)
                    };

                    change_events.push(ParsedChangeEvent {
                        timestamp: ts,
                        model: pending.model_key,
                        provider: "claude".to_string(),
                        path: path.clone(),
                        kind: pending.kind,
                        added_lines,
                        removed_lines,
                        category: classify_file(&path),
                        dedupe_key: pending.dedupe_key,
                        agent_scope: pending.agent_scope,
                        session_key: pending.session_key,
                    });
                }
            }
            _ => {}
        }
    }

    pub(crate) fn finish(self, path: &Path) -> ClaudeParseResult {
        let Self {
            mut entries,
            mut change_events,
            pending_tools,
            lines_read,
            parse_failures,
            cwd,
            titles,
            ..
        } = self;

        for pending in pending_tools.into_iter().flatten() {
            let path = pending.path.clone();
            change_events.push(ParsedChangeEvent {
                timestamp: pending.timestamp,
                model: pending.model_key,
                provider: "claude".to_string(),
                path: path.clone(),
                kind: pending.kind,
                added_lines: pending.fallback_added_lines,
                removed_lines: pending.fallback_removed_lines,
                category: classify_file(&path),
                dedupe_key: pending.dedupe_key,
                agent_scope: pending.agent_scope,
                session_key: pending.session_key,
            });
        }

        // Warn when a high proportion of candidate lines fail to parse,
        // which may indicate a schema change in the JSONL format.
        if parse_failures > 0 && entries.is_empty() && lines_read > 10 {
            tracing::warn!(
                "All {} candidate lines failed to parse in {}; JSONL schema may have changed",
                parse_failures,
                path.display()
            );
        }

        let [custom, agent, ai] = titles;
        crate::stats::project::attach_session_meta(&mut entries, cwd, custom.or(agent).or(ai));
        (entries, change_events, lines_read, true)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Claude dedup types and functions
// ─────────────────────────────────────────────────────────────────────────────

pub(crate) enum ClaudeDedupeAction {
    Inserted,
    Replaced(usize),
    Skipped,
}

/// Prefix of the `message.id` that `usage::claude_otel` writes for requests it
/// received over OpenTelemetry; their unique hash is `otel:<request id>`.
pub(crate) const OTEL_MESSAGE_ID: &str = "otel";

/// `(request id, from the OTel ledger)` for a Claude unique hash: session
/// logs hash as `<message id>:<request id>`, the OTel ledger as
/// `otel:<request id>`. Neither id contains a colon.
fn claude_request_of(unique_hash: &str) -> Option<(&str, bool)> {
    let (head, request_id) = unique_hash.rsplit_once(':')?;
    if request_id.is_empty() {
        return None;
    }
    Some((request_id, head == OTEL_MESSAGE_ID))
}

fn is_otel_entry(entry: &ParsedEntry) -> bool {
    entry
        .unique_hash
        .as_deref()
        .and_then(claude_request_of)
        .is_some_and(|(_, otel)| otel)
}

pub(crate) fn upsert_claude_entry(
    entries: &mut Vec<ParsedEntry>,
    processed_hashes: &mut HashMap<String, usize>,
    entry: ParsedEntry,
) -> ClaudeDedupeAction {
    let Some(unique_hash) = entry.unique_hash.clone() else {
        entries.push(entry);
        return ClaudeDedupeAction::Inserted;
    };

    // A request logged by a Claude Code session and also received over OTel
    // must count once. Requests are indexed under `req:<id>` in the same map;
    // the session log wins whichever of the two arrives first.
    let request_key = claude_request_of(&unique_hash).map(|(id, otel)| (format!("req:{id}"), otel));
    if let Some((key, otel)) = &request_key {
        if let Some(existing_idx) = processed_hashes.get(key).copied() {
            match (*otel, is_otel_entry(&entries[existing_idx])) {
                (true, false) => return ClaudeDedupeAction::Skipped,
                (false, true) => {
                    entries[existing_idx] = entry;
                    processed_hashes.insert(unique_hash, existing_idx);
                    return ClaudeDedupeAction::Replaced(existing_idx);
                }
                _ => {}
            }
        }
    }

    if let Some(existing_idx) = processed_hashes.get(&unique_hash).copied() {
        if should_prefer_claude_entry(&entry, &entries[existing_idx]) {
            entries[existing_idx] = entry;
            ClaudeDedupeAction::Replaced(existing_idx)
        } else {
            ClaudeDedupeAction::Skipped
        }
    } else {
        let idx = entries.len();
        entries.push(entry);
        processed_hashes.insert(unique_hash, idx);
        if let Some((key, _)) = request_key {
            processed_hashes.entry(key).or_insert(idx);
        }
        ClaudeDedupeAction::Inserted
    }
}

pub(crate) fn upsert_claude_change_event(
    change_events: &mut Vec<ParsedChangeEvent>,
    processed_change_keys: &mut HashMap<String, usize>,
    change_event: ParsedChangeEvent,
) -> ClaudeDedupeAction {
    let Some(dedupe_key) = change_event.dedupe_key.clone() else {
        change_events.push(change_event);
        return ClaudeDedupeAction::Inserted;
    };

    if let Some(existing_idx) = processed_change_keys.get(&dedupe_key).copied() {
        if should_prefer_claude_change_event(&change_event, &change_events[existing_idx]) {
            change_events[existing_idx] = change_event;
            ClaudeDedupeAction::Replaced(existing_idx)
        } else {
            ClaudeDedupeAction::Skipped
        }
    } else {
        let idx = change_events.len();
        change_events.push(change_event);
        processed_change_keys.insert(dedupe_key, idx);
        ClaudeDedupeAction::Inserted
    }
}

/// Read all Claude assistant entries from JSONL files under `projects_dir`,
/// optionally filtering to entries on or after `since`.
pub(crate) fn read_claude_entries_with_debug(
    projects_dir: &Path,
    since: Option<chrono::NaiveDate>,
) -> (Vec<ParsedEntry>, ProviderReadDebug) {
    let mut entries = Vec::new();
    let mut processed_hashes = HashMap::new();
    let files = glob_jsonl_files(projects_dir);
    let mut report = ProviderReadDebug {
        provider: String::from("claude"),
        root_dir: path_to_string(projects_dir),
        root_exists: projects_dir.exists(),
        since: since.map(|date| date.format("%Y-%m-%d").to_string()),
        strategy: String::from("recursive-jsonl-glob"),
        discovered_paths: files.len(),
        ..ProviderReadDebug::default()
    };

    for path in files {
        // Skip files that haven't been modified since the since date.
        // This avoids reading hundreds of old files for short time periods.
        if let Some(since_date) = since {
            if !modified_since(&path, since_date) {
                report.skipped_paths += 1;
                report.skipped_by_mtime += 1;
                push_sample_path(&mut report.sample_skipped_paths, &path);
                continue;
            }
        }
        report.attempted_paths += 1;
        push_sample_path(&mut report.sample_paths, &path);

        let (parsed_entries, _change_events, lines_read, opened) = parse_claude_session_file(&path);
        report.lines_read += lines_read;
        if opened {
            report.opened_paths += 1;
        } else {
            report.failed_paths += 1;
            continue;
        }

        for entry in parsed_entries {
            if since.is_some_and(|since_date| entry.timestamp.date_naive() < since_date) {
                continue;
            }
            let _ = upsert_claude_entry(&mut entries, &mut processed_hashes, entry);
        }
    }
    report.emitted_entries = entries.len();
    (entries, report)
}

#[allow(dead_code)]
pub(crate) fn read_claude_entries(
    projects_dir: &Path,
    since: Option<chrono::NaiveDate>,
) -> Vec<ParsedEntry> {
    read_claude_entries_with_debug(projects_dir, since).0
}

// Re-export count_lines and is_provider_internal_path for tests in parser.rs
#[cfg(test)]
pub(crate) fn test_count_lines(s: &str) -> u64 {
    count_lines(s)
}

#[cfg(test)]
pub(crate) fn test_is_provider_internal_path(path: &str) -> bool {
    is_provider_internal_path(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Local, TimeZone};

    #[test]
    fn claude_resume_keeps_pending_tools_and_latest_metadata() {
        let path = Path::new("claude.jsonl");
        let assistant = r#"{"type":"assistant","cwd":"/old","timestamp":"2026-10-22T10:00:00Z","requestId":"req","sessionId":"session","message":{"id":"msg","model":"claude-opus-4-6","usage":{"output_tokens":24},"content":[{"type":"tool_use","name":"Write","id":"tool","input":{"file_path":"src/lib.rs","content":"a\nb\n"}}]}}"#;
        let result = r#"{"type":"user","cwd":"/new","timestamp":"2026-10-22T10:00:01Z","message":{"content":[{"type":"tool_result","tool_use_id":"tool","content":[{"type":"text","text":"File created successfully at: src/lib.rs"}]}]}}"#;
        let title = r#"{"type":"custom-title","customTitle":"Renamed"}"#;
        let lines = [
            assistant.as_bytes(),
            b"\xff\r\n",
            result.as_bytes(),
            title.as_bytes(),
        ];

        let mut prefix = ClaudeSessionState::new(path);
        for (split, line) in lines.iter().enumerate() {
            let mut resumed = prefix.clone();
            for remaining in &lines[split..] {
                resumed.push_line(remaining);
            }
            let (entries, changes, lines_read, opened) = resumed.finish(path);
            assert!(opened);
            assert_eq!(lines_read, 4);
            assert_eq!(entries.len(), 1);
            assert_eq!(changes.len(), 1);
            assert_eq!(entries[0].unique_hash.as_deref(), Some("msg:req"));
            assert_eq!(entries[0].output_tokens, 24);
            assert_eq!(entries[0].session_key, "claude:session:main");
            let meta = entries[0].session_meta.as_deref().unwrap();
            assert_eq!(meta.cwd.as_deref(), Some("/new"));
            assert_eq!(meta.title.as_deref(), Some("Renamed"));
            assert_eq!(changes[0].path, "src/lib.rs");
            assert_eq!(changes[0].dedupe_key.as_deref(), Some("msg:req:tool"));
            assert_eq!((changes[0].added_lines, changes[0].removed_lines), (2, 0));

            prefix.push_line(line);
            if split == 0 {
                let (entries, changes, _, _) = prefix.clone().finish(path);
                assert_eq!(
                    entries[0].session_meta.as_deref().unwrap().cwd.as_deref(),
                    Some("/old")
                );
                assert_eq!(changes.len(), 1);
                assert_eq!(changes[0].added_lines, 0);
            }
        }
    }

    fn parse_lines(lines: &[&str]) -> ClaudeParseResult {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("session.jsonl");
        fs::write(&path, lines.join("\n")).unwrap();
        parse_claude_session_file(&path)
    }

    const EDIT_LINE: &str = r#"{"type":"assistant","cwd":"/a","timestamp":"2026-03-21T10:00:00+00:00","requestId":"req_1","message":{"id":"msg_1","model":"claude-opus-4-6-20260301","role":"assistant","content":[{"type":"tool_use","id":"tu_1","name":"Edit","input":{"file_path":"src/main.rs","old_string":"a","new_string":"b\nc"}}],"usage":{"input_tokens":100,"output_tokens":50}}}"#;

    #[test]
    fn a_tool_result_line_moves_the_working_directory() {
        let read_result = r#"{"type":"user","cwd":"/b","timestamp":"2026-03-21T10:00:01+00:00","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu_read","content":"file text"}]},"toolUseResult":{"file":{"content":"file text"}}}"#;
        let (entries, changes, _, _) = parse_lines(&[EDIT_LINE, read_result]);
        assert_eq!(entries.len(), 1);
        let meta = entries[0].session_meta.as_deref().unwrap();
        assert_eq!(meta.cwd.as_deref(), Some("/b"));
        // The Edit stays pending: its fallback counts.
        assert_eq!(changes.len(), 1);
        assert_eq!((changes[0].added_lines, changes[0].removed_lines), (2, 1));
    }

    #[test]
    fn a_result_beside_an_unrelated_one_still_completes_its_edit() {
        let results = r#"{"type":"user","timestamp":"2026-03-21T10:00:01+00:00","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu_other","content":"x"},{"type":"tool_result","tool_use_id":"tu_1","content":"Applied"}]},"toolUseResult":{"filePath":"src/real.rs","structuredPatch":[{"lines":["@@","+x","+y","+z"]}]}}"#;
        let (_, changes, _, _) = parse_lines(&[EDIT_LINE, results]);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].path, "src/real.rs");
        assert_eq!((changes[0].added_lines, changes[0].removed_lines), (3, 0));
    }

    fn entry(output: u64, scope: AgentScope) -> ParsedEntry {
        ParsedEntry {
            timestamp: Local
                .with_ymd_and_hms(2026, 3, 15, 12, 0, 0)
                .single()
                .unwrap(),
            model: String::from("claude-opus-4-6"),
            input_tokens: 10,
            output_tokens: output,
            cache_creation_5m_tokens: 0,
            cache_creation_1h_tokens: 0,
            cache_read_tokens: 0,
            web_search_requests: 0,
            billed_cost: None,
            unique_hash: Some(String::from("msg:req")),
            session_key: String::from("s"),
            agent_scope: scope,
            session_meta: None,
        }
    }

    #[test]
    fn prefer_main_when_output_tied() {
        let main = entry(100, AgentScope::Main);
        let sub = entry(100, AgentScope::Subagent);
        assert!(
            should_prefer_claude_entry(&main, &sub),
            "Main should replace Subagent on an output tie"
        );
        assert!(
            !should_prefer_claude_entry(&sub, &main),
            "Subagent must not replace Main on an output tie"
        );
    }

    fn hashed(hash: &str, output: u64) -> ParsedEntry {
        ParsedEntry {
            unique_hash: Some(hash.to_string()),
            ..entry(output, AgentScope::Main)
        }
    }

    fn upsert_all(list: Vec<ParsedEntry>) -> Vec<ParsedEntry> {
        let mut entries = Vec::new();
        let mut hashes = HashMap::new();
        for e in list {
            let _ = upsert_claude_entry(&mut entries, &mut hashes, e);
        }
        entries
    }

    #[test]
    fn otel_request_already_in_a_session_log_is_skipped() {
        let out = upsert_all(vec![hashed("msg_1:req_A", 50), hashed("otel:req_A", 50)]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].unique_hash.as_deref(), Some("msg_1:req_A"));
    }

    #[test]
    fn session_log_replaces_an_earlier_otel_copy() {
        let out = upsert_all(vec![
            hashed("otel:req_A", 50),
            hashed("msg_1:req_A", 40),
            hashed("otel:req_A", 60), // a re-sent OTel copy still loses to the log
            hashed("msg_1:req_A", 45), // later streamed line of the same message
        ]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].unique_hash.as_deref(), Some("msg_1:req_A"));
        assert_eq!(out[0].output_tokens, 45);
    }

    #[test]
    fn otel_only_and_distinct_requests_all_count() {
        let out = upsert_all(vec![
            hashed("otel:req_A", 1),
            hashed("otel:req_A", 1), // duplicate delivery
            hashed("otel:req_B", 2),
            hashed("msg_1:req_C", 3),
            hashed("msg_no_request", 4),
        ]);
        let mut hashes: Vec<_> = out.iter().map(|e| e.unique_hash.clone().unwrap()).collect();
        hashes.sort();
        assert_eq!(
            hashes,
            ["msg_1:req_C", "msg_no_request", "otel:req_A", "otel:req_B"]
        );
    }

    #[test]
    fn split_cache_defaults_missing_breakdown_to_1h() {
        assert_eq!(split_claude_cache_creation(50, None), (0, 50));
        assert_eq!(split_claude_cache_creation(50, Some((20, 30))), (20, 30));
    }
}
