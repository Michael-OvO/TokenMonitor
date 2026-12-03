# Measuring refresh time and energy

## Hidden dashboard

For the hidden-dashboard workload, run:

```sh
cargo test --manifest-path src-tauri/Cargo.toml --lib bench_hidden_refresh_cycles -- --ignored --nocapture
```

This exercises 100 backend refresh cycles over 4,096 unchanged Claude usage records in 32 sessions, plus 10 five-hour dashboard reads (the hidden page's five-minute catch-up at a 30-second refresh interval). It verifies that each read returns the original token total. The fixture has no subagents, project directories, or official reset reading. It excludes network probes, native painting, post-publish slot jobs, and the wall-clock intervals between ticks.

On macOS, seven alternating runs of the same test before and after the hidden-refresh changes gave median elapsed times of 314.3 ms and 28.9 ms. This includes the catch-up reads; their median went from 0.005 ms to 1.73 ms because the view is built on demand. Whole test process CPU time (user + system, including setup and teardown) fell from 357 ms to 85 ms. These figures apply to this workload, not to battery life.

## Codex quota lookup

From the project root, run the per-file Codex quota benchmark:

```sh
cargo test --manifest-path src-tauri/Cargo.toml --lib bench_codex_quota_lookup -- --ignored --nocapture
```

The fixture contains 1,024 alternating tool-output and meter records of each kind (4.3 MB total). The benchmark compares the original history-building path with the latest-only path, checks that both return the same reading, then reports medians from 21 alternating warm-filesystem trials. It excludes directory discovery, network probes, UI work and unchanged-file cache hits. If no complete reading is found in the last 16 KiB, correctness takes priority and the lookup scans the file. Budget calculations still request full history.

## Growing sessions across all local sources

```sh
RAYON_NUM_THREADS=1 cargo test --manifest-path src-tauri/Cargo.toml --lib growing_log_benchmark -- --ignored --nocapture --test-threads=1
```

This times a file-change sweep plus the next entry load using synthetic, isolated roots. Each case starts with 2,048 billed turns and adds 32 turns nine times. It exercises Claude, Codex, Kimi, Gemini JSONL, rewritten Cursor and Gemini JSON documents, and committed Antigravity SQLite updates. Run both the compact and 4 KiB-content fixtures. Fixture writes, the fresh-parser comparison, and day-total assertions are outside the timed interval. Compare the same harness in both builds; alternate executable order, discard one warm-up pair, and report medians across runs. `cold_ms` means the first parse into a new app cache, not an empty filesystem cache.

The returned rows, billing fields, session attribution, timestamps, and daily cost and token totals must match a fresh parse at every growth step. `growth_reported_lines_or_rows` is a decoder-work counter, **not** bytes read. After the first changed read establishes a checkpoint, JSONL inputs still verify the saved prefix before reusing parser state; rewritten snapshots must be inspected in full. Report the timings separately by source and content size, not as a single app-wide speedup.

### Reference results

On macOS (Apple M5 Pro, Cargo test profile, one Rayon worker), seven alternating trial pairs against `4fd273a` gave the following median elapsed times. Each cell covers all nine changes, including the first checkpoint build; it excludes the initial load. All 140 fresh-parser comparisons passed (seven formats × two fixture sizes × ten reads).

| Input | Compact, before → after (ms) | 4 KiB content, before → after (ms) |
| --- | ---: | ---: |
| Claude | 18.95 → 8.50 | 59.78 → 43.57 |
| Codex | 15.80 → 4.92 | 44.07 → 38.28 |
| Cursor | 15.91 → 16.31 | 52.52 → 38.32 |
| Kimi | 15.08 → 5.02 | 42.24 → 37.15 |
| Gemini JSONL | 14.78 → 5.06 | 40.78 → 37.02 |
| Gemini JSON document | 15.56 → 12.11 | 35.29 → 25.24 |
| Antigravity SQLite | 9.18 → 8.05 | 25.13 → 20.96 |

Summing the seven cases **within each trial** and then taking the median gave 106.40 → 60.24 ms (1.77×) for compact logs and 300.33 → 239.43 ms (1.25×) for content-heavy logs. Compact Cursor took about 0.4 ms longer over nine changes. All first-load medians were lower with a warm filesystem. These measurements cover the parser and cache only, not UI latency, energy, or battery life.

## On-device energy measurement

For an app-wide comparison, use release builds from before and after the change, the same machine and the same starting logs, integrations, refresh interval and display settings. Record three scenarios separately: 30 minutes with the popover hidden and no new logs; 30 minutes hidden while replaying identical timestamped log appends; and repeated popover opens during that replay. Warm both builds first. Alternate build order over at least three runs per scenario.

Record refresh duration and time from click to usable popover (median and p95), along with CPU time and wakeups for the app **and its webview/helper processes**. For the battery target, use a hardware energy counter or power meter over the same interval, also measuring the machine with the app quit. Report both total energy and the difference from that idle baseline. If variation in the baseline is larger than the app's contribution, report the result as inconclusive. Neither a shorter quota lookup nor fewer timer callbacks is a measurement in joules.
