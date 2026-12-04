use chrono::{DateTime, Local, NaiveDate, TimeZone};
use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use super::parser::{path_to_string, ParsedEntry, SessionParseResult};

/// Windows: CREATE_NO_WINDOW flag prevents a console window from flashing.
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// ─────────────────────────────────────────────────────────────────────────────
// Cursor helpers (local probe + remote API)
//
// Three remote auth paths are supported, dispatched from the active credential:
//
//   • Admin API key (`key_…` prefix) → Basic auth against
//     `https://api.cursor.com/teams/filtered-usage-events`. Enterprise admins
//     only.
//   • Dashboard session token (`WorkosCursorSessionToken` cookie value
//     manually pasted by the user) → cookie auth against
//     `https://cursor.com/api/dashboard/get-filtered-usage-events`.
//     Works for individual Pro/Pro+/Ultra users.
//   • IDE bearer token (auto-detected from `cursorAuth/accessToken` in
//     Cursor IDE's `state.vscdb`) → Bearer auth against
//     `https://api2.cursor.sh/aiserver.v1.DashboardService/GetFilteredUsageEvents`
//     (Connect-Web protocol). This is the **zero-config** path: as long as
//     the user is signed into Cursor IDE on the same machine, no manual
//     paste is required. Cursor IDE refreshes the access token on its own
//     schedule; we just re-read state.vscdb before each remote call.
// ─────────────────────────────────────────────────────────────────────────────

// 50 × 100 = 5000 events per chunk. A full page cap starts another chunk
// ending 1 ms before the oldest event, up to CURSOR_API_MAX_CHUNKS.
const CURSOR_API_MAX_PAGES: usize = 50;
const CURSOR_API_MAX_CHUNKS: usize = 12;
const CURSOR_API_PAGE_SIZE: usize = 100;
const CURSOR_API_KEY_ENV: &str = "CURSOR_API_KEY";
const CURSOR_SESSION_TOKEN_ENV: &str = "CURSOR_SESSION_TOKEN";
const CURSOR_USER_DIR_ENV: &str = "CURSOR_USER_DIR";
const CURSOR_IDE_ACCESS_TOKEN_KEY: &str = "cursorAuth/accessToken";

static CURSOR_LAST_WARNING: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static CURSOR_SECRET_OVERRIDE: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static CURSOR_IDE_TOKEN: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static CURSOR_STORAGE_BACKEND: OnceLock<Mutex<crate::secrets::StorageBackend>> = OnceLock::new();

fn cursor_warning_cell() -> &'static Mutex<Option<String>> {
    CURSOR_LAST_WARNING.get_or_init(|| Mutex::new(None))
}

fn cursor_secret_override_cell() -> &'static Mutex<Option<String>> {
    CURSOR_SECRET_OVERRIDE.get_or_init(|| Mutex::new(None))
}

fn cursor_ide_token_cell() -> &'static Mutex<Option<String>> {
    CURSOR_IDE_TOKEN.get_or_init(|| Mutex::new(None))
}

fn cursor_storage_backend_cell() -> &'static Mutex<crate::secrets::StorageBackend> {
    CURSOR_STORAGE_BACKEND.get_or_init(|| Mutex::new(crate::secrets::StorageBackend::None))
}

fn normalize_optional_secret(value: Option<String>) -> Option<String> {
    value
        .map(|raw| raw.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Bumped by every set of the Cursor secret, under this lock.
static CURSOR_AUTH_VERSION: Mutex<u64> = Mutex::new(0);

/// The version of the Cursor secret now set: see
/// [`set_cursor_auth_config_if_unchanged`].
pub(crate) fn cursor_auth_version() -> u64 {
    *CURSOR_AUTH_VERSION
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn set_cursor_auth_config(
    api_key: Option<String>,
    backend: crate::secrets::StorageBackend,
) -> CursorAuthStatus {
    let mut version = CURSOR_AUTH_VERSION
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    store_cursor_auth_config(&mut version, api_key, backend);
    drop(version);
    cursor_auth_status()
}

/// [`set_cursor_auth_config`] unless another set came since `version`: a
/// background read of the stored secret, begun before a newer set, must not
/// undo it. Returns whether it set it.
pub(crate) fn set_cursor_auth_config_if_unchanged(
    version: u64,
    api_key: Option<String>,
    backend: crate::secrets::StorageBackend,
) -> bool {
    let mut current = CURSOR_AUTH_VERSION
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if *current != version {
        return false;
    }
    store_cursor_auth_config(&mut current, api_key, backend);
    true
}

fn store_cursor_auth_config(
    version: &mut u64,
    api_key: Option<String>,
    backend: crate::secrets::StorageBackend,
) {
    *version += 1;
    if let Ok(mut guard) = cursor_secret_override_cell().lock() {
        *guard = normalize_optional_secret(api_key);
    }
    if let Ok(mut guard) = cursor_storage_backend_cell().lock() {
        *guard = backend;
    }
    set_cursor_warning(None);
}

pub(crate) fn set_cursor_warning(message: Option<String>) {
    if let Ok(mut guard) = cursor_warning_cell().lock() {
        *guard = message;
    }
}

pub(crate) fn cursor_last_warning() -> Option<String> {
    cursor_warning_cell()
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CursorAuthStatus {
    pub source: String,
    pub configured: bool,
    pub message: String,
    pub last_warning: Option<String>,
    pub storage_backend: crate::secrets::StorageBackend,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CursorAuth {
    Admin(String),
    Dashboard(String),
    IdeBearer(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorAuthKind {
    Admin,
    Dashboard,
    IdeBearer,
}

impl CursorAuth {
    pub(crate) fn kind(&self) -> CursorAuthKind {
        match self {
            CursorAuth::Admin(_) => CursorAuthKind::Admin,
            CursorAuth::Dashboard(_) => CursorAuthKind::Dashboard,
            CursorAuth::IdeBearer(_) => CursorAuthKind::IdeBearer,
        }
    }
}

pub(crate) fn classify_cursor_secret(secret: &str) -> Option<CursorAuth> {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("key_") {
        Some(CursorAuth::Admin(trimmed.to_string()))
    } else {
        Some(CursorAuth::Dashboard(trimmed.to_string()))
    }
}

pub(crate) fn choose_cursor_auth(
    api_key_env: Option<&str>,
    session_token_env: Option<&str>,
    secret_override: Option<&str>,
    ide_token: Option<&str>,
) -> Option<CursorAuth> {
    secret_override
        .and_then(classify_cursor_secret)
        .or_else(|| session_token_env.and_then(classify_cursor_secret))
        .or_else(|| api_key_env.and_then(classify_cursor_secret))
        .or_else(|| {
            let trimmed = ide_token?.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(CursorAuth::IdeBearer(trimmed.to_string()))
            }
        })
}

pub(crate) fn cursor_auth_status() -> CursorAuthStatus {
    let last_warning = cursor_last_warning();
    let storage_backend = cursor_storage_backend_cell()
        .lock()
        .map(|guard| *guard)
        .unwrap_or_default();
    match resolve_cursor_auth() {
        Some(CursorAuth::Admin(_)) => CursorAuthStatus {
            source: String::from("admin_api_key"),
            configured: true,
            message: String::from(
                "Cursor Enterprise admin API key is configured. Detailed events come from api.cursor.com.",
            ),
            last_warning,
            storage_backend,
        },
        Some(CursorAuth::Dashboard(_)) => CursorAuthStatus {
            source: String::from("dashboard_session"),
            configured: true,
            message: String::from(
                "Cursor dashboard session token is configured. Detailed events come from cursor.com/api/dashboard.",
            ),
            last_warning,
            storage_backend,
        },
        Some(CursorAuth::IdeBearer(_)) => CursorAuthStatus {
            source: String::from("ide_bearer"),
            configured: true,
            message: String::from(
                "Auto-detected from your Cursor IDE login. Detailed events come from api2.cursor.sh; the access token refreshes silently as long as Cursor IDE stays signed in.",
            ),
            last_warning,
            storage_backend,
        },
        None => CursorAuthStatus {
            source: String::from("missing"),
            configured: false,
            message: String::from(
                "No Cursor credentials available. Sign into Cursor IDE on this machine for zero-config access, or paste a dashboard session token / Enterprise admin API key.",
            ),
            last_warning,
            storage_backend,
        },
    }
}

fn parse_u64_value(value: Option<&Value>) -> u64 {
    match value {
        Some(Value::Number(num)) => num.as_u64().unwrap_or(0),
        Some(Value::String(text)) => text.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    }
}

fn parse_cursor_timestamp(value: Option<&Value>) -> Option<DateTime<Local>> {
    match value {
        Some(Value::Number(num)) => {
            let raw = num.as_i64()?;
            let (seconds, nanos) = if raw > 10_000_000_000 {
                (raw / 1_000, ((raw % 1_000) * 1_000_000) as u32)
            } else {
                (raw, 0)
            };
            let utc = chrono::DateTime::<chrono::Utc>::from_timestamp(seconds, nanos)?;
            Some(utc.with_timezone(&Local))
        }
        Some(Value::String(text)) => {
            if let Ok(raw) = text.trim().parse::<i64>() {
                return parse_cursor_timestamp(Some(&Value::Number(raw.into())));
            }
            chrono::DateTime::parse_from_rfc3339(text)
                .map(|dt| dt.with_timezone(&Local))
                .ok()
        }
        _ => None,
    }
}

fn parse_cursor_usage_from_object(
    map: &serde_json::Map<String, Value>,
) -> Option<(u64, u64, u64, u64)> {
    let input = parse_u64_value(
        map.get("inputTokens")
            .or_else(|| map.get("input_tokens"))
            .or_else(|| map.get("promptTokens"))
            .or_else(|| map.get("prompt_tokens")),
    );
    let output = parse_u64_value(
        map.get("outputTokens")
            .or_else(|| map.get("output_tokens"))
            .or_else(|| map.get("completionTokens"))
            .or_else(|| map.get("completion_tokens")),
    );
    let cache_read = parse_u64_value(
        map.get("cacheReadTokens")
            .or_else(|| map.get("cache_read_tokens"))
            .or_else(|| map.get("cached_input_tokens")),
    );
    let cache_write = parse_u64_value(
        map.get("cacheWriteTokens")
            .or_else(|| map.get("cache_write_tokens"))
            .or_else(|| map.get("cache_creation_input_tokens")),
    );

    if input == 0 && output == 0 && cache_read == 0 && cache_write == 0 {
        None
    } else {
        Some((input, output, cache_read, cache_write))
    }
}

fn collect_cursor_entries_from_value(
    value: &Value,
    session_key: &str,
    entries: &mut Vec<ParsedEntry>,
) {
    match value {
        Value::Object(map) => {
            let usage_map = map
                .get("tokenUsage")
                .and_then(Value::as_object)
                .or_else(|| map.get("usage").and_then(Value::as_object))
                .or(Some(map));

            if let Some(tokens_obj) = usage_map {
                if let Some((input, output, cache_read, cache_write)) =
                    parse_cursor_usage_from_object(tokens_obj)
                {
                    let timestamp = parse_cursor_timestamp(
                        map.get("timestamp")
                            .or_else(|| map.get("time"))
                            .or_else(|| map.get("createdAt"))
                            .or_else(|| map.get("created_at")),
                    )
                    .unwrap_or_else(Local::now);
                    let model = map
                        .get("model")
                        .or_else(|| map.get("modelName"))
                        .or_else(|| map.get("model_name"))
                        .and_then(Value::as_str)
                        .unwrap_or("cursor-unknown")
                        .to_string();
                    let unique_hash = map
                        .get("id")
                        .or_else(|| map.get("eventId"))
                        .and_then(Value::as_str)
                        .map(ToString::to_string);
                    entries.push(ParsedEntry {
                        timestamp,
                        model: model.into(),
                        input_tokens: input,
                        output_tokens: output,
                        cache_creation_5m_tokens: 0,
                        cache_creation_1h_tokens: cache_write,
                        cache_read_tokens: cache_read,
                        web_search_requests: 0,
                        billed_cost: None,
                        unique_hash: unique_hash.map(Into::into),
                        session_key: session_key.into(),
                        agent_scope: crate::stats::subagent::AgentScope::Main,
                        session_meta: None,
                    });
                }
            }

            for (key, nested) in map {
                if key == "tokenUsage" || key == "usage" {
                    continue;
                }
                collect_cursor_entries_from_value(nested, session_key, entries);
            }
        }
        Value::Array(values) => {
            for nested in values {
                collect_cursor_entries_from_value(nested, session_key, entries);
            }
        }
        _ => {}
    }
}

// Cursor rewrites whole documents, and usage may be nested under arbitrary keys.
// Walk the complete JSON, retaining the fields the collector reads and only
// the other branches that contain any of those fields. In particular, large
// conversation strings and tool payloads need not become owned Values.
struct CursorUsageTree(Value);

impl<'de> Deserialize<'de> for CursorUsageTree {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct UsageVisitor;

        impl<'de> Visitor<'de> for UsageVisitor {
            type Value = CursorUsageTree;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a Cursor session JSON value")
            }

            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                // Borrow unescaped keys from the input. Escaped keys still
                // compare by decoded value, including for duplicate handling.
                #[derive(Deserialize)]
                #[serde(transparent)]
                struct Key<'a>(#[serde(borrow)] Cow<'a, str>);

                let mut fields = serde_json::Map::new();
                while let Some(Key(key)) = map.next_key()? {
                    if matches!(
                        key.as_ref(),
                        "tokenUsage"
                            | "usage"
                            | "timestamp"
                            | "time"
                            | "createdAt"
                            | "created_at"
                            | "model"
                            | "modelName"
                            | "model_name"
                            | "id"
                            | "eventId"
                            | "inputTokens"
                            | "input_tokens"
                            | "promptTokens"
                            | "prompt_tokens"
                            | "outputTokens"
                            | "output_tokens"
                            | "completionTokens"
                            | "completion_tokens"
                            | "cacheReadTokens"
                            | "cache_read_tokens"
                            | "cached_input_tokens"
                            | "cacheWriteTokens"
                            | "cache_write_tokens"
                            | "cache_creation_input_tokens"
                    ) {
                        // Even a null or non-scalar field can shadow an alias.
                        fields.insert(key.into_owned(), map.next_value()?);
                    } else {
                        let CursorUsageTree(child) = map.next_value()?;
                        if child.is_null() {
                            // serde_json::Value keeps the last duplicate key.
                            fields.remove(key.as_ref());
                        } else {
                            fields.insert(key.into_owned(), child);
                        }
                    }
                }
                Ok(CursorUsageTree(if fields.is_empty() {
                    Value::Null
                } else {
                    Value::Object(fields)
                }))
            }

            fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Self::Value, S::Error> {
                let mut children = Vec::new();
                while let Some(CursorUsageTree(child)) = seq.next_element()? {
                    if !child.is_null() {
                        children.push(child);
                    }
                }
                Ok(CursorUsageTree(if children.is_empty() {
                    Value::Null
                } else {
                    Value::Array(children)
                }))
            }

            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(CursorUsageTree(Value::Null))
            }

            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(CursorUsageTree(Value::Null))
            }

            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(CursorUsageTree(Value::Null))
            }

            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(CursorUsageTree(Value::Null))
            }

            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(CursorUsageTree(Value::Null))
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(CursorUsageTree(Value::Null))
            }
        }

        deserializer.deserialize_any(UsageVisitor)
    }
}

pub(crate) fn parse_cursor_session_file(path: &Path) -> SessionParseResult {
    tracing::trace!(path = %path.display(), "opening file (cursor session)");
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) => {
            tracing::warn!(
                path = %path_to_string(path),
                error = %error,
                "Failed to open Cursor chat session file"
            );
            return (Vec::new(), Vec::new(), 0, false);
        }
    };
    let mut content = Vec::new();
    if let Err(error) = file.read_to_end(&mut content) {
        tracing::warn!(path = %path_to_string(path), %error, "Failed to read Cursor chat session file");
        return (Vec::new(), Vec::new(), 0, false);
    }
    let (content, lines_read) = match std::str::from_utf8(&content) {
        Ok(text) => (Cow::Borrowed(text), text.lines().count()),
        Err(_) => {
            // Keep the previous recovery behavior: discard invalid UTF-8
            // lines and try the remaining document before parsing line by line.
            let mut text = String::new();
            let mut lines_read = 0;
            for line in content.split_inclusive(|&byte| byte == b'\n') {
                lines_read += 1;
                if let Ok(line) = std::str::from_utf8(line) {
                    text.push_str(line);
                }
            }
            (Cow::Owned(text), lines_read)
        }
    };
    let session_key = format!("cursor-file:{}", path_to_string(path));

    let mut entries = Vec::new();
    if let Ok(CursorUsageTree(value)) = serde_json::from_str(&content) {
        collect_cursor_entries_from_value(&value, &session_key, &mut entries);
    } else {
        let mut parsed_lines = 0usize;
        for line in content.lines() {
            if let Ok(CursorUsageTree(value)) = serde_json::from_str(line) {
                parsed_lines += 1;
                collect_cursor_entries_from_value(&value, &session_key, &mut entries);
            }
        }
        if parsed_lines == 0 && lines_read > 0 {
            tracing::warn!(
                path = %path_to_string(path),
                lines_read,
                "Cursor chat session file could not be parsed as JSON"
            );
        }
    }

    (entries, Vec::new(), lines_read, true)
}

pub(crate) fn cursor_global_state_path_from_env() -> Option<PathBuf> {
    let raw = std::env::var(CURSOR_USER_DIR_ENV).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    if path.file_name().is_some_and(|name| name == "state.vscdb") {
        return Some(path);
    }
    if path.file_name().is_some_and(|name| name == "globalStorage") {
        return Some(path.join("state.vscdb"));
    }
    if path.file_name().is_some_and(|name| name == "User") {
        return Some(path.join("globalStorage").join("state.vscdb"));
    }
    Some(path.join("User").join("globalStorage").join("state.vscdb"))
}

pub(crate) fn read_cursor_state_value_from_sqlite3(
    db_path: &Path,
    key: &str,
) -> Result<Option<String>, String> {
    if !db_path.is_file() {
        return Err(format!(
            "Cursor state DB not found at {}",
            path_to_string(db_path)
        ));
    }
    let query = format!("SELECT value FROM ItemTable WHERE key = '{key}' LIMIT 1;");
    let mut cmd = Command::new("sqlite3");
    cmd.arg(db_path).arg(&query);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd.output().map_err(|e| {
        format!(
            "Failed to run sqlite3 for Cursor state DB {}: {e}",
            path_to_string(db_path)
        )
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "sqlite3 failed reading Cursor state DB {} with status {}{}",
            path_to_string(db_path),
            output.status,
            if stderr.trim().is_empty() {
                String::new()
            } else {
                format!(": {}", stderr.trim())
            }
        ));
    }
    let text = String::from_utf8(output.stdout).map_err(|e| {
        format!(
            "Cursor state DB token output was not valid UTF-8 at {}: {e}",
            path_to_string(db_path)
        )
    })?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(trimmed.to_string()))
    }
}

pub(crate) fn read_cursor_cached_email() -> Option<String> {
    let path = cursor_global_state_path_from_env()
        .or_else(crate::paths::cursor_global_state_vscdb_default)?;
    read_cursor_state_value_from_sqlite3(&path, "cursorAuth/cachedEmail")
        .ok()
        .flatten()
        .map(|email| email.trim().to_string())
        .filter(|email| email.contains('@'))
}

pub(crate) fn resolve_cursor_auth() -> Option<CursorAuth> {
    let api_key_env = std::env::var(CURSOR_API_KEY_ENV).ok();
    let session_token_env = std::env::var(CURSOR_SESSION_TOKEN_ENV).ok();
    let secret_override = cursor_secret_override_cell()
        .lock()
        .ok()
        .and_then(|guard| guard.clone());
    let ide_token = cursor_ide_token_cell()
        .lock()
        .ok()
        .and_then(|guard| guard.clone());
    choose_cursor_auth(
        api_key_env.as_deref(),
        session_token_env.as_deref(),
        secret_override.as_deref(),
        ide_token.as_deref(),
    )
}

/// `(mtime, len)` of Cursor's state DB and of its WAL, where the IDE writes
/// first. Taken from the files themselves: on Windows a directory listing
/// lags behind a file that is still open for writing.
type StateDbStamp = [Option<(SystemTime, u64)>; 2];

fn state_db_stamp(db_path: &Path) -> StateDbStamp {
    let stamp = |path: &Path| {
        let meta = fs::metadata(path).ok()?;
        Some((meta.modified().ok()?, meta.len()))
    };
    let mut wal = db_path.as_os_str().to_owned();
    wal.push("-wal");
    [stamp(db_path), stamp(Path::new(&wal))]
}

fn cursor_state_db_path() -> Option<PathBuf> {
    cursor_global_state_path_from_env().or_else(crate::paths::cursor_global_state_vscdb_default)
}

/// An IDE token read, with the DB path and stamp it was read at.
type TokenRead = (PathBuf, StateDbStamp, Option<String>);

/// The IDE token last read: while the (multi-GB) DB is unchanged, a read
/// costs two stats, not a `sqlite3` spawn. [`forget_cursor_ide_token`] drops
/// it when the API rejects it.
static CURSOR_IDE_TOKEN_READ: Mutex<Option<TokenRead>> = Mutex::new(None);

pub(crate) fn read_cursor_ide_access_token() -> Option<String> {
    let path = cursor_state_db_path()?;
    let stamp = state_db_stamp(&path);
    let mut last = CURSOR_IDE_TOKEN_READ
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    read_unless_unchanged(&mut last, path, stamp, |path| {
        // Cursor now wraps the token with Electron safeStorage; unwrap it (a
        // bare JWT from older builds passes straight through).
        let raw = read_cursor_state_value_from_sqlite3(path, CURSOR_IDE_ACCESS_TOKEN_KEY)?;
        Ok(raw.and_then(|value| super::cursor_safe_storage::decrypt_cursor_token(&value)))
    })
}

/// The token `read` finds at `path`, or the one `last` holds while the DB
/// still has the stamp it was read at. A failed read is not remembered: it
/// may be a lock the IDE holds.
fn read_unless_unchanged(
    last: &mut Option<TokenRead>,
    path: PathBuf,
    stamp: StateDbStamp,
    read: impl FnOnce(&Path) -> Result<Option<String>, String>,
) -> Option<String> {
    if let Some((read_path, read_stamp, token)) = last.as_ref() {
        if *read_path == path && *read_stamp == stamp {
            return token.clone();
        }
    }
    let token = read(&path)
        .ok()?
        .map(|raw| raw.trim().to_string())
        .filter(|token| !token.is_empty());
    *last = Some((path, stamp, token.clone()));
    token
}

/// The API rejected the IDE token: read it from the DB again next time.
pub(crate) fn forget_cursor_ide_token() {
    if let Ok(mut read) = CURSOR_IDE_TOKEN_READ.lock() {
        *read = None;
    }
}

/// Whether Cursor IDE wrote its state DB since the last call: it is in use
/// here, so its usage and meters may be moving. False on the first call.
pub(crate) fn cursor_ide_touched() -> bool {
    static SEEN: Mutex<Option<StateDbStamp>> = Mutex::new(None);
    let Some(path) = cursor_state_db_path() else {
        return false;
    };
    let stamp = state_db_stamp(&path);
    let Ok(mut seen) = SEEN.lock() else {
        return false;
    };
    let touched = seen.is_some_and(|last| last != stamp);
    *seen = Some(stamp);
    touched
}

fn refresh_cursor_ide_token() {
    let was_primed = cursor_ide_token_cell()
        .lock()
        .ok()
        .map(|g| g.is_some())
        .unwrap_or(false);
    if !was_primed {
        return;
    }
    if let Some(token) = read_cursor_ide_access_token() {
        if let Ok(mut guard) = cursor_ide_token_cell().lock() {
            *guard = Some(token);
        }
    }
}

/// Read the IDE token afresh (at launch, or when the user retries).
pub(crate) fn prime_ide_access_token() -> bool {
    forget_cursor_ide_token();
    if let Some(token) = read_cursor_ide_access_token() {
        if let Ok(mut guard) = cursor_ide_token_cell().lock() {
            *guard = Some(token);
            return true;
        }
    }
    false
}

fn cursor_api_start_ms(since: Option<NaiveDate>, now_ms: i64) -> i64 {
    since
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .and_then(|dt| Local.from_local_datetime(&dt).single())
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(now_ms - 24 * 60 * 60 * 1000)
}

/// End of the next newest-first chunk: 1 ms before the oldest event already
/// collected. `None` when that instant would not move backward.
fn next_cursor_chunk_end_ms(entries: &[ParsedEntry], current_end_ms: i64) -> Option<i64> {
    let oldest_ms = entries
        .iter()
        .map(|entry| entry.timestamp.timestamp_millis())
        .min()?;
    let next = oldest_ms.checked_sub(1)?;
    (next < current_end_ms).then_some(next)
}

pub(crate) struct CursorRemoteFetch {
    pub entries: Vec<ParsedEntry>,
    pub covered_since: Option<NaiveDate>,
}

struct CursorUsageChunk {
    entries: Vec<ParsedEntry>,
    another_page: bool,
}

fn parsed_entry_from_cursor_event(
    map: &serde_json::Map<String, Value>,
    session_key: &str,
    fallback_hash: Option<String>,
) -> Option<ParsedEntry> {
    let usage = map.get("tokenUsage").and_then(Value::as_object);
    let input = parse_u64_value(usage.and_then(|u| u.get("inputTokens")));
    let output = parse_u64_value(usage.and_then(|u| u.get("outputTokens")));
    let cache_read = parse_u64_value(usage.and_then(|u| u.get("cacheReadTokens")));
    let cache_write = parse_u64_value(usage.and_then(|u| u.get("cacheWriteTokens")));
    let billed_cost = usage
        .and_then(|u| u.get("totalCents"))
        .or_else(|| map.get("totalCents"))
        .and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse::<f64>().ok()))
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|cents| cents / 100.0);
    if input == 0
        && output == 0
        && cache_read == 0
        && cache_write == 0
        && billed_cost.unwrap_or(0.0) == 0.0
    {
        return None;
    }

    let timestamp = parse_cursor_timestamp(map.get("timestamp")).unwrap_or_else(Local::now);
    let model = map
        .get("model")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .unwrap_or("cursor-unknown")
        .to_string();
    let unique_hash = map
        .get("id")
        .or_else(|| map.get("eventId"))
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .or(fallback_hash);
    Some(ParsedEntry {
        timestamp,
        model: model.into(),
        input_tokens: input,
        output_tokens: output,
        cache_creation_5m_tokens: 0,
        cache_creation_1h_tokens: cache_write,
        cache_read_tokens: cache_read,
        web_search_requests: 0,
        billed_cost,
        unique_hash: unique_hash.map(Into::into),
        session_key: session_key.into(),
        agent_scope: crate::stats::subagent::AgentScope::Main,
        session_meta: None,
    })
}

pub(crate) fn parse_cursor_official_usage_events(
    data: &Value,
    since: Option<NaiveDate>,
    session_key: &str,
) -> Result<Vec<ParsedEntry>, String> {
    let map = data.as_object().ok_or_else(|| {
        format!("Cursor API payload is not a JSON object (session_key={session_key})")
    })?;
    // api2 speaks protobuf-JSON: a page with zero events comes back as `{}`
    // (empty repeated fields are omitted), so a missing array means no rows,
    // not a malformed payload.
    let empty = Vec::new();
    let rows = map
        .get("usageEvents")
        .or_else(|| map.get("usageEventsDisplay"))
        .map(|value| {
            value.as_array().ok_or_else(|| {
                format!(
                    "Cursor API usageEvents/usageEventsDisplay is not an array (session_key={session_key})"
                )
            })
        })
        .transpose()?
        .unwrap_or(&empty);
    let mut entries = Vec::new();
    for (idx, row) in rows.iter().enumerate() {
        let Some(map) = row.as_object() else {
            continue;
        };
        let fallback_hash = map
            .get("timestamp")
            .and_then(|value| match value {
                Value::String(text) => Some(text.clone()),
                Value::Number(num) => Some(num.to_string()),
                _ => None,
            })
            .map(|timestamp| format!("{session_key}:{timestamp}:{idx}"));
        let Some(entry) = parsed_entry_from_cursor_event(map, session_key, fallback_hash) else {
            continue;
        };
        if since.is_some_and(|since_date| entry.timestamp.date_naive() < since_date) {
            continue;
        }
        entries.push(entry);
    }
    Ok(entries)
}

pub(crate) fn cursor_response_has_next_page(data: &Value, page: usize, page_size: usize) -> bool {
    if let Some(has_next) = data
        .get("pagination")
        .and_then(|p| p.get("hasNextPage"))
        .and_then(Value::as_bool)
    {
        return has_next;
    }
    let total = data.get("totalUsageEventsCount").and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
    });
    match total {
        Some(total) => (page as u64).saturating_mul(page_size as u64) < total,
        None => false,
    }
}

pub(crate) fn cursor_request_url(auth: &CursorAuth) -> String {
    match auth {
        CursorAuth::Admin(_) => {
            format!(
                "{}/teams/filtered-usage-events",
                crate::ops::cursor_official_api_base()
            )
        }
        CursorAuth::Dashboard(_) => {
            format!(
                "{}/api/dashboard/get-filtered-usage-events",
                crate::ops::cursor_dashboard_api_base()
            )
        }
        CursorAuth::IdeBearer(_) => {
            format!(
                "{}/aiserver.v1.DashboardService/GetFilteredUsageEvents",
                crate::ops::cursor_ide_api_base()
            )
        }
    }
}

fn apply_cursor_auth(
    request: reqwest::blocking::RequestBuilder,
    auth: &CursorAuth,
) -> reqwest::blocking::RequestBuilder {
    match auth {
        CursorAuth::Admin(api_key) => request.basic_auth(api_key, Some("")),
        CursorAuth::Dashboard(token) => request.header(
            reqwest::header::COOKIE,
            format!("WorkosCursorSessionToken={token}"),
        ),
        CursorAuth::IdeBearer(token) => request.bearer_auth(token),
    }
}

pub(crate) fn cursor_session_key_for(auth_kind: CursorAuthKind) -> &'static str {
    match auth_kind {
        CursorAuthKind::Admin => "cursor-admin",
        CursorAuthKind::Dashboard => "cursor-dashboard",
        CursorAuthKind::IdeBearer => "cursor-ide",
    }
}

fn cursor_auth_label(auth_kind: CursorAuthKind) -> &'static str {
    match auth_kind {
        CursorAuthKind::Admin => "admin",
        CursorAuthKind::Dashboard => "dashboard",
        CursorAuthKind::IdeBearer => "ide",
    }
}

fn build_cursor_usage_request_payload(
    auth: &CursorAuth,
    page: usize,
    start_ms: i64,
    end_ms: i64,
) -> Value {
    let mut payload = match auth {
        CursorAuth::IdeBearer(_) => serde_json::json!({
            "startDate": start_ms.to_string(),
            "endDate": end_ms.to_string(),
            "page": page,
            "pageSize": CURSOR_API_PAGE_SIZE,
        }),
        _ => serde_json::json!({
            "startDate": start_ms,
            "endDate": end_ms,
            "page": page,
            "pageSize": CURSOR_API_PAGE_SIZE,
        }),
    };
    if matches!(auth, CursorAuth::Admin(_)) {
        if let Some(email) = read_cursor_cached_email() {
            payload["email"] = Value::String(email);
        }
    }
    payload
}

fn fetch_cursor_usage_chunk(
    client: &reqwest::blocking::Client,
    auth: &CursorAuth,
    since: Option<NaiveDate>,
    start_ms: i64,
    end_ms: i64,
) -> Result<CursorUsageChunk, String> {
    let auth_kind = auth.kind();
    let auth_label = cursor_auth_label(auth_kind);
    let session_key = cursor_session_key_for(auth_kind);
    let url = cursor_request_url(auth);
    let mut page = 1usize;
    let mut entries = Vec::new();
    loop {
        let payload = build_cursor_usage_request_payload(auth, page, start_ms, end_ms);
        let mut req = client
            .post(&url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json");
        if auth_kind == CursorAuthKind::IdeBearer {
            req = req.header("Connect-Protocol-Version", "1");
        }
        let request = apply_cursor_auth(req.json(&payload), auth);
        let response = request.send().map_err(|e| {
            let message = format!("Cursor {auth_label} API request failed: {e}");
            tracing::warn!(page, auth = auth_label, error = %message, "Cursor request failed");
            message
        })?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED
            || response.status() == reqwest::StatusCode::FORBIDDEN
        {
            tracing::warn!(
                page,
                auth = auth_label,
                status = %response.status(),
                "Cursor API rejected the configured credentials"
            );
            if auth_kind == CursorAuthKind::IdeBearer {
                forget_cursor_ide_token();
            }
            return Err(match auth_kind {
                CursorAuthKind::Admin => format!(
                    "Cursor admin API rejected the configured key with HTTP {}.",
                    response.status()
                ),
                CursorAuthKind::Dashboard => format!(
                    "Cursor dashboard rejected the configured session token with HTTP {}. The token may have expired — re-copy `WorkosCursorSessionToken` from cursor.com cookies.",
                    response.status()
                ),
                CursorAuthKind::IdeBearer => format!(
                    "Cursor api2 rejected the auto-detected IDE token with HTTP {}. Sign back into Cursor IDE on this machine to refresh the token (Cursor IDE will re-write `cursorAuth/accessToken` in state.vscdb).",
                    response.status()
                ),
            });
        }
        if !response.status().is_success() {
            tracing::warn!(
                page,
                auth = auth_label,
                status = %response.status(),
                "Cursor API returned a non-success status"
            );
            return Err(format!(
                "Cursor {auth_label} API returned HTTP {}",
                response.status()
            ));
        }

        let data: Value = response.json().map_err(|e| {
            let message = format!("Cursor {auth_label} API payload parse failed: {e}");
            tracing::warn!(page, auth = auth_label, error = %message, "payload parse failed");
            message
        })?;
        let mut next_entries = parse_cursor_official_usage_events(&data, since, session_key)?;
        entries.append(&mut next_entries);
        let has_next = cursor_response_has_next_page(&data, page, CURSOR_API_PAGE_SIZE);
        if !has_next {
            return Ok(CursorUsageChunk {
                entries,
                another_page: false,
            });
        }
        if page >= CURSOR_API_MAX_PAGES {
            return Ok(CursorUsageChunk {
                entries,
                another_page: true,
            });
        }
        page += 1;
    }
}

fn fetch_cursor_usage_events(
    auth: &CursorAuth,
    since: Option<NaiveDate>,
) -> Result<CursorRemoteFetch, String> {
    let auth_label = cursor_auth_label(auth.kind());
    // One client for every fetch, so its connections and TLS setup are reused.
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    let client = match CLIENT.get() {
        Some(client) => client,
        None => {
            let client = reqwest::blocking::Client::builder()
                .timeout(std::time::Duration::from_secs(12))
                .build()
                .map_err(|e| {
                    let message = format!("Failed to build Cursor HTTP client ({auth_label}): {e}");
                    tracing::error!(error = %message, "Cursor HTTP client initialization failed");
                    message
                })?;
            CLIENT.get_or_init(|| client)
        }
    };

    let now_ms = Local::now().timestamp_millis();
    let start_ms = cursor_api_start_ms(since, now_ms);
    let mut end_ms = now_ms;
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    let mut truncated = false;
    for chunk_index in 0..CURSOR_API_MAX_CHUNKS {
        let chunk = fetch_cursor_usage_chunk(client, auth, since, start_ms, end_ms)?;
        if chunk.entries.is_empty() {
            break;
        }
        let oldest = chunk.entries.iter().map(|entry| entry.timestamp).min();
        for entry in chunk.entries {
            if entry
                .unique_hash
                .as_ref()
                .is_some_and(|hash| !seen.insert(hash.clone()))
            {
                continue;
            }
            entries.push(entry);
        }
        if oldest.is_some_and(|ts| since.is_some_and(|start| ts.date_naive() <= start)) {
            break;
        }
        if !chunk.another_page {
            break;
        }
        if chunk_index + 1 == CURSOR_API_MAX_CHUNKS {
            truncated = true;
            break;
        }
        let Some(next_end) = next_cursor_chunk_end_ms(&entries, end_ms) else {
            break;
        };
        end_ms = next_end;
    }

    let covered_since = if truncated {
        entries
            .iter()
            .map(|entry| entry.timestamp.date_naive())
            .min()
    } else {
        since
    };
    tracing::debug!(
        since = ?since,
        covered_since = ?covered_since,
        auth = auth_label,
        entries = entries.len(),
        truncated,
        "Loaded Cursor token usage entries from remote API"
    );
    Ok(CursorRemoteFetch {
        entries,
        covered_since,
    })
}

pub(crate) fn fetch_cursor_remote_entries(
    since: Option<NaiveDate>,
) -> Result<Option<CursorRemoteFetch>, String> {
    refresh_cursor_ide_token();
    let Some(auth) = resolve_cursor_auth() else {
        tracing::warn!(
            "Cursor remote auth not configured (no admin key, dashboard token, or IDE access token)"
        );
        return Ok(None);
    };
    let result = std::thread::scope(|s| {
        s.spawn(|| fetch_cursor_usage_events(&auth, since))
            .join()
            .unwrap_or_else(|_| Err(String::from("Cursor fetch thread panicked")))
    });
    result.map(Some)
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // Compare against the full Value parser, including order and alias
    // behavior. All fixture entries have deterministic timestamps.
    fn assert_same_entries(actual: &[ParsedEntry], expected: &[ParsedEntry]) {
        assert_eq!(actual.len(), expected.len());
        for (a, b) in actual.iter().zip(expected) {
            assert_eq!(a.timestamp, b.timestamp);
            assert_eq!(a.model, b.model);
            assert_eq!(a.unique_hash, b.unique_hash);
            assert_eq!(a.session_key, b.session_key);
            assert_eq!(a.agent_scope, b.agent_scope);
            assert_eq!(a.billed_cost, b.billed_cost);
            assert!(a.session_meta.is_none() && b.session_meta.is_none());
            let tokens = |e: &ParsedEntry| {
                [
                    e.input_tokens,
                    e.output_tokens,
                    e.cache_read_tokens,
                    e.cache_creation_5m_tokens,
                    e.cache_creation_1h_tokens,
                    e.web_search_requests,
                ]
            };
            assert_eq!(tokens(a), tokens(b));
        }
    }

    #[test]
    fn cursor_rewritten_document_matches_full_json_parser() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let key = format!("cursor-file:{}", path_to_string(&path));
        let initial = r#"{
            "z": [{"timestamp":1800000000,"tokenUsage":null,"usage":{"inputTokens":12}}],
            "duplicate": {"timestamp":1800000000,"inputTokens":13},
            "duplica\u0074e": "last value wins",
            "messages": [{"created_at":"1800000000123","input_tokens":" 14 ","model":null,"modelName":"ignored","id":null,"eventId":"ignored", "tool":{"timestamp":1800000000,"outputTokens":15}},
                         {"time":"2027-01-15T08:00:00Z","tokenUsage":{"inputTokens":null,"prompt_tokens":16,"cache_read_tokens":17,"cache_creation_input_tokens":18},"usage":{"inputTokens":99}}],
            "a": {"timestamp": 1800000000,"usage":{"inputTokens":21,"nested":{"timestamp":1800000000,"outputTokens":99}},"model":[{"timestamp":1800000000,"outputTokens":22}]}
        }"#;
        for document in [initial.to_string(), initial.replace(" 14 ", " 24 ")] {
            fs::write(&path, &document).unwrap();
            let (actual, changes, lines_read, opened) = parse_cursor_session_file(&path);
            let mut expected = Vec::new();
            collect_cursor_entries_from_value(
                &serde_json::from_str(&document).unwrap(),
                &key,
                &mut expected,
            );
            assert_eq!(expected.len(), 6);
            assert_same_entries(&actual, &expected);
            assert!(changes.is_empty() && opened);
            assert_eq!(lines_read, document.lines().count());
        }
    }

    #[test]
    fn cursor_recovers_bad_lines_and_counts_original_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let records = [
            r#"{"timestamp":1800000000,"inputTokens":1}"#,
            r#"{"timestamp":1800000001,"outputTokens":2}"#,
        ];
        let mut content = format!("{}\r\ninvalid json\n\n", records[0]).into_bytes();
        content.extend_from_slice(b"\xff\n");
        content.extend_from_slice(records[1].as_bytes());
        fs::write(&path, content).unwrap();
        let (actual, _, lines_read, opened) = parse_cursor_session_file(&path);
        let key = format!("cursor-file:{}", path_to_string(&path));
        let mut expected = Vec::new();
        for record in records {
            collect_cursor_entries_from_value(
                &serde_json::from_str(record).unwrap(),
                &key,
                &mut expected,
            );
        }
        assert_same_entries(&actual, &expected);
        assert_eq!(lines_read, 5);
        assert!(opened);
    }

    #[test]
    fn cursor_reported_cost_overrides_tokens_including_zero() {
        for cents in [0.0, 123.45] {
            let event = serde_json::json!({"model":"grok-4.7-fast", "tokenUsage":{"inputTokens":1000,"totalCents":cents}});
            let entry =
                parsed_entry_from_cursor_event(event.as_object().unwrap(), "cursor:test", None)
                    .unwrap();
            assert_eq!(entry.cost_usd(), cents / 100.0);
            assert!(entry.pricing_available());
        }
    }

    /// The launch prime reads the stored secret in the background; a set
    /// from the frontend that lands first is newer and stays. Sets the
    /// default (no secret) throughout, which other tests rely on.
    #[test]
    fn a_background_prime_does_not_undo_a_newer_set() {
        use crate::secrets::StorageBackend;
        let before_read = cursor_auth_version();
        set_cursor_auth_config(None, StorageBackend::None);
        assert!(!set_cursor_auth_config_if_unchanged(
            before_read,
            None,
            StorageBackend::None
        ));
        assert!(set_cursor_auth_config_if_unchanged(
            cursor_auth_version(),
            None,
            StorageBackend::None
        ));
    }

    #[test]
    fn classify_cursor_secret_admin_key() {
        let auth = classify_cursor_secret("key_abc123").unwrap();
        assert!(matches!(auth, CursorAuth::Admin(_)));
    }

    #[test]
    fn classify_cursor_secret_dashboard_token() {
        let auth = classify_cursor_secret("user_abc::jwt.token").unwrap();
        assert!(matches!(auth, CursorAuth::Dashboard(_)));
    }

    #[test]
    fn classify_cursor_secret_empty_is_none() {
        assert!(classify_cursor_secret("").is_none());
        assert!(classify_cursor_secret("   ").is_none());
    }

    #[test]
    fn choose_auth_priority_override_wins() {
        let result = choose_cursor_auth(
            Some("key_env"),
            Some("session_env"),
            Some("key_override"),
            Some("ide_token"),
        );
        assert!(matches!(result, Some(CursorAuth::Admin(_))));
    }

    #[test]
    fn choose_auth_session_env_beats_api_key_env() {
        let result = choose_cursor_auth(Some("key_env"), Some("session_env"), None, None);
        assert!(matches!(result, Some(CursorAuth::Dashboard(_))));
    }

    #[test]
    fn choose_auth_api_key_env_beats_ide() {
        let result = choose_cursor_auth(Some("key_env"), None, None, Some("ide_token"));
        assert!(matches!(result, Some(CursorAuth::Admin(_))));
    }

    #[test]
    fn choose_auth_ide_token_is_ide_bearer() {
        let result = choose_cursor_auth(None, None, None, Some("ide_token"));
        assert!(matches!(result, Some(CursorAuth::IdeBearer(_))));
    }

    #[test]
    fn choose_auth_all_none() {
        assert!(choose_cursor_auth(None, None, None, None).is_none());
    }

    #[test]
    fn the_ide_token_is_read_again_only_when_the_state_db_changed() {
        let at = |secs| {
            let modified = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
            [Some((modified, 1)), None]
        };
        let mut last = None;
        let mut reads = 0;
        let mut read = |stamp, found: Result<Option<String>, String>| {
            read_unless_unchanged(&mut last, PathBuf::from("state.vscdb"), stamp, |_| {
                reads += 1;
                found
            })
        };
        assert_eq!(read(at(1), Ok(Some(" t1 ".into()))), Some("t1".into()));
        assert_eq!(read(at(1), Ok(Some("unread".into()))), Some("t1".into()));
        assert_eq!(read(at(2), Err("database is locked".into())), None);
        assert_eq!(read(at(2), Ok(Some("t2".into()))), Some("t2".into()));
        assert_eq!(reads, 3);
    }

    #[test]
    fn next_cursor_chunk_end_is_one_millisecond_before_the_oldest_event() {
        let oldest = Local
            .with_ymd_and_hms(2026, 1, 15, 12, 0, 0)
            .single()
            .unwrap();
        let newer = oldest + chrono::Duration::hours(1);
        let entry = |timestamp: DateTime<Local>| ParsedEntry {
            timestamp,
            model: "grok-4.7".into(),
            input_tokens: 1,
            output_tokens: 1,
            cache_creation_5m_tokens: 0,
            cache_creation_1h_tokens: 0,
            cache_read_tokens: 0,
            web_search_requests: 0,
            billed_cost: None,
            unique_hash: None,
            session_key: "test".into(),
            agent_scope: crate::stats::subagent::AgentScope::Main,
            session_meta: None,
        };
        let entries = vec![entry(newer), entry(oldest)];
        let oldest_ms = oldest.timestamp_millis();
        let current_end = newer.timestamp_millis();
        assert_eq!(
            next_cursor_chunk_end_ms(&entries, current_end),
            Some(oldest_ms - 1)
        );
        assert_eq!(next_cursor_chunk_end_ms(&entries, oldest_ms - 1), None);
        assert_eq!(
            next_cursor_chunk_end_ms(&entries, oldest_ms),
            Some(oldest_ms - 1)
        );
        assert_eq!(next_cursor_chunk_end_ms(&[], current_end), None);
    }

    // THROWAWAY profiling probe (ccplan PROBE-002). Isolates the real cursor
    // cold-start path into stages against live data. Remove after profiling.
    #[test]
    #[ignore = "manual profiling: real cursor path stage timing (needs logged-in Cursor IDE + network)"]
    fn profile_cursor_real_path_stages() {
        use chrono::Datelike;
        use std::time::Instant;

        let now = Local::now();
        let today = now.date_naive();
        let month_start = NaiveDate::from_ymd_opt(now.year(), now.month(), 1).unwrap();
        let year_start = NaiveDate::from_ymd_opt(now.year(), 1, 1).unwrap();
        let ranges = [("day", today), ("month", month_start), ("year", year_start)];

        // Stage 1: sqlite token read from the (60MB) state.vscdb
        let t = Instant::now();
        let primed = prime_ide_access_token();
        println!(
            "[STAGE1 sqlite-token-read] primed={} elapsed={:?}",
            primed,
            t.elapsed()
        );

        // Stage 3: remote API fetch (paginated) per range
        for (label, since) in ranges {
            let t = Instant::now();
            let res = fetch_cursor_remote_entries(Some(since));
            let desc = match &res {
                Ok(Some(fetched)) => format!("ok entries={}", fetched.entries.len()),
                Ok(None) => "ok none(no auth)".to_string(),
                Err(e) => format!("ERR {e}"),
            };
            println!("[STAGE3 remote {label}] elapsed={:?} {desc}", t.elapsed());
        }
    }

    /// Probe: what do Cursor usage events *without* `tokenUsage` look like?
    /// Grok Bot (Cursor "sand") usage lands in the same feed; this prints one
    /// raw sample per `kind` so the parser can be taught to price them.
    /// Run: TM_EMBED_TEST_MANIFEST=1 cargo test --lib cursor_remote_probe_event_shapes -- --ignored --nocapture
    #[test]
    #[ignore]
    fn cursor_remote_probe_event_shapes() {
        prime_ide_access_token();
        let Some(auth) = resolve_cursor_auth() else {
            println!("no cursor auth on this machine");
            return;
        };
        let since = Local::now().date_naive() - chrono::Duration::days(7);
        let end_ms = Local::now().timestamp_millis();
        let start_ms = cursor_api_start_ms(Some(since), end_ms);
        let client = reqwest::blocking::Client::new();
        let mut samples: std::collections::BTreeMap<String, (usize, Value)> = Default::default();
        for page in 1..=5 {
            let mut req = client
                .post(cursor_request_url(&auth))
                .header("Content-Type", "application/json")
                .header("Connect-Protocol-Version", "1")
                .json(&build_cursor_usage_request_payload(
                    &auth, page, start_ms, end_ms,
                ));
            req = apply_cursor_auth(req, &auth);
            let data: Value = req.send().unwrap().json().unwrap();
            let rows = data
                .get("usageEvents")
                .or_else(|| data.get("usageEventsDisplay"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for row in &rows {
                let has_tokens = row.get("tokenUsage").is_some();
                if let Some(u) = row.get("tokenUsage") {
                    let g = |k: &str| u.get(k).and_then(Value::as_f64).unwrap_or(0.0);
                    println!(
                        "[CSV] {},{},{},{},{},{}",
                        row.get("model").and_then(Value::as_str).unwrap_or(""),
                        g("inputTokens"),
                        g("outputTokens"),
                        g("cacheWriteTokens"),
                        g("cacheReadTokens"),
                        g("totalCents")
                    );
                }
                let kind = row.get("kind").and_then(Value::as_str).unwrap_or("<none>");
                let model = row.get("model").and_then(Value::as_str).unwrap_or("<none>");
                let key = format!("tokens={has_tokens} kind={kind} model={model}");
                let slot = samples.entry(key).or_insert((0, row.clone()));
                slot.0 += 1;
            }
            if !cursor_response_has_next_page(&data, page, CURSOR_API_PAGE_SIZE) {
                break;
            }
        }
        for (key, (n, sample)) in &samples {
            println!("[PROBE] {n:>4}x {key}\n        {sample}");
        }
    }
}
