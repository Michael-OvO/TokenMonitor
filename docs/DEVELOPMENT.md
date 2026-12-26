# TokenMonitor Development Guide

This guide describes the current repository. User-facing setup and features live in
[README.md](../README.md); release history lives in [CHANGELOG.md](../CHANGELOG.md).

## Prerequisites

- Node.js 18 or newer and npm (CI and the lockfile use Node 26 / npm 11)
- A current stable Rust toolchain
- Tauri system dependencies for your platform:
  - macOS: Xcode Command Line Tools
  - Windows: Visual Studio C++ Build Tools and WebView2
  - Linux: WebKitGTK 4.1, AppIndicator, librsvg, and `patchelf`

## Setup and Run

```bash
npm ci
npx tauri dev
```

For frontend-only layout work, run `npm run dev` and open
`http://localhost:1420`. Native IPC calls are unavailable in that mode.

## Rust build disk usage

Development and test builds retain incremental compilation and full debug information
for TokenMonitor itself. Third-party dependencies use `line-tables-only` debug info:
backtraces keep source locations, but dependency locals/types are not available in
the debugger. Release settings are unchanged. When debugging inside a dependency,
temporarily set its named `[profile.dev.package.<crate-name>]` override to `debug = 2`.

`npm run dev` (also called by `npx tauri dev`) checks the Cargo target directory and
warns at 15 GiB. This is an advisory threshold, not a hard quota or automatic cleanup;
direct `cargo` commands do not run the check. File sizes count hard links once and
may differ from allocated disk space. The check respects Cargo's target-directory
configuration and never blocks development on a check failure.

```bash
npm run cache:status       # Show current target size, including release artifacts
npm run cache:clean:dev    # After stopping dev/builds: remove dev/test artifacts
```

On Windows, `npm run tauri dev` first checks whether the entire development cache
has been idle for 7 days, then removes it if eligible before launching Tauri.
Recent caches are retained; this is not per-file LRU eviction or a size cap.
An active Cargo/Rust/TokenMonitor process, a locked cache, a redirected path or a
custom Cargo target causes cleanup to be skipped. Cleanup holds Cargo's Windows
cache lock and preserves release artifacts. A concurrent build starting during
cleanup may need to be retried. No scheduled/background cleanup is installed.
`npx tauri dev`, direct Cargo commands and non-Windows hosts bypass this cleanup.
Preview with `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/clean-idle-rust-cache.ps1 -DryRun`.

Cleaning preserves release artifacts and source/data files. The next dev/test build
recompiles dependencies; subsequent builds retain their incremental cache.

## Repository Layout

```text
.
├── src/                         Svelte 5 frontend
│   ├── App.svelte                 Main popover shell
│   ├── float-ball.ts              FloatBall entry point
│   └── lib/
│       ├── components/            UI components; settings/ and float-ball/ own feature files
│       ├── permissions/           Permission disclosures and statusline setup
│       ├── stores/                Settings, usage, rate-limit, and updater state
│       ├── tray/                  Tray synchronization and title formatting
│       ├── types/                 Shared frontend payload types
│       ├── utils/                 General formatting and platform helpers
│       ├── views/                 View-model calculations
│       └── window/                Appearance, sizing, and resize orchestration
├── src-tauri/                   Rust/Tauri backend
│   ├── capabilities/             Webview permission grants
│   ├── icons/                    Application and tray icons
│   ├── resources/                Native build/test resources
│   └── src/
│       ├── commands/              Tauri IPC commands
│       ├── platform/              OS-specific window behavior
│       ├── rate_limits/           Provider rate-limit integrations
│       ├── secrets/               Keyring-backed credential access
│       ├── stats/                 Change and subagent aggregation
│       ├── statusline/            Claude statusline installation
│       ├── tray/                  Native tray rendering
│       ├── updater/               Update state and scheduling
│       └── usage/                 Parsing, pricing, cache, archive, and SSH sync
├── build/                       Installer build code and platform configs
├── scripts/                     Version/release helpers
├── tests/                       Cross-layer repository invariant tests
└── docs/                        User guides and maintained test procedures
```

Tests are colocated with frontend and build modules. Rust unit tests use inline
`#[cfg(test)]` modules. `tests/` is reserved for checks that span multiple layers.

## Runtime Flow

1. The frontend requests usage for a provider, period, and offset through Tauri IPC.
2. Rust reads local Claude, Codex, Cursor, or Kimi data, plus configured SSH sources.
3. Provider parsers normalize events and the pricing layer computes costs. Claude
   rate limits prefer fresh statusline events; other configured sources are fallbacks.
4. Memory and disk caches keep each computed view until the next refresh; completed
   hours are persisted in the usage archive.
5. Svelte stores project the payload into charts, summaries, tray state, and the
   FloatBall overlay.

All filesystem locations read by the application must be registered in
`src-tauri/src/paths.rs`. Runtime network access is limited to enabled features such
as pricing/exchange-rate refreshes, provider rate limits, SSH connections, and update
checks.

### Refresh cycle

`src-tauri/src/refresh.rs` owns all periodic work; nothing else sweeps the logs or
publishes on a timer. Its loop runs cycle 0 at launch (after the frontend's
`refresh_ready`, or 10 s), then one cycle per aligned tick (local midnight + 1 s +
k × interval) and whenever `refresh::request_refresh` is called. A cycle runs in this
order (`cycle_steps`):

1. **CursorToday** and **RateLimits**: network and child-process I/O, outside the
   compute gate. Rate limits are probed one provider at a time; providers not reached
   within min(20 s, interval / 2) keep their cached value. The Claude statusline is read
   here first, so there is no separate statusline poll.
2. **Cleanup** (cycle 0 only): purge duplicate device sources. After the I/O, so the
   launch's cold tray compute, which holds the gate, runs beside that I/O.
3. **Sample**: the only log sweep and cache invalidation. It applies price and FX
   tables fetched since the last sample, revalidates SSH records, and drops stale
   payloads (cycle 0 also drops the previous session's disk copies). The sweep
   (`UsageParser::sweep`) stats every listed directory and reads again only those
   whose stamp moved; it stats the files written within a week, and every file at a
   full sweep (cycle 0, hourly, in a new day, after `request_refresh`, and after a
   popover show). A path that cannot be read but is not gone keeps its stamp. Lines
   appended to listed logs drop only the views that count that integration and reach
   the days they may be dated (`view_built_on_appended_logs`); a file that came, went
   or shrank, a Cursor chat change, Cursor remote data, SSH records, prices, Kimi model
   names or an archive change drop them all. A 5h view whose official reset is still
   ahead keeps its key across samples; its burn rate is recomputed at each hit. Today's
   Day view key carries the hour, so its chart still reaches the current hour.
4. **Tray** and **ActiveView**: compute the day cost and the view the popover last
   asked for.
5. **Publish**: store the tray cost, publish staged plan budgets, paint the tray, and
   emit one `data-updated`, so the tray, FloatBall and popover change together.

The Claude meters follow the main config directory. Every other one (Settings → Claude
directories, or further `CLAUDE_CONFIG_DIR` entries) signed in to another account gets
its own bars under them (`rate_limits/claude_profiles.rs`), read from the usage response
in its `.claude.json` while fresh, else by `claude -p /usage` with that directory as
`CLAUDE_CONFIG_DIR`, at most every 5 minutes and only while the popover shows them.
Directories sharing an account and organization share its limits, so they show once.
These readings never reach the tray, the meter samples, plan budgets or estimates.

Independent jobs then run in evenly spaced slots until 1 s before the next tick
(`plan_slots` / `slot_offsets`): archive (then a detached auto-export pass),
plan-budget recomputes (one per provider, skipped while its data version, meter
readings and price table are unchanged, for up to an hour; `plan_budget::due`), and an
hourly price-table check. SSH hosts sync in a detached task every 10th cycle; a host
whose host key fails verification is left out for an hour, doubling to a day, until a
manual sync, a passing Test or an SSH host change. Results that arrive in the
background are shown at the next publish.

Announced Resets (`announced_resets.rs`, off by default) shows the last early reset
Anthropic or Google announced above the Claude and Gemini limits, from
`claude-reset.com` and `gemini-resets.com` (`/api/v1/status`, CC BY 4.0: keep the
source link). It shares Reset Watch's client, 10-minute cache time and Retry-After
handling. A reset shows for 7 days, a `banked` one until `usable_until`. The same
row carries the site's odds of another reset (`forecast`, 7 days; not in its published
schema, so an unreadable one is only left out), alone when no reset shows. Neither feeds
a plan. A reset announced in the last 48 hours, or still to be claimed, is celebrated once
(`ResetCelebration.svelte`): a card with confetti the first time the popover opens after
it, on any tab. Codex's comes from the forecast's `last_reset_at` when Reset Watch is on.
`celebratedResets` in the settings holds the last one per provider. Links the popover
opens must be listed in `src-tauri/capabilities/default.json`.

Codex Reset Watch is an opt-in forecast used by the popover's daily plan. It reads
`https://codex-reset.com/api/forecast` with an identifying User-Agent, caches requests
for 10 minutes, and honors longer HTTP 429 Retry-After delays. Concurrent readers
share one request. Responses older than 30 minutes, malformed probabilities,
network errors and HTTP errors produce no forecast; both backend and frontend
expire predictions. The visible popover rechecks through its existing 30-second
timer, including when normal usage refresh is off. No account or usage data is sent.

Its Tray Dot (`reset_dot.rs`, off by default) also checks the forecast at each refresh,
through the same 10-minute cache. A 48h chance of 50% or more draws a red dot, gray once
the popover has shown the forecast. It goes when the chance falls below 40%, when no
current forecast is available, or when Codex's longest meter drops by 5 points or more
before its reset time; after such a reset it stays away until the forecast has fallen.
A redeemed usage-limit reset looks the same and clears it too. The phase is kept in
`<app data>/codex-reset-dot.json`.

The daily plan uses the quota remaining at the start of the day (or window) and
three scenarios: reset by 24h, between 24h and 48h, or at the official reset. Their
weights are `p24`, `p48 - p24`, and `1 - p48`; the first two use the ends of those
horizons measured from the forecast timestamp, never later than the official reset.
The remaining quota is spread over the probability-weighted duration. This is a
planning heuristic, not an inferred exact reset time. The existing daily cap grows
by `1 + 1.5 * pEarly` and keeps its weekend factor of 0.75; the target never exceeds
remaining quota. Without a valid forecast, the original even-spread/cap calculation
applies exactly. Today's consumption reduces what is left to use, not the target.
The badges show both probabilities and the source they link to, their tooltip the confidence. Other providers
and short windows retain their existing calculations.

Rules that keep this working:

- Heavy CPU work holds `AppState.compute`, a FIFO mutex, so at most one such job runs
  at a time. Network and child-process waits never hold it. The rayon pool uses half
  the cores.
- An interactive `get_usage_data` miss does not wait for a tick: it computes under the
  gate (usually behind one job at most) from the current sample, since the session
  listings stay frozen between samples. The popover's warm-ups pass `background: true`
  and are queued one at a time. They start after the first publish, never ask for
  `year` or for a view fetched since the last publish, and a navigation drops those
  still queued.
- Only the Publish step and a Cursor widening fetch (`usage_query.rs`) emit
  `data-updated`. A widening drops only the views that count Cursor and start before
  the days the cache had. User actions that change data (clear cache, Cursor auth, import,
  Sync All, manual SSH sync, SSH host changes, Header Tabs changes, enabling usage
  access or rate limits) call `request_refresh`.
- Archiving runs only in a cycle slot after that cycle's full sweep, or after a sweep
  in a user export/import (`sweep_before_user_archive`), and only for the hours before
  the sweep's own: what was logged after it is not in the file cache yet, and between
  full sweeps an append to a file not written for a week may not be either.
- An auto-export pass reads and writes its folder (possibly a network or cloud share)
  on the blocking pool outside the gate, and gives up waiting after 30 s; only its
  archive merge takes the gate. One pass runs at a time. The archive keeps each peer
  file's mtime at its merge (`.merged-peers.json`, for one folder), so an unchanged
  file is not merged again, across restarts too.
- Refresh interval Off (0) runs cycles only at launch, 00:00:01, user actions, and
  `refresh_on_focus` when the last sample is at least 30 s old. Its slots run within
  60 s of the cycle.
- There is no automatic payload warmup at startup; the Settings warm-up runs through
  the same gate.
- Every request the refresh makes is bounded: 15 s for rate-limit HTTP, 30 s for
  pricing and FX tables, 12 s per Cursor usage page, and 60 s per SSH host sync,
  manual or background (a timed-out ssh child is killed). A forced rate-limit probe
  starts only within 30 s of the ask, and skips a provider another probe read while
  it waited.

`backend.log` has one `[PROFILE] cycle` line per cycle and one `[PROFILE] slot` line
per slot job.

### Headless Claude Code usage (local OpenTelemetry)

`claude -p --no-session-persistence` writes no session log, so the JSONL parser
cannot see it, yet it draws down the plan's limits. `usage/claude_otel.rs` listens on
`127.0.0.1:53218` (owner instance only) for Claude Code's OTLP/HTTP **JSON** export,
keeps the usage fields of each `api_request` event (model, token counts with the
5m/1h cache split, request id, session id, timestamp; no prompt, account or e-mail
data) and appends them as Claude-shaped `assistant` lines to
`<app data>/claude-otel/claude-otel-YYYY-MM-DD.jsonl`
(`paths::claude_otel_ledger_dir`). That directory is an extra Claude log root, so the
normal parser, pricing, archive and plan budgets apply. `upsert_claude_entry` dedupes
on the request id: a request also present in a session log counts once, and the log
wins. Metrics and traces posts are answered and dropped; protobuf or compressed
bodies get a 415.

Users turn it on from Settings → Integrations → Headless Claude Code.
`usage/claude_otel_setup.rs` adds four keys to the `env` object of Claude Code's
`settings.json` (`statusline::claude_settings::settings_path`, which honours the first
`$CLAUDE_CONFIG_DIR` entry), after a one-time backup to `settings.json.tokenmonitor.bak`:

```
CLAUDE_CODE_ENABLE_TELEMETRY=1
OTEL_LOGS_EXPORTER=otlp
OTEL_EXPORTER_OTLP_PROTOCOL=http/json
OTEL_EXPORTER_OTLP_ENDPOINT=http://127.0.0.1:53218
```

A key that already holds a different value is a conflict: nothing is written, and the
row says which key the user's own collector uses. The keys we added are recorded in
`<app data>/claude-otel-setup.json` (`paths::claude_otel_setup_file`); turning it off
removes only those, and only while they still hold our value, so a telemetry key the
user had set before stays. Runs started with `--setting-sources ""` ignore
`settings.json`; the row's collapsed "Scripts that isolate settings" note gives the
four variables for the launching script to pass to its children. With the app closed,
a `claude -p` run was measured silent (exit 0, no stderr,
~0.1 s slower); interactive sessions were not measured.

Requests made while the app is closed are not recorded.

**Untracked usage.** `plan_budget::untracked` compares, for the current instance of a
rate-limit window, the meter's rise (sum of positive steps between readings) with the
rise the window's priced spend explains at each model's cheapest learned $/point
(`low_usd`). Model-specific weekly windows count only that family's spend. It reports
`PlanBudget.untracked { points, share }` when the gap is at least 10 points and 30% of
the rise, and stays silent while models without a learned budget hold more than 10% of
the spend. `UsageBars` shows it as an amber "~N% of this window isn't in local logs"
line; for Claude the tooltip names the Headless Claude Code setting while it is off.
Untracked usage also lowers the learned $/point, so the signal under-reports.

### Claude usage-limit resets (investigated, not implemented)

claude.ai's usage settings show a "Resets" card, e.g. a promotional grant that refills
the limits once before a deadline. TokenMonitor deliberately does not show it. What was
found (Claude Code 2.1.280, September 2026):

- **Where the data is.** The card comes from the same usage endpoint TokenMonitor already
  reads, with a flag: `GET /api/oauth/usage?cedar_ember=1&skip_spend=1`. The flag fills
  the `cedar_ember` object, which holds:
  - `eligible`, `ineligible_reason`, `at_limit`;
  - `next_grant_id`, `weekly_resets_at`;
  - `grants[]`: `id`, `label`, `starts_at`, `ends_at`, `resets_left`, `resets_total`,
    `usable_now`, `clears` (the windows a reset refills), and `percent_used`.
- **Why TokenMonitor doesn't get it.** The server gates the grants by client
  ("surface"). With TokenMonitor's own headers the answer is `eligible: false`,
  `ineligible_reason: "surface"` and an empty `grants` list. The grants appear only when
  the request carries Claude Code's `User-Agent: claude-cli/<version> (external, cli)`
  and `x-app: cli`.
- **No local copy.** Claude Code asks only when a limit is hit, or from its hidden
  interactive `/limit-reset` command, which is also how a reset is redeemed. It does not
  write the grants to disk: `~/.claude.json` keeps only a dedupe key, and the Claude
  desktop app's caches hold none either.
- **Decision.** Showing resets would mean TokenMonitor presenting itself as Claude
  Code, so it stays out. Users can see and redeem resets on claude.ai or with
  `/limit-reset` in Claude Code.
- **If this is revisited.**
  - The grants map one-to-one onto the Codex `UsageLimitResets` shape: `resets_left`
    gives the count, `label` the title, and `starts_at` / `ends_at` the granted and
    expiry times.
  - The existing Resets row and `ResetTimeline.svelte` would then render them unchanged.
  - The request must stay read-only. `/limit-reset`'s redeem call must never be made.

## Validation

Run the smallest relevant check while developing, then the complete set before a PR:

```bash
npx svelte-check
npm test
npm run build
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
npm run test:rust
```

Useful focused commands:

```bash
npx vitest run src/lib/stores/usage.test.ts
cargo test --manifest-path src-tauri/Cargo.toml test_name
```

Windows CI sets `TM_EMBED_TEST_MANIFEST=1` and runs `cargo test --lib`; the build
script then embeds `src-tauri/resources/windows-test.manifest` in the test binary.

## Build and Release

Build the local platform directly with Tauri:

```bash
npx tauri build
```

Build and collect installer artifacts under `outputs/<platform>/`:

```bash
npm run build:installers -- --platform current
```

Versions must match in `package.json`, `src-tauri/Cargo.toml`,
`src-tauri/Cargo.lock`, and `src-tauri/tauri.conf.json`. The release helper updates
them, commits, tags, and pushes:

```bash
npm run release -- X.Y.Z
```

Tag pushes trigger the cross-platform release workflow. See
[`testing/auto-update.md`](testing/auto-update.md) for the maintained updater
smoke-test matrix.

## Conventions

- TypeScript/Svelte: 2 spaces, double quotes, semicolons.
- Rust: `cargo fmt` defaults.
- Keep frontend payload types in `src/lib/types/`.
- Keep path discovery centralized in `src-tauri/src/paths.rs`.
- Add focused tests for parsing, pricing, provider merges, stores, updater behavior,
  and secret handling.
- Do not commit `dist/`, `coverage/`, `outputs/`, `src-tauri/target/`, generated Tauri
  schemas, credentials, logs, or local environment files.

## Troubleshooting

- Blank UI: run `npx svelte-check`, then inspect the Tauri terminal and app log.
- No usage: verify Claude/Codex/Cursor have created local data and that usage access is
  enabled in the app.
- Stale local process: quit TokenMonitor from the tray before restarting `tauri dev`.
- Rust dependency errors: update the stable toolchain and verify the platform-specific
  Tauri packages above are installed.
