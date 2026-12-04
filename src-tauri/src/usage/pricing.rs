#[cfg_attr(not(test), allow(dead_code))]
pub const PRICING_VERSION: &str = "2026-11-21";

use crate::models::{detect_model_family, ModelFamily};
use crate::usage::litellm::DynamicModelRates;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

#[derive(Clone, Copy)]
struct ModelRates {
    input: f64,
    output: f64,
    cache_write_5m: f64,
    cache_write_1h: f64,
    cache_read: f64,
}

// ── Dynamic pricing from LiteLLM ────────────────────────────────────────────

static DYNAMIC_PRICING: OnceLock<RwLock<HashMap<String, DynamicModelRates>>> = OnceLock::new();
static PRICING_EPOCH: AtomicU64 = AtomicU64::new(0);

/// Replace the dynamic pricing table. Called from startup and async refresh.
pub fn set_dynamic_pricing(rates: HashMap<String, DynamicModelRates>) {
    let lock = DYNAMIC_PRICING.get_or_init(|| RwLock::new(HashMap::new()));
    if let Ok(mut guard) = lock.write() {
        *guard = rates;
    }
    PRICING_EPOCH.fetch_add(1, Ordering::SeqCst);
}

/// Bumped at each change of the price table: the same epoch, the same prices.
pub fn pricing_epoch() -> u64 {
    PRICING_EPOCH.load(Ordering::SeqCst)
}

/// Look up dynamic pricing for a normalized model key.
fn lookup_dynamic(model_key: &str) -> Option<ModelRates> {
    let lock = DYNAMIC_PRICING.get()?;
    let guard = lock.read().ok()?;
    let r = guard.get(model_key)?;
    Some(apply_claude_cost_cache_lock(
        model_key,
        ModelRates {
            input: r.input,
            output: r.output,
            cache_write_5m: r.cache_write_5m,
            cache_write_1h: r.cache_write_1h,
            cache_read: r.cache_read,
        },
    ))
}

/// Claude Code `/cost` bills both cache-write tiers at 1.25× input. LiteLLM's
/// Anthropic table uses the API's true 2× 1h rate — pin 1h back so dynamic
/// load cannot override `/cost`. Non-Claude models are unchanged.
fn apply_claude_cost_cache_lock(model_key: &str, mut rates: ModelRates) -> ModelRates {
    if detect_model_family(model_key) == ModelFamily::Anthropic {
        rates.cache_write_1h = rates.input * 1.25;
    }
    rates
}

/// Web search cost: $10 per 1,000 searches ($0.01 per search).
const WEB_SEARCH_COST_PER_REQUEST: f64 = 0.01;

#[cfg_attr(not(test), allow(dead_code))]
pub fn calculate_cost(
    model: &str,
    input_tokens: u64,
    output_tokens: u64,
    cache_creation_5m_tokens: u64,
    cache_creation_1h_tokens: u64,
    cache_read_tokens: u64,
    web_search_requests: u64,
) -> f64 {
    let token_cost = get_rates(model)
        .map(|rates| {
            apply_rates(
                &rates,
                input_tokens,
                output_tokens,
                cache_creation_5m_tokens,
                cache_creation_1h_tokens,
                cache_read_tokens,
            )
        })
        .unwrap_or(0.0);
    token_cost + web_search_requests as f64 * WEB_SEARCH_COST_PER_REQUEST
}

/// Like `calculate_cost`, but accepts a model key that is already lowercase.
/// Avoids a redundant `to_ascii_lowercase` allocation when the caller has
/// already normalized the model name (e.g. from `normalize_model`).
pub fn calculate_cost_for_key(
    model_key: &str,
    input_tokens: u64,
    output_tokens: u64,
    cache_creation_5m_tokens: u64,
    cache_creation_1h_tokens: u64,
    cache_read_tokens: u64,
    web_search_requests: u64,
) -> f64 {
    let token_cost = get_rates_for_key(model_key)
        .map(|rates| {
            apply_rates(
                &rates,
                input_tokens,
                output_tokens,
                cache_creation_5m_tokens,
                cache_creation_1h_tokens,
                cache_read_tokens,
            )
        })
        .unwrap_or(0.0);
    token_cost + web_search_requests as f64 * WEB_SEARCH_COST_PER_REQUEST
}

/// A raw model name's rates (`None` when unpriced) and endpoint multiplier,
/// looked up once per model per thread while the price table holds: rows are
/// priced by every aggregate, and the key and rates lookups allocate and lock.
fn raw_model_pricing(raw_model: &str) -> (Option<ModelRates>, f64) {
    model_pricing(raw_model, None)
}

/// [`raw_model_pricing`], told the row's shared model name when there is
/// one: the last name is held, so a run of rows matches it by pointer.
fn model_pricing(raw_model: &str, shared: Option<&Arc<str>>) -> (Option<ModelRates>, f64) {
    type Pricing = (Option<ModelRates>, f64);
    #[derive(Default)]
    struct Memo {
        epoch: u64,
        /// The last model looked up: rows come in runs of one model.
        last: Option<(Arc<str>, Pricing)>,
        by_model: rustc_hash::FxHashMap<Box<str>, Pricing>,
    }
    thread_local! {
        static MEMO: std::cell::RefCell<Memo> = Default::default();
    }
    // Read before the lookup: a table applied meanwhile moves the epoch on,
    // and the next call starts a fresh memo.
    let epoch = pricing_epoch();
    MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        if memo.epoch != epoch {
            *memo = Memo {
                epoch,
                ..Memo::default()
            };
        }
        if let Some((model, found)) = &memo.last {
            if shared.is_some_and(|shared| Arc::ptr_eq(shared, model)) || **model == *raw_model {
                return *found;
            }
        }
        let found = match memo.by_model.get(raw_model) {
            Some(found) => *found,
            None => {
                let key = crate::models::pricing_model_key(raw_model);
                let found = (get_rates_for_key(&key), provider_multiplier(raw_model));
                if memo.by_model.len() < 4096 {
                    memo.by_model.insert(raw_model.into(), found);
                }
                found
            }
        };
        memo.last = Some((shared.cloned().unwrap_or_else(|| raw_model.into()), found));
        found
    })
}

/// A row's cost ([`calculate_cost_for_key`] at its model's pricing key, times
/// its [`provider_multiplier`]) and whether its model has rates, from one
/// lookup of its shared model name.
pub(crate) fn price_row(
    model: &Arc<str>,
    input_tokens: u64,
    output_tokens: u64,
    cache_creation_5m_tokens: u64,
    cache_creation_1h_tokens: u64,
    cache_read_tokens: u64,
    web_search_requests: u64,
) -> (f64, bool) {
    let (rates, multiplier) = model_pricing(model, Some(model));
    let token_cost = rates
        .map(|rates| {
            apply_rates(
                &rates,
                input_tokens,
                output_tokens,
                cache_creation_5m_tokens,
                cache_creation_1h_tokens,
                cache_read_tokens,
            )
        })
        .unwrap_or(0.0);
    let cost = (token_cost + web_search_requests as f64 * WEB_SEARCH_COST_PER_REQUEST) * multiplier;
    (cost, rates.is_some())
}

/// Whether a raw model name's pricing key has rates.
pub fn pricing_available_for_raw_model(raw_model: &str) -> bool {
    raw_model_pricing(raw_model).0.is_some()
}

pub fn pricing_available_for_key(model_key: &str) -> bool {
    get_rates_for_key(model_key).is_some()
}

/// Returns a cost multiplier for cloud-provider endpoint surcharges.
/// Bedrock geographic/regional endpoints (prefixed "us.", "eu.", "ap.")
/// charge 10% over global endpoints per Anthropic's published pricing.
pub fn provider_multiplier(raw_model: &str) -> f64 {
    let b = raw_model.as_bytes();
    if (b.starts_with(b"us.") || b.starts_with(b"eu.") || b.starts_with(b"ap."))
        && raw_model.contains("anthropic")
    {
        1.1
    } else {
        1.0
    }
}

fn apply_rates(
    rates: &ModelRates,
    input_tokens: u64,
    output_tokens: u64,
    cache_creation_5m_tokens: u64,
    cache_creation_1h_tokens: u64,
    cache_read_tokens: u64,
) -> f64 {
    let mtok = 1_000_000.0;
    (input_tokens as f64 / mtok) * rates.input
        + (output_tokens as f64 / mtok) * rates.output
        + (cache_creation_5m_tokens as f64 / mtok) * rates.cache_write_5m
        + (cache_creation_1h_tokens as f64 / mtok) * rates.cache_write_1h
        + (cache_read_tokens as f64 / mtok) * rates.cache_read
}

/// Build a ModelRates from base input price.  Cache multipliers follow
/// Claude Code's `/cost` convention: both 5m and 1h tiers use 1.25x,
/// cache read = 0.1x.  (The Anthropic API charges 2x for 1h, but Claude
/// Code bills everything at the 5m rate, so we match that for consistency.)
const fn claude_rates(input: f64, output: f64) -> ModelRates {
    ModelRates {
        input,
        output,
        cache_write_5m: input * 1.25,
        cache_write_1h: input * 1.25,
        cache_read: input * 0.1,
    }
}

/// Official Claude API cache pricing: 5m cache writes = 1.25x input,
/// 1h cache writes = 2x input, cache read = 0.1x input.
const fn claude_api_rates(input: f64, output: f64) -> ModelRates {
    ModelRates {
        input,
        output,
        cache_write_5m: input * 1.25,
        cache_write_1h: input * 2.0,
        cache_read: input * 0.1,
    }
}

/// OpenAI/o-series don't have a 1h tier — set 1h = 5m (same rate).
const fn openai_rates(input: f64, output: f64, cache_write: f64, cache_read: f64) -> ModelRates {
    ModelRates {
        input,
        output,
        cache_write_5m: cache_write,
        cache_write_1h: cache_write,
        cache_read,
    }
}

#[cfg_attr(not(test), allow(dead_code))]
fn get_rates(model: &str) -> Option<ModelRates> {
    let normalized = model.trim().to_ascii_lowercase();
    get_rates_for_key(&normalized)
}

/// Rates per model key under the price table of the tagged epoch.
type RatesMemo = RwLock<(u64, HashMap<String, Option<ModelRates>>)>;

/// [`lookup_rates_for_key`], memoized per key until the next price table:
/// every view prices each entry, and the keys number in the tens.
fn get_rates_for_key(model: &str) -> Option<ModelRates> {
    static MEMO: OnceLock<RatesMemo> = OnceLock::new();
    let memo = MEMO.get_or_init(Default::default);
    // Read before the lookup: a table applied meanwhile bumps it past this
    // epoch, which keeps the rates looked up here out of the new one's memo.
    let epoch = pricing_epoch();
    if let Ok(m) = memo.read() {
        if let Some(rates) = m.1.get(model).filter(|_| m.0 == epoch) {
            return *rates;
        }
    }
    let rates = lookup_rates_for_key(model);
    if let Ok(mut m) = memo.write() {
        if m.0 < epoch {
            *m = (epoch, HashMap::new());
        }
        if m.0 == epoch && m.1.len() < 4096 {
            m.1.insert(model.to_string(), rates);
        }
    }
    rates
}

fn rates_from_fallback(r: crate::usage::pricing_fallback::FallbackModelRates) -> ModelRates {
    ModelRates {
        input: r.input,
        output: r.output,
        cache_write_5m: r.cache_write_5m,
        cache_write_1h: r.cache_write_1h,
        cache_read: r.cache_read,
    }
}

/// Dynamic table, then the static table including aliases.
fn table_rates(model: &str) -> Option<ModelRates> {
    if let Some(rates) = lookup_dynamic(model) {
        return Some(rates);
    }
    crate::usage::pricing_fallback::lookup(model).map(rates_from_fallback)
}

/// Dynamic table, then a static row that is itself a model. Aliases are
/// skipped so a trailing patch (`composer-9.9` → `composer`) cannot inherit
/// a differently priced target.
fn listed_model_rates(model: &str) -> Option<ModelRates> {
    if let Some(rates) = lookup_dynamic(model) {
        return Some(rates);
    }
    crate::usage::pricing_fallback::lookup_listed(model).map(rates_from_fallback)
}

/// `muse-wonder-1.0` → `muse-wonder` when the price table has no `1.0` row.
/// Only a single trailing `N.N` token, so `opus-4-6` and `gpt-5.4` stay put
/// (`6` is not dotted; `5.4` is only dropped when `gpt` itself is listed).
fn trailing_dotted_version_parent(key: &str) -> Option<String> {
    let (parent, last) = key.rsplit_once('-')?;
    if parent.is_empty() || !is_dotted_version(last) {
        return None;
    }
    Some(parent.to_string())
}

fn is_dotted_version(token: &str) -> bool {
    let mut parts = token.split('.');
    let Some(major) = parts.next() else {
        return false;
    };
    let Some(minor) = parts.next() else {
        return false;
    };
    parts.next().is_none()
        && !major.is_empty()
        && !minor.is_empty()
        && major.bytes().all(|b| b.is_ascii_digit())
        && minor.bytes().all(|b| b.is_ascii_digit())
}

/// Dynamic LiteLLM/OpenRouter rates, then `pricing_fallback.json`, then the
/// inline hardcoded rates. The key is normalized first, so effort suffixes
/// and display names share the listed model.
fn lookup_rates_for_key(model: &str) -> Option<ModelRates> {
    // One id for "Grok 4.7 High", "gemini-4-argon-medium", and the raw slug.
    // Effort is already gone; `fast` is still part of the key.
    let canonical = crate::models::pricing_model_key(model);
    let model = canonical.as_str();

    if let Some(rates) = table_rates(model) {
        return Some(rates);
    }
    // Keep dedicated speed rates when known; otherwise Fast uses the base model.
    if model.split('-').any(|t| matches!(t, "fast" | "priority")) {
        return match model {
            "opus-4-6-fast" => Some(claude_rates(30.0, 150.0)),
            // Upstream: Fable / Mythos 5.2 Fast is 2x, priced in the fallback.
            "fable-5-2-fast" | "mythos-5-2-fast" => get_fallback_rates(model),
            _ if model.split('-').any(|t| t == "fast") => {
                let base = model
                    .split('-')
                    .filter(|t| *t != "fast")
                    .collect::<Vec<_>>()
                    .join("-");
                get_rates_for_key(&base)
            }
            _ => None,
        };
    }
    // Cursor's slug can carry a patch the price catalog omits (`muse-wonder-1.0`).
    if let Some(parent) = trailing_dotted_version_parent(model) {
        if let Some(rates) = listed_model_rates(&parent) {
            return Some(rates);
        }
    }

    // ── Hardcoded fallback (always available) ───────────────────────────────
    //
    // Claude models: handled entirely by get_fallback_rates() using family-level
    // detection (opus/sonnet/haiku). LiteLLM dynamic pricing above provides
    // per-version accuracy; the family fallback uses latest known rates.

    // ── Grok 4.7 (Cursor / xAI) ──────────────────────────────────────────────
    // Cursor docs: standard $2/$6, Fast $4/$12. Cache read = 25% of input.
    // Checked before 4.5/4.6 so a 4.7 slug never inherits the older Fast rate.
    if model.contains("grok-4.7") {
        if model.contains("fast") {
            return Some(ModelRates {
                input: 4.0,
                output: 12.0,
                cache_write_5m: 5.0,
                cache_write_1h: 5.0,
                cache_read: 1.0,
            });
        }
        return Some(ModelRates {
            input: 2.0,
            output: 6.0,
            cache_write_5m: 2.5,
            cache_write_1h: 2.5,
            cache_read: 0.5,
        });
    }

    // ── Grok 4.5 / 4.6 (Cursor / xAI) ────────────────────────────────────────
    // Cursor docs: standard $2/$6, Fast $4/$18. Cache read = 25% of input.
    // Fuzzy match covers Cursor slug variants (cursor-grok-4.6-xhigh-fast, etc.).
    // ── Grok Bot (Cursor "sand" desktop app) ─────────────────────────────────
    // Its events arrive in the Cursor usage feed as `grok-bot-default` /
    // `grok-bot-cua` with a server-side `totalCents`. Rates below were fitted
    // against 499 real events (2026-09-09..16): `default` matches Grok 4.6 Fast
    // to <0.5¢ per event; `cua` (computer-use agent) is a much cheaper model.
    // Re-fit with `cursor_remote_probe_event_shapes` in cursor_parser.rs if
    // totals drift from Cursor's dashboard.
    if model.contains("grok-bot-cua") {
        return Some(ModelRates {
            input: 0.36,
            output: 1.2,
            cache_write_5m: 0.25,
            cache_write_1h: 0.25,
            cache_read: 0.02,
        });
    }
    if model.contains("grok-4.6") || model.contains("grok-4.5") || model.contains("grok-bot") {
        if model.contains("fast") || model.contains("grok-bot") {
            return Some(ModelRates {
                input: 4.0,
                output: 18.0,
                cache_write_5m: 5.0,
                cache_write_1h: 5.0,
                cache_read: 1.0,
            });
        }
        return Some(ModelRates {
            input: 2.0,
            output: 6.0,
            cache_write_5m: 2.5,
            cache_write_1h: 2.5,
            cache_read: 0.5,
        });
    }

    // ── OpenAI / Codex models ────────────────────────────────────────────────

    if model.contains("gpt-5.4") {
        return Some(openai_rates(2.50, 15.00, 2.50, 0.25));
    }
    if model.contains("gpt-5.3-codex") {
        return Some(openai_rates(1.75, 14.00, 1.75, 0.175));
    }
    if model.contains("gpt-5.2-codex") {
        return Some(openai_rates(1.75, 14.00, 1.75, 0.175));
    }
    if model.contains("gpt-5.2") {
        return Some(openai_rates(1.75, 14.00, 1.75, 0.175));
    }
    if model.contains("gpt-5.1-codex-max") {
        return Some(openai_rates(1.25, 10.00, 1.25, 0.125));
    }
    if model.contains("gpt-5.1-codex-mini") {
        return Some(openai_rates(0.25, 2.00, 0.25, 0.025));
    }
    if model.contains("gpt-5.1-codex") {
        return Some(openai_rates(1.25, 10.00, 1.25, 0.125));
    }
    if model.contains("codex-mini-latest") {
        return Some(openai_rates(1.50, 6.00, 1.50, 0.375));
    }
    if model.contains("gpt-5-codex") {
        return Some(openai_rates(1.25, 10.00, 1.25, 0.125));
    }
    if model.contains("gpt-5-mini") {
        return Some(openai_rates(0.25, 2.00, 0.25, 0.025));
    }
    if model.contains("gpt-5-nano") {
        return Some(openai_rates(0.05, 0.40, 0.05, 0.005));
    }
    if model.contains("gpt-5.1") {
        return Some(openai_rates(1.25, 10.00, 1.25, 0.125));
    }
    if model.contains("gpt-5") {
        return Some(openai_rates(1.25, 10.00, 1.25, 0.125));
    }

    // ── o-series (starts_with, most-specific first) ──────────────────────────

    if model.starts_with("o4-mini") {
        return Some(openai_rates(1.10, 4.40, 1.10, 0.275));
    }
    if model.starts_with("o3-mini") {
        return Some(openai_rates(1.10, 4.40, 1.10, 0.55));
    }
    if model.starts_with("o3") {
        return Some(openai_rates(2.00, 8.00, 2.00, 0.50));
    }
    if model.starts_with("o1-mini") {
        return Some(openai_rates(1.10, 4.40, 1.10, 0.55));
    }
    if model.starts_with("o1") {
        return Some(openai_rates(15.00, 60.00, 15.00, 7.50));
    }

    // ── Fuzzy fallback ───────────────────────────────────────────────────────
    get_fallback_rates(model)
}

fn get_fallback_rates(model: &str) -> Option<ModelRates> {
    match detect_model_family(model) {
        ModelFamily::Anthropic => {
            if model.contains("fable-5-2") || model.contains("mythos-5-2") {
                // Fable / Mythos 5.2: $8 / $40, cache reads $0.20 (0.025x input,
                // not the usual 0.1x); writes at the standard 1.25x / 2x.
                // Fast mode is $16 / $80. LiteLLM had no row for it (2026-11).
                let fast = if model.contains("fast") { 2.0 } else { 1.0 };
                Some(ModelRates {
                    input: 8.00 * fast,
                    output: 40.00 * fast,
                    cache_write_5m: 10.00 * fast,
                    cache_write_1h: 16.00 * fast,
                    cache_read: 0.20 * fast,
                })
            } else if model.contains("fable") || model.contains("mythos") {
                Some(claude_api_rates(10.00, 50.00))
            } else if model.contains("opus") {
                if model.contains("fast") {
                    Some(claude_rates(30.00, 150.00))
                } else {
                    Some(claude_rates(5.00, 25.00))
                }
            } else if model.contains("sonnet") {
                Some(claude_rates(3.00, 15.00))
            } else if model.contains("haiku") {
                Some(claude_rates(1.00, 5.00))
            } else {
                None
            }
        }
        ModelFamily::OpenAI => {
            if model.contains("codex-mini") {
                return Some(openai_rates(0.25, 2.00, 0.25, 0.025));
            }
            if model.contains("codex") || model.contains("gpt-5") {
                return Some(openai_rates(1.25, 10.00, 1.25, 0.125));
            }

            let bytes = model.as_bytes();
            if bytes.first() == Some(&b'o') && bytes.get(1).is_some_and(|b| b.is_ascii_digit()) {
                return Some(openai_rates(1.10, 4.40, 1.10, 0.275));
            }

            Some(openai_rates(1.25, 10.00, 1.25, 0.125))
        }
        ModelFamily::Google
        | ModelFamily::Moonshot
        | ModelFamily::Qwen
        | ModelFamily::Glm
        | ModelFamily::DeepSeek
        | ModelFamily::Cursor
        | ModelFamily::Unknown => None,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubao_archive_uses_confirmed_base_band_offline() {
        // Real 2026-05-09 hourly bucket; hourly sums cannot select a request tier.
        for model in ["doubao-seed-code", "doubao-seed-2-0-code-preview-260215"] {
            assert!(pricing_available_for_key(model));
            let amount = calculate_cost_for_key(model, 487_603, 2_916, 0, 0, 118_096, 0);
            assert!((amount - 0.28532834).abs() < 1e-9);
        }
    }

    const M: u64 = 1_000_000;

    fn cost(model: &str, input: u64, output: u64) -> f64 {
        calculate_cost(model, input, output, 0, 0, 0, 0)
    }

    fn cost_cache_5m(model: &str, cache_write: u64, cache_read: u64) -> f64 {
        calculate_cost(model, 0, 0, cache_write, 0, cache_read, 0)
    }

    fn cost_cache_1h(model: &str, cache_write: u64, cache_read: u64) -> f64 {
        calculate_cost(model, 0, 0, 0, cache_write, cache_read, 0)
    }

    fn approx_eq(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn opus_4_6_pricing() {
        assert!(approx_eq(cost("claude-opus-4-6-20260215", M, M), 30.00));
    }

    #[test]
    fn sonnet_4_6_pricing() {
        assert!(approx_eq(cost("claude-sonnet-4-6-20260101", M, M), 18.00));
    }

    #[test]
    fn haiku_4_5_pricing() {
        assert!(approx_eq(cost("claude-haiku-4-5-20260101", M, M), 6.00));
    }

    #[test]
    fn fable_5_pricing() {
        assert!(approx_eq(cost("claude-fable-5", M, M), 60.00));
    }

    #[test]
    fn fable_5_2_pricing_matches_official_rates() {
        assert!(approx_eq(cost("claude-fable-5-2", M, M), 48.00));
        assert!(approx_eq(cost("claude-mythos-5-2", M, M), 48.00));
        // 5m write $10 + 1h write $16, cache read $0.20.
        assert!(approx_eq(cost_cache_5m("claude-fable-5-2", M, M), 10.20));
        assert!(approx_eq(cost_cache_1h("claude-fable-5-2", M, M), 16.20));
        assert!(approx_eq(cost("claude-fable-5-2-fast", M, M), 96.00));
        // Earlier Fable versions keep their $10 / $50 rates.
        assert!(approx_eq(cost("claude-fable-5-1", M, M), 60.00));
    }

    #[test]
    fn mythos_5_pricing() {
        assert!(approx_eq(cost("claude-mythos-5", M, M), 60.00));
    }

    #[test]
    fn fable_5_cache_pricing_uses_official_anthropic_rates() {
        assert!(approx_eq(cost_cache_5m("claude-fable-5", M, M), 13.50));
        assert!(approx_eq(cost_cache_1h("claude-fable-5", M, M), 21.00));
    }

    #[test]
    fn future_claude_family_without_pricing_returns_zero_cost() {
        assert!(approx_eq(cost("claude-cipher-5", M, M), 0.00));
        assert!(!pricing_available_for_key("cipher-5"));
    }

    #[test]
    fn claude_5m_cache_tokens() {
        // Sonnet 4.6: 5m cache_write $3.75 + cache_read $0.30 = $4.05
        assert!(approx_eq(
            cost_cache_5m("claude-sonnet-4-6-20260101", M, M),
            4.05
        ));
    }

    #[test]
    fn claude_1h_cache_tokens() {
        // Sonnet 4.6: 1h uses same 1.25x rate as 5m → $3.75 + cache_read $0.30 = $4.05
        assert!(approx_eq(
            cost_cache_1h("claude-sonnet-4-6-20260101", M, M),
            4.05
        ));
    }

    #[test]
    fn opus_1h_cache_tokens() {
        // Opus 4.6: 1h uses same 1.25x rate as 5m → $6.25 + cache_read $0.50 = $6.75
        assert!(approx_eq(cost_cache_1h("claude-opus-4-6", M, M), 6.75));
    }

    #[test]
    fn dynamic_claude_1h_cache_is_capped_to_cost_rate() {
        let capped = apply_claude_cost_cache_lock(
            "sonnet-4-6",
            ModelRates {
                input: 3.0,
                output: 15.0,
                cache_write_5m: 3.75,
                cache_write_1h: 6.0, // LiteLLM API 2×
                cache_read: 0.3,
            },
        );
        assert!(approx_eq(capped.cache_write_1h, 3.75));
        assert!(approx_eq(capped.cache_write_5m, 3.75));
    }

    #[test]
    fn dynamic_non_claude_1h_cache_is_not_capped() {
        let rates = apply_claude_cost_cache_lock(
            "gpt-5.4",
            ModelRates {
                input: 2.5,
                output: 15.0,
                cache_write_5m: 2.5,
                cache_write_1h: 9.9,
                cache_read: 0.25,
            },
        );
        assert!(approx_eq(rates.cache_write_1h, 9.9));
    }

    #[test]
    fn opus_4_1_falls_back_to_family() {
        // Without LiteLLM, opus-4-1 uses the family fallback rate ($5/$25).
        assert!(approx_eq(cost("claude-opus-4-1-20250401", M, M), 30.00));
    }

    #[test]
    fn opus_4_bare_falls_back_to_family() {
        // "opus-4" without minor version → family fallback.
        assert!(approx_eq(cost("claude-opus-4-20250401", M, M), 30.00));
    }

    #[test]
    fn opus_5_5_fast_uses_official_rates_for_all_aliases() {
        for model in [
            "opus-5-5-fast",
            "claude-opus-5-5-fast",
            "claude-opus-5-5-high-fast",
            "cursor-claude-opus-5-5-high-fast",
        ] {
            assert!(pricing_available_for_key(model), "{model}");
            assert!(approx_eq(cost(model, M, M), 48.0));
            assert!(approx_eq(calculate_cost(model, 0, 0, M, 0, 0, 0), 10.0));
            assert!(approx_eq(calculate_cost(model, 0, 0, 0, M, 0, 0), 10.0));
            assert!(approx_eq(calculate_cost(model, 0, 0, 0, 0, M, 0), 0.4));
        }
        assert!(approx_eq(cost("claude-opus-5-5", M, M), 24.0));
    }

    #[test]
    fn unlisted_fast_uses_standard_rates_when_available() {
        for base in ["composer-2.5", "gpt-5.4", "claude-opus-99-9"] {
            let fast = format!("{base}-fast");
            assert!(pricing_available_for_key(&fast));
            assert!(approx_eq(
                calculate_cost(&fast, M, M, M, M, M, 0),
                calculate_cost(base, M, M, M, M, M, 0),
            ));
        }
        assert!(!pricing_available_for_key("unlisted-model-fast"));
        assert!(!pricing_available_for_key("composer-2.5-priority"));
    }

    #[test]
    fn opus_4_6_fast_uses_6x_pricing() {
        // Fast mode: $30/$150 → (30+150)/M = $180/M
        assert!(approx_eq(cost("claude-opus-4-6-fast", M, M), 180.00));
    }

    #[test]
    fn sonnet_3_7_hits_sonnet_catchall() {
        assert!(approx_eq(cost("claude-3-7-sonnet-20250219", M, M), 18.00));
    }

    #[test]
    fn gpt_5_4_pricing() {
        assert!(approx_eq(cost("gpt-5.4", M, M), 17.50));
    }

    #[test]
    fn gpt_5_3_codex_pricing() {
        assert!(approx_eq(cost("gpt-5.3-codex", M, M), 15.75));
    }

    #[test]
    fn gpt_5_1_codex_mini_pricing() {
        assert!(approx_eq(cost("gpt-5.1-codex-mini", M, M), 2.25));
    }

    #[test]
    fn o4_mini_pricing() {
        assert!(approx_eq(cost("o4-mini-2025-04-16", M, M), 5.50));
    }

    #[test]
    fn o3_pricing() {
        assert!(approx_eq(cost("o3-2025-04-16", M, M), 10.00));
    }

    #[test]
    fn o3_mini_pricing() {
        assert!(approx_eq(cost("o3-mini-2025-01-31", M, M), 5.50));
    }

    #[test]
    fn o1_pricing() {
        assert!(approx_eq(cost("o1-2024-12-17", M, M), 75.00));
    }

    #[test]
    fn o1_mini_pricing() {
        assert!(approx_eq(cost("o1-mini-2024-09-12", M, M), 5.50));
    }

    #[test]
    fn openai_cached_input_tokens() {
        // gpt-5.4: cache_write $2.50 + cache_read $0.25 = $2.75 (no 1h tier)
        assert!(approx_eq(cost_cache_5m("gpt-5.4", M, M), 2.75));
        assert!(approx_eq(cost_cache_1h("gpt-5.4", M, M), 2.75));
    }

    #[test]
    fn codex_mini_latest_pricing() {
        assert!(approx_eq(cost("codex-mini-latest", M, M), 7.50));
    }

    #[test]
    fn gpt_5_base_pricing() {
        assert!(approx_eq(cost("gpt-5", M, M), 11.25));
    }

    #[test]
    fn gpt_5_1_codex_not_mini() {
        assert!(approx_eq(cost("gpt-5.1-codex", M, M), 11.25));
    }

    #[test]
    fn gpt_5_mini_pricing() {
        assert!(approx_eq(cost("gpt-5-mini", M, M), 2.25));
    }

    #[test]
    fn o3_cache_rates() {
        // o3: cache_write $2.00 + cache_read $0.50 = $2.50
        assert!(approx_eq(cost_cache_5m("o3", M, M), 2.50));
    }

    #[test]
    fn unknown_opus_falls_back_to_latest() {
        assert!(approx_eq(cost("claude-opus-5-0-20270101", M, M), 30.00));
    }

    #[test]
    fn unknown_sonnet_falls_back() {
        assert!(approx_eq(cost("claude-sonnet-5-0", M, M), 18.00));
    }

    #[test]
    fn unknown_haiku_falls_back() {
        assert!(approx_eq(cost("claude-haiku-5-0", M, M), 6.00));
    }

    #[test]
    fn unknown_fable_falls_back() {
        assert!(approx_eq(cost("claude-fable-6", M, M), 60.00));
    }

    #[test]
    fn unknown_codex_mini_falls_back() {
        assert!(approx_eq(cost("gpt-6-codex-mini", M, M), 2.25));
    }

    #[test]
    fn unknown_codex_falls_back() {
        assert!(approx_eq(cost("gpt-6-codex", M, M), 11.25));
    }

    #[test]
    fn unknown_o_series_falls_back() {
        assert!(approx_eq(cost("o5-mini-2026-01-01", M, M), 5.50));
    }

    #[test]
    fn pricing_fallback_covers_gemini_and_composer() {
        assert!(pricing_available_for_key("gemini-2.5-pro"));
        assert!(pricing_available_for_key("composer-2.5"));
        assert!(approx_eq(cost("gemini-2.5-pro", M, M), 14.0));
        assert!(approx_eq(cost("composer-2.5", M, M), 3.0));
    }

    #[test]
    fn effort_and_patch_versions_use_the_listed_model() {
        // Gemini 4 Argon: $2 + $10. Effort is not a different rate.
        assert!(pricing_available_for_key("gemini-4-argon-medium"));
        assert!(pricing_available_for_key("gemini-4-argon"));
        assert!(approx_eq(cost("gemini-4-hydrogen", M, M), 9.0));
        assert!(approx_eq(cost("gemini-4-neon", M, M), 18.0));
        assert!(approx_eq(cost("gemini-4-argon-high", M, M), 12.0));
        assert!(approx_eq(cost("Gemini 4 Argon Medium", M, M), 12.0));
        assert!(approx_eq(
            calculate_cost("gemini-4-argon-minimal", 0, 0, 0, 0, M, 0),
            0.1
        ));
        // Muse Wonder is listed as muse-wonder; Cursor logs muse-wonder-1.0-high.
        assert!(pricing_available_for_key("muse-wonder-1.0-high"));
        assert!(approx_eq(cost("muse-wonder-1.0-medium", M, M), 24.0));
        assert!(approx_eq(cost("muse-wonder-1.0-max", M, M), 24.0));
        assert!(approx_eq(
            calculate_cost("muse-wonder-1.0-high", 0, 0, M, 0, M, 0),
            0.2
        ));
        // Muse Spark 1.3 is its own row, so the patch is not dropped.
        assert!(approx_eq(cost("muse-spark-1.3-high", M, M), 5.5));
        // A missing patch must not inherit an alias (`composer` → composer-2.5).
        assert!(!pricing_available_for_key("composer-9.9"));
        assert!(approx_eq(cost("composer-9.9", M, M), 0.0));
        // Effort collapses onto the base rate; `max` stays a distinct Codex model.
        assert!(approx_eq(cost("gpt-5-high", M, M), cost("gpt-5", M, M)));
        assert!(pricing_available_for_key("gpt-5.1-codex-max"));
        assert_eq!(
            crate::models::pricing_model_key("gpt-5.1-codex-max"),
            "gpt-5.1-codex-max"
        );
    }

    #[test]
    fn grok_4_5_standard_pricing() {
        assert!(pricing_available_for_key("grok-4.5"));
        assert!(approx_eq(cost("grok-4.5", M, M), 8.0));
        assert!(approx_eq(cost("cursor-grok-4.5-high", M, M), 8.0));
    }

    #[test]
    fn grok_4_5_fast_pricing() {
        // Fast: $4/$18 → $22 per 1M in + 1M out
        assert!(pricing_available_for_key("cursor-grok-4.5-high-fast"));
        assert!(approx_eq(cost("cursor-grok-4.5-high-fast", M, M), 22.0));
        assert!(approx_eq(cost("grok-4.5-fast", M, M), 22.0));
        assert!(approx_eq(cost("grok-4.5-fast-xhigh", M, M), 22.0));
    }

    #[test]
    fn grok_4_6_standard_pricing() {
        assert!(pricing_available_for_key("grok-4.6"));
        assert!(approx_eq(cost("grok-4.6", M, M), 8.0));
        assert!(approx_eq(cost("cursor-grok-4.6-high", M, M), 8.0));
        assert!(approx_eq(cost("cursor-grok-4.6-xhigh", M, M), 8.0));
    }

    #[test]
    fn grok_4_6_fast_pricing() {
        // Fast: $4/$18 → $22 per 1M in + 1M out (same as Grok 4.5 Fast)
        assert!(pricing_available_for_key("cursor-grok-4.6-high-fast"));
        assert!(approx_eq(cost("cursor-grok-4.6-high-fast", M, M), 22.0));
        assert!(approx_eq(cost("cursor-grok-4.6-xhigh-fast", M, M), 22.0));
        assert!(approx_eq(cost("grok-4.6-fast", M, M), 22.0));
        assert!(approx_eq(cost("grok-4.6-fast-xhigh", M, M), 22.0));
    }

    #[test]
    fn grok_4_7_standard_pricing() {
        assert!(pricing_available_for_key("grok-4.7"));
        assert!(approx_eq(cost("grok-4.7", M, M), 8.0));
        assert!(approx_eq(cost("cursor-grok-4.7-high", M, M), 8.0));
        assert!(approx_eq(cost("Grok 4.7 High", M, M), 8.0));
    }

    #[test]
    fn grok_4_7_fast_pricing() {
        // Fast: $4/$12 → $16 per 1M in + 1M out
        assert!(pricing_available_for_key("grok-4.7-fast"));
        assert!(pricing_available_for_key("cursor-grok-4.7-high-fast"));
        assert!(approx_eq(cost("cursor-grok-4.7-high-fast", M, M), 16.0));
        assert!(approx_eq(cost("grok-4.7-fast-xhigh", M, M), 16.0));
        assert!(approx_eq(cost("grok-4.7-fast", M, M), 16.0));
    }

    #[test]
    fn grok_bot_pricing_matches_cursor_server_cents() {
        // Real events from the Cursor usage feed (tokenUsage.totalCents).
        // grok-bot-default: 400 in, 295 out, 141568 cache read → 14.8478¢
        let default_usd = calculate_cost("grok-bot-default", 400, 295, 0, 0, 141_568, 0);
        assert!((default_usd - 0.148478).abs() < 0.001, "{default_usd}");
        // grok-bot-cua: 3 in, 312 out, 2699 cache write, 21433 cache read → 0.1478¢
        let cua_usd = calculate_cost("grok-bot-cua", 3, 312, 0, 2699, 21_433, 0);
        assert!((cua_usd - 0.001478).abs() < 0.0005, "{cua_usd}");
        assert!(pricing_available_for_key("grok-bot-default"));
        assert!(pricing_available_for_key("grok-bot-cua"));
    }

    #[test]
    fn unsupported_family_defaults_to_zero_until_priced() {
        assert!(approx_eq(cost("totally-unknown-model", M, M), 0.00));
        assert!(!pricing_available_for_key("totally-unknown-model"));
    }

    #[test]
    fn zero_tokens_zero_cost() {
        assert!(approx_eq(
            calculate_cost("claude-sonnet-4-6", 0, 0, 0, 0, 0, 0),
            0.00
        ));
    }

    #[test]
    fn pricing_version_is_set() {
        assert_eq!(PRICING_VERSION, "2026-11-21");
    }

    #[test]
    fn provider_multiplier_bedrock_geo() {
        assert!(approx_eq(
            provider_multiplier("us.anthropic.claude-opus-4-6-v1") * 10.0,
            11.0
        ));
        assert!(approx_eq(
            provider_multiplier("eu.anthropic.claude-sonnet-4-5-20250929-v1:0") * 10.0,
            11.0
        ));
        assert!(approx_eq(
            provider_multiplier("ap.anthropic.claude-haiku-4-5-20251001-v1:0") * 10.0,
            11.0
        ));
    }

    #[test]
    fn provider_multiplier_global_no_surcharge() {
        assert!(approx_eq(
            provider_multiplier("global.anthropic.claude-opus-4-6-v1") * 10.0,
            10.0
        ));
    }

    #[test]
    fn provider_multiplier_direct_api_no_surcharge() {
        assert!(approx_eq(
            provider_multiplier("claude-opus-4-6") * 10.0,
            10.0
        ));
        assert!(approx_eq(
            provider_multiplier("claude-sonnet-4-5-20250929") * 10.0,
            10.0
        ));
    }

    #[test]
    fn provider_multiplier_non_anthropic_prefix_ignored() {
        assert!(approx_eq(
            provider_multiplier("us.some-other-provider.model-v1") * 10.0,
            10.0
        ));
    }
}
