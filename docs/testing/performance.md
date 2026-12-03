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

## On-device energy measurement

For an app-wide comparison, use release builds from before and after the change, the same machine and the same starting logs, integrations, refresh interval and display settings. Record three scenarios separately: 30 minutes with the popover hidden and no new logs; 30 minutes hidden while replaying identical timestamped log appends; and repeated popover opens during that replay. Warm both builds first. Alternate build order over at least three runs per scenario.

Record refresh duration and time from click to usable popover (median and p95), along with CPU time and wakeups for the app **and its webview/helper processes**. For the battery target, use a hardware energy counter or power meter over the same interval, also measuring the machine with the app quit. Report both total energy and the difference from that idle baseline. If variation in the baseline is larger than the app's contribution, report the result as inconclusive. Neither a shorter quota lookup nor fewer timer callbacks is a measurement in joules.
