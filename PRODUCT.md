# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

(A Tauri v2 desktop app: a Svelte 5 webview shown as a macOS menu-bar popover, a Windows/Linux tray popover,
and an optional FloatBall overlay. It should read as a native macOS menu-bar extra.)

## Users

Developers who use AI coding agents (Claude Code, Codex CLI, Cursor, Kimi Code, Gemini CLI, Antigravity) every
day. They click the menu-bar item between tasks, read the answer in a second or two, and go back to work. The
primary user works on a large external monitor as well as a laptop.

## Product Purpose

Local-first monitor of AI coding-agent token spend and plan rate limits. It parses session logs on disk, prices
them locally, and shows spend plus rate-limit usage without sending data anywhere. Success: a glance tells the
user how much of their limits is left and what they have spent, with deeper detail one step away.

## Positioning

Reads every supported agent's own local logs and meters on the user's machine, merges them into one view per
provider and across providers, and learns the dollar budget behind each rate-limit window. No account, no
server.

## Operating Context

- Opened from the menu bar (macOS) or tray (Windows/Linux) dozens of times a day; closed by clicking away.
- Provider tabs (All, Claude, Codex, Gemini, and others) and period tabs (Usage = current 5-hour window, Today,
  week/month/year to date) are the main navigation.
- Main popover content: cost and tokens, file-edit composition, rate-limit windows with resets and daily plan
  pace, cost/tokens by model chart (bar, line, pie), and a breakdown by agents, projects, devices and models.
- Settings, onboarding/permissions, calendar and devices views are secondary screens inside the same popover.
- English and Simplified Chinese UI.

## Capabilities and Constraints

- Popover is a fixed-width webview; height follows content up to a screen-derived cap, then scrolls.
- Display Size (Settings) changes the text scale and window width; the webview is never zoomed.
- Light, dark and system themes; optional glass effect (HudWindow on macOS, Mica/Acrylic on Windows).
- Per-provider brand accent colors (Claude orange, Codex blue, Cursor indigo, Kimi violet, Gemini blue).

## Brand Commitments

- The committed look as of v0.22 (dark flat surface, hairline dividers, two small Cost/Tokens cards, compact
  segmented tabs) is the visual authority: clean and simple. Refine it; do not replace it. Confirmed 2026-12-04
  after three replacements were rejected: an all-10px flattening pass, an enlarged type scale ("like a phone for
  the elderly"), and a Control Center module/card redesign.
- Small and refined: never solve readability by making everything big or heavy. Uniform webview zoom was
  rejected too; Display Size scales text only.
- Rate-limit usage and spend are equally important and both lead.
- Keep the per-provider brand accent colors, the two rows of provider and period tabs, and the winking avatar
  next to the provider name.

## Evidence on Hand

Real usage data comes from the user's own logs at runtime; there are no customers, testimonials or benchmarks.
Do not invent them.

## Product Principles

1. A glance answers the question: limits left and money spent, before anything else.
2. Clean and simple: the existing quiet, flat look; no new decoration, cards or containers.
3. Quiet by default: one accent per provider, muted secondary text, no decoration that carries no data.
4. Detail on demand: charts and breakdowns sit below the summary and never crowd it.
5. Local and honest: estimates are labeled as estimates; nothing is fabricated.
