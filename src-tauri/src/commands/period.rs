use crate::models::{PeriodRange, PeriodRangeKind, RateLimitsPayload};
use chrono::{DateTime, Datelike, Duration, Local, Months, NaiveDate, TimeZone, Weekday};
use std::sync::atomic::{AtomicBool, Ordering};

/// A single mode for day/week/month/year; Usage is independent.
static ROLLING_PERIODS: AtomicBool = AtomicBool::new(false);

// Retain the old IPC's weekday argument for compatibility; weeks now start Monday.
pub(crate) fn set_period_config(_week_start: Weekday, rolling: bool) {
    ROLLING_PERIODS.store(rolling, Ordering::Relaxed);
}

pub(crate) fn period_config() -> (Weekday, bool) {
    (Weekday::Mon, ROLLING_PERIODS.load(Ordering::Relaxed))
}

#[cfg(test)]
pub(crate) fn parse_bucket_start_date(sort_key: &str) -> Result<NaiveDate, chrono::ParseError> {
    NaiveDate::parse_from_str(sort_key, "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(&format!("{sort_key}-01"), "%Y-%m-%d"))
}

/// Normalize a (base_year, base_month) pair shifted by `offset` months into a valid (year, month).
pub(crate) fn resolve_month_offset(base_year: i32, base_month: u32, offset: i32) -> (i32, u32) {
    let mut y = base_year;
    let mut m = base_month as i32 + offset;
    while m <= 0 {
        y -= 1;
        m += 12;
    }
    while m > 12 {
        y += 1;
        m -= 12;
    }
    (y, m as u32)
}

/// Return the first day of the month following (year, month).
/// Returns None if the resulting date is out of range.
pub(crate) fn first_of_next_month(year: i32, month: u32) -> Option<NaiveDate> {
    if month == 12 {
        NaiveDate::from_ymd_opt(year.checked_add(1)?, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    }
}

fn local_midnight(date: NaiveDate) -> DateTime<Local> {
    let naive = date.and_hms_opt(0, 0, 0).unwrap_or_default();
    match Local.from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) | chrono::LocalResult::Ambiguous(dt, _) => dt,
        // ponytail: DST spring-forward can skip midnight; one hour later still
        // lands on the intended calendar day for date-period bounds.
        chrono::LocalResult::None => Local
            .from_local_datetime(&(naive + Duration::hours(1)))
            .earliest()
            .unwrap_or_else(Local::now),
    }
}

/// Resolved date range and label for a (period, offset) pair.
/// Single source of truth — computed once and threaded through the pipeline.
pub(crate) struct PeriodBounds {
    pub start: NaiveDate,
    pub period_label: String,
    /// Dates behind `period_label`; `None` for the 5h view and ad-hoc ranges.
    pub period_range: Option<PeriodRange>,
    /// Inclusive start instant. Calendar periods: local midnight of `start`.
    pub range_start: DateTime<Local>,
    /// Exclusive end instant; current to-date and rolling windows end now.
    pub range_end: DateTime<Local>,
}

impl PeriodBounds {
    /// Calendar period `[start, end)`; the label is written from `range`.
    fn from_dates(start: NaiveDate, end: NaiveDate, range: PeriodRange) -> Self {
        Self {
            range_start: local_midnight(start),
            range_end: local_midnight(end),
            start,
            period_label: format_period_range(range),
            period_range: Some(range),
        }
    }

    /// Instant range whose label is written from `range`.
    fn from_range_dated(
        range_start: DateTime<Local>,
        range_end: DateTime<Local>,
        range: PeriodRange,
    ) -> Self {
        Self {
            period_range: Some(range),
            ..Self::from_range(range_start, range_end, format_period_range(range))
        }
    }

    pub(crate) fn from_range(
        range_start: DateTime<Local>,
        range_end: DateTime<Local>,
        period_label: String,
    ) -> Self {
        let start = range_start.date_naive();
        Self {
            start,
            period_label,
            period_range: None,
            range_start,
            range_end,
        }
    }

    pub fn contains_timestamp(&self, ts: DateTime<Local>) -> bool {
        ts >= self.range_start && ts < self.range_end
    }
}

/// Claude/Codex official 5h window end (`resets_at`). Cursor has no 5h meter
/// (billing cycle), so All/Cursor reuse Claude's window. Missing → `None`
/// and callers fall back to rolling `now-5h..now`.
pub(crate) fn official_five_hour_reset(
    provider: &str,
    payload: Option<&RateLimitsPayload>,
) -> Option<DateTime<Local>> {
    let payload = payload?;
    let window = match provider {
        // Codex's primary limit can be weekly. Only a five-hour meter
        // anchors this view; without one it must keep tracking rolling spend.
        "codex" => payload
            .codex
            .as_ref()?
            .windows
            .iter()
            .find(|w| w.window_minutes == Some(300)),
        _ => payload
            .claude
            .as_ref()?
            .windows
            .iter()
            .find(|w| w.window_id == "five_hour"),
    }?;
    let resets = window.resets_at.as_deref()?;
    DateTime::parse_from_rfc3339(resets)
        .ok()
        .map(|dt| dt.with_timezone(&Local))
}

pub(crate) fn resolve_period_bounds_for_provider(
    period: &str,
    offset: i32,
    provider: &str,
    rate_limits: Option<&RateLimitsPayload>,
) -> Result<PeriodBounds, String> {
    let reset = if period == "5h" {
        official_five_hour_reset(provider, rate_limits)
    } else {
        None
    };
    resolve_period_bounds_with_reset(period, offset, reset)
}

pub(crate) fn resolve_period_bounds(period: &str, offset: i32) -> Result<PeriodBounds, String> {
    resolve_period_bounds_with_reset(period, offset, None)
}

pub(crate) fn resolve_period_bounds_with_reset(
    period: &str,
    offset: i32,
    five_hour_reset: Option<DateTime<Local>>,
) -> Result<PeriodBounds, String> {
    let (week_start, rolling) = period_config();
    resolve_period_bounds_configured(
        period,
        offset,
        Local::now(),
        five_hour_reset,
        week_start,
        rolling,
    )
}

fn five_hour_range(
    offset: i32,
    now: DateTime<Local>,
    reset: Option<DateTime<Local>>,
) -> (DateTime<Local>, DateTime<Local>) {
    let window = Duration::hours(5);
    // Official window is [resets_at - 5h, resets_at). Offset shifts by whole
    // windows. Expired/missing resets_at: rolling now-5h..now — not calendar
    // days, not JSONL session gaps.
    let end = match reset.filter(|r| *r > now) {
        Some(r) => r + window * offset,
        None => now + window * offset,
    };
    (end - window, end)
}

/// Test-only: calendar-aligned, Monday-start bounds at a fixed `now`.
#[cfg(test)]
pub(crate) fn resolve_period_bounds_at(
    period: &str,
    offset: i32,
    now: DateTime<Local>,
    five_hour_reset: Option<DateTime<Local>>,
) -> Result<PeriodBounds, String> {
    resolve_period_bounds_configured(period, offset, now, five_hour_reset, Weekday::Mon, false)
}

/// Both boundaries are shifted from the same anchor, so month-end clamping
/// never creates gaps or overlaps when navigating history.
fn rolling_bounds(period: &str, offset: i32, now: DateTime<Local>) -> Option<PeriodBounds> {
    let shift = |units: i32| -> Option<DateTime<Local>> {
        if units == 0 {
            return Some(now);
        }
        match period {
            "day" => now.checked_add_signed(Duration::hours(24 * i64::from(units))),
            "week" => now.checked_add_signed(Duration::hours(168 * i64::from(units))),
            "month" | "year" => {
                let months = units.checked_mul(if period == "year" { 12 } else { 1 })?;
                let date = shift_months(now.date_naive(), months)?;
                let naive = date.and_time(now.time());
                // Choose the first occurrence at fall-back and move through a
                // skipped spring-forward hour, preserving a usable boundary.
                Local.from_local_datetime(&naive).earliest().or_else(|| {
                    Local
                        .from_local_datetime(&(naive + Duration::hours(1)))
                        .earliest()
                })
            }
            _ => None,
        }
    };
    let end = shift(offset)?;
    let start = shift(offset.checked_sub(1)?)?;
    let range = PeriodRange {
        kind: PeriodRangeKind::Range,
        start: start.date_naive(),
        end: end.date_naive(),
    };
    Some(PeriodBounds::from_range_dated(start, end, range))
}

fn shift_months(d: NaiveDate, months: i32) -> Option<NaiveDate> {
    if months >= 0 {
        d.checked_add_months(Months::new(months as u32))
    } else {
        d.checked_sub_months(Months::new(months.unsigned_abs()))
    }
}

fn resolve_period_bounds_configured(
    period: &str,
    offset: i32,
    now: DateTime<Local>,
    five_hour_reset: Option<DateTime<Local>>,
    _week_start: Weekday,
    rolling: bool,
) -> Result<PeriodBounds, String> {
    let today = now.date_naive();
    if rolling && matches!(period, "day" | "week" | "month" | "year") {
        return rolling_bounds(period, offset, now)
            .ok_or_else(|| format!("Rolling {period} offset out of range: {offset}"));
    }
    let mut bounds = match period {
        "5h" => {
            let (range_start, range_end) = five_hour_range(offset, now, five_hour_reset);
            Ok(PeriodBounds::from_range(
                range_start,
                range_end,
                String::new(),
            ))
        }
        "day" => {
            let target = today + Duration::days(offset as i64);
            Ok(PeriodBounds::from_dates(
                target,
                target + Duration::days(1),
                PeriodRange {
                    kind: PeriodRangeKind::Day,
                    start: target,
                    end: target,
                },
            ))
        }
        "week" => {
            let days_since_start = now.weekday().num_days_from_monday();
            let current_monday = today - Duration::days(days_since_start as i64);
            let target_monday = current_monday + Duration::days((offset * 7) as i64);
            let end = target_monday + Duration::days(7);
            let target_sunday = end - Duration::days(1);
            Ok(PeriodBounds::from_dates(
                target_monday,
                end,
                PeriodRange {
                    kind: PeriodRangeKind::Span,
                    start: target_monday,
                    end: target_sunday,
                },
            ))
        }
        "month" => {
            let (year, month) = resolve_month_offset(now.year(), now.month(), offset);
            let start = NaiveDate::from_ymd_opt(year, month, 1)
                .ok_or_else(|| format!("Invalid month: year={year}, month={month}"))?;
            let end = first_of_next_month(year, month)
                .ok_or_else(|| format!("Invalid next month: year={year}, month={month}"))?;
            Ok(PeriodBounds::from_dates(
                start,
                end,
                PeriodRange {
                    kind: PeriodRangeKind::Month,
                    start,
                    end: end - Duration::days(1),
                },
            ))
        }
        "year" => {
            let target_year = now
                .year()
                .checked_add(offset)
                .ok_or_else(|| format!("Year offset overflow: {offset}"))?;
            let start = NaiveDate::from_ymd_opt(target_year, 1, 1)
                .ok_or_else(|| format!("Invalid year: {target_year}"))?;
            let next_year = target_year
                .checked_add(1)
                .ok_or_else(|| format!("Year+1 overflow: {target_year}"))?;
            let end = NaiveDate::from_ymd_opt(next_year, 1, 1)
                .ok_or_else(|| format!("Invalid next year: {next_year}"))?;
            Ok(PeriodBounds::from_dates(
                start,
                end,
                PeriodRange {
                    kind: PeriodRangeKind::Year,
                    start,
                    end: end - Duration::days(1),
                },
            ))
        }
        _ => Err(format!("Unknown period: {period}")),
    }?;
    if period != "5h" && offset == 0 {
        // Up to now: a span from the period's first day, or just today when
        // the period starts today (a Monday, the 1st, Jan 1), so the label
        // never reads "Nov 30 – 30".
        let start = bounds.start;
        let kind = if start == today {
            PeriodRangeKind::Day
        } else {
            PeriodRangeKind::Span
        };
        bounds = PeriodBounds::from_range_dated(
            bounds.range_start,
            now,
            PeriodRange {
                kind,
                start,
                end: today,
            },
        );
    }
    Ok(bounds)
}

/// Convenience wrapper for callers that only need (start, end) dates.
#[cfg(test)]
pub(crate) fn compute_date_bounds(period: &str, offset: i32) -> Option<(NaiveDate, NaiveDate)> {
    resolve_period_bounds(period, offset).ok().map(|b| {
        let end = b.range_end.date_naive()
            + if b.range_end.time() == chrono::NaiveTime::MIN {
                Duration::zero()
            } else {
                Duration::days(1)
            };
        (b.start, end)
    })
}

/// English label for `range`; the UI words the same dates in other languages.
pub(crate) fn format_period_range(range: PeriodRange) -> String {
    match range.kind {
        PeriodRangeKind::Day => format_day_label(range.start),
        PeriodRangeKind::Span => format_week_label(range.start, range.end),
        PeriodRangeKind::Month => format_month_label(range.start),
        PeriodRangeKind::Year => format_year_label(range.start.year()),
        PeriodRangeKind::Range => format!(
            "{} \u{2013} {}",
            range.start.format("%b %-d, %Y"),
            range.end.format("%b %-d, %Y")
        ),
    }
}

pub(crate) fn format_day_label(date: NaiveDate) -> String {
    date.format("%B %-d, %Y").to_string()
}

pub(crate) fn format_week_label(monday: NaiveDate, sunday: NaiveDate) -> String {
    if monday.year() != sunday.year() {
        format!(
            "{} \u{2013} {}",
            monday.format("%b %-d, %Y"),
            sunday.format("%b %-d, %Y")
        )
    } else if monday.month() != sunday.month() {
        format!(
            "{} \u{2013} {}",
            monday.format("%b %-d"),
            sunday.format("%b %-d, %Y")
        )
    } else {
        format!(
            "{} \u{2013} {}",
            monday.format("%b %-d"),
            sunday.format("%-d, %Y")
        )
    }
}

pub(crate) fn format_month_label(first_of_month: NaiveDate) -> String {
    first_of_month.format("%B %Y").to_string()
}

pub(crate) fn format_year_label(year: i32) -> String {
    year.to_string()
}

pub(crate) fn month_offset_from_now(year: i32, month: u32) -> i32 {
    let now = Local::now();
    (year - now.year()) * 12 + month as i32 - now.month() as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ProviderRateLimits, RateLimitWindow, RateLimitsPayload};

    fn local(year: i32, month: u32, day: u32, hour: u32, min: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(year, month, day, hour, min, 0)
            .single()
            .unwrap()
    }

    fn claude_payload(resets_at: &str) -> RateLimitsPayload {
        RateLimitsPayload {
            claude: Some(ProviderRateLimits {
                provider: "claude".into(),
                plan_tier: None,
                windows: vec![RateLimitWindow::new(
                    "five_hour".into(),
                    "Session (5hr)".into(),
                    10.0,
                    Some(resets_at.to_string()),
                )],
                extra_usage: None,
                credits: None,
                stale: false,
                error: None,
                retry_after_seconds: None,
                cooldown_until: None,
                fetched_at: resets_at.to_string(),
            }),
            codex: None,
            cursor: None,
            kimi: None,
            gemini: None,
        }
    }

    #[test]
    fn to_date_starts_at_calendar_boundary_and_ends_now() {
        let now = local(2026, 9, 16, 12, 30);
        for (period, start) in [
            ("day", local(2026, 9, 16, 0, 0)),
            ("week", local(2026, 9, 14, 0, 0)),
            ("month", local(2026, 9, 1, 0, 0)),
            ("year", local(2026, 1, 1, 0, 0)),
        ] {
            let b = resolve_period_bounds_configured(period, 0, now, None, Weekday::Sun, false)
                .unwrap();
            assert_eq!(b.range_start, start, "{period}");
            assert_eq!(b.range_end, now, "{period}");
            assert!(!b.contains_timestamp(now));
        }
        let prev = resolve_period_bounds_at("week", -1, now, None).unwrap();
        assert_eq!(prev.range_start, local(2026, 9, 7, 0, 0));
        assert_eq!(prev.range_end, local(2026, 9, 14, 0, 0));
    }

    #[test]
    fn rolling_windows_end_now_and_history_is_adjacent() {
        let now = local(2026, 3, 31, 12, 30);
        for (period, start) in [
            ("day", now - Duration::hours(24)),
            ("week", now - Duration::hours(168)),
            ("month", local(2026, 2, 28, 12, 30)),
            ("year", local(2025, 3, 31, 12, 30)),
        ] {
            let current =
                resolve_period_bounds_configured(period, 0, now, None, Weekday::Mon, true).unwrap();
            assert_eq!(current.range_start, start, "{period}");
            assert_eq!(current.range_end, now, "{period}");
            let prev = resolve_period_bounds_configured(period, -1, now, None, Weekday::Mon, true)
                .unwrap();
            assert_eq!(prev.range_end, start, "{period}");
            let older = resolve_period_bounds_configured(period, -2, now, None, Weekday::Mon, true)
                .unwrap();
            assert_eq!(older.range_end, prev.range_start, "{period}");
        }
        let leap = local(2024, 2, 29, 12, 30);
        let year =
            resolve_period_bounds_configured("year", 0, leap, None, Weekday::Mon, true).unwrap();
        assert_eq!(year.range_start, local(2023, 2, 28, 12, 30));
        let reset = now + Duration::hours(2);
        let usage = resolve_period_bounds_configured("5h", 0, now, Some(reset), Weekday::Mon, true)
            .unwrap();
        assert_eq!(usage.range_end, reset);
    }

    #[test]
    fn rolling_label_stops_on_the_date() {
        let now = local(2025, 5, 25, 15, 42);
        let bounds =
            resolve_period_bounds_configured("year", 0, now, None, Weekday::Mon, true).unwrap();
        assert_eq!(bounds.period_label, "May 25, 2024 \u{2013} May 25, 2025");
        assert!(!bounds.period_label.contains(':'));
        assert_eq!(bounds.range_end, now);
        assert!(!bounds.contains_timestamp(local(2025, 5, 26, 0, 0)));
    }

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    fn range(kind: PeriodRangeKind, start: NaiveDate, end: NaiveDate) -> Option<PeriodRange> {
        Some(PeriodRange { kind, start, end })
    }

    #[test]
    fn period_range_carries_the_dates_behind_each_label() {
        // Tuesday, Dec 2 2026.
        let now = local(2026, 12, 2, 15, 0);
        let at = |period: &str, offset: i32| {
            resolve_period_bounds_at(period, offset, now, None).unwrap()
        };

        let today = at("day", 0);
        assert_eq!(
            today.period_range,
            range(PeriodRangeKind::Day, date(2026, 12, 2), date(2026, 12, 2))
        );
        assert_eq!(today.period_label, "December 2, 2026");

        // The current week, month and year run up to today as a span.
        let week = at("week", 0);
        assert_eq!(
            week.period_range,
            range(PeriodRangeKind::Span, date(2026, 11, 30), date(2026, 12, 2))
        );
        assert_eq!(week.period_label, "Nov 30 \u{2013} Dec 2, 2026");
        let month = at("month", 0);
        assert_eq!(
            month.period_range,
            range(PeriodRangeKind::Span, date(2026, 12, 1), date(2026, 12, 2))
        );
        assert_eq!(month.period_label, "Dec 1 \u{2013} 2, 2026");
        let year = at("year", 0);
        assert_eq!(
            year.period_range,
            range(PeriodRangeKind::Span, date(2026, 1, 1), date(2026, 12, 2))
        );
        assert_eq!(year.period_label, "Jan 1 \u{2013} Dec 2, 2026");

        // Past periods keep their whole calendar range.
        let past_day = at("day", -1);
        assert_eq!(
            past_day.period_range,
            range(PeriodRangeKind::Day, date(2026, 12, 1), date(2026, 12, 1))
        );
        let last_week = at("week", -1);
        assert_eq!(
            last_week.period_range,
            range(
                PeriodRangeKind::Span,
                date(2026, 11, 23),
                date(2026, 11, 29)
            )
        );
        assert_eq!(last_week.period_label, "Nov 23 \u{2013} 29, 2026");
        let last_month = at("month", -1);
        assert_eq!(
            last_month.period_range,
            range(
                PeriodRangeKind::Month,
                date(2026, 11, 1),
                date(2026, 11, 30)
            )
        );
        assert_eq!(last_month.period_label, "November 2026");
        let last_year = at("year", -1);
        assert_eq!(
            last_year.period_range,
            range(PeriodRangeKind::Year, date(2025, 1, 1), date(2025, 12, 31))
        );
        assert_eq!(last_year.period_label, "2025");

        assert_eq!(at("5h", 0).period_range, None);
    }

    #[test]
    fn period_range_spans_a_new_year_and_a_monday_start() {
        // Week of Dec 29 2025 – Jan 4 2026.
        let now = local(2026, 1, 7, 9, 0);
        let week = resolve_period_bounds_at("week", -1, now, None).unwrap();
        assert_eq!(
            week.period_range,
            range(PeriodRangeKind::Span, date(2025, 12, 29), date(2026, 1, 4))
        );
        assert_eq!(week.period_label, "Dec 29, 2025 \u{2013} Jan 4, 2026");

        // On a Monday the current week is just today, written as one day.
        let monday = local(2026, 11, 30, 9, 0);
        let wtd = resolve_period_bounds_at("week", 0, monday, None).unwrap();
        assert_eq!(
            wtd.period_range,
            range(PeriodRangeKind::Day, date(2026, 11, 30), date(2026, 11, 30))
        );
        assert_eq!(wtd.period_label, "November 30, 2026");

        // Likewise the month on the 1st and the year on Jan 1.
        let first = local(2026, 12, 1, 9, 0);
        let mtd = resolve_period_bounds_at("month", 0, first, None).unwrap();
        assert_eq!(mtd.period_label, "December 1, 2026");
        let new_year = local(2026, 1, 1, 9, 0);
        let ytd = resolve_period_bounds_at("year", 0, new_year, None).unwrap();
        assert_eq!(
            ytd.period_range,
            range(PeriodRangeKind::Day, date(2026, 1, 1), date(2026, 1, 1))
        );
        // The bounds still cover the whole day so far.
        assert_eq!(ytd.range_start, local(2026, 1, 1, 0, 0));
    }

    #[test]
    fn rolling_period_range_writes_both_ends() {
        let now = local(2025, 5, 25, 15, 42);
        let bounds =
            resolve_period_bounds_configured("year", 0, now, None, Weekday::Mon, true).unwrap();
        assert_eq!(
            bounds.period_range,
            range(PeriodRangeKind::Range, date(2024, 5, 25), date(2025, 5, 25))
        );
        assert_eq!(
            bounds.period_label,
            format_period_range(bounds.period_range.unwrap())
        );
    }

    #[test]
    fn period_range_serializes_as_plain_dates_and_old_payloads_still_load() {
        let json = serde_json::to_value(PeriodRange {
            kind: PeriodRangeKind::Span,
            start: date(2026, 11, 24),
            end: date(2026, 11, 30),
        })
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({"kind": "span", "start": "2026-11-24", "end": "2026-11-30"})
        );

        // A payload cached before the field existed.
        let mut old = serde_json::to_value(crate::models::UsagePayload::default()).unwrap();
        old.as_object_mut().unwrap().remove("period_range");
        let loaded: crate::models::UsagePayload = serde_json::from_value(old).unwrap();
        assert_eq!(loaded.period_range, None);
    }

    #[test]
    fn five_h_uses_official_reset_window() {
        let now = local(2026, 8, 14, 16, 0);
        let reset = local(2026, 8, 14, 18, 0);
        let bounds = resolve_period_bounds_at("5h", 0, now, Some(reset)).unwrap();
        assert_eq!(bounds.range_start, reset - Duration::hours(5));
        assert_eq!(bounds.range_end, reset);
        assert!(bounds.contains_timestamp(local(2026, 8, 14, 13, 30)));
        assert!(!bounds.contains_timestamp(local(2026, 8, 14, 12, 59)));
    }

    #[test]
    fn five_h_cross_midnight_keeps_previous_evening() {
        let now = local(2026, 8, 15, 1, 0);
        let reset = local(2026, 8, 15, 3, 0);
        let bounds = resolve_period_bounds_at("5h", 0, now, Some(reset)).unwrap();
        assert_eq!(bounds.start, NaiveDate::from_ymd_opt(2026, 8, 14).unwrap());
        assert!(bounds.contains_timestamp(local(2026, 8, 14, 23, 0)));
        assert!(!bounds.contains_timestamp(local(2026, 8, 14, 21, 59)));
    }

    #[test]
    fn five_h_without_reset_is_rolling_now_minus_five_hours() {
        let now = local(2026, 8, 14, 16, 0);
        let bounds = resolve_period_bounds_at("5h", 0, now, None).unwrap();
        assert_eq!(bounds.range_end, now);
        assert_eq!(bounds.range_start, now - Duration::hours(5));
    }

    #[test]
    fn five_h_expired_reset_falls_back_to_rolling() {
        let now = local(2026, 8, 14, 16, 0);
        let reset = local(2026, 8, 14, 15, 0);
        let bounds = resolve_period_bounds_at("5h", 0, now, Some(reset)).unwrap();
        assert_eq!(bounds.range_end, now);
        assert_eq!(bounds.range_start, now - Duration::hours(5));
    }

    #[test]
    fn five_h_offset_is_previous_window() {
        let now = local(2026, 8, 14, 16, 0);
        let reset = local(2026, 8, 14, 18, 0);
        let bounds = resolve_period_bounds_at("5h", -1, now, Some(reset)).unwrap();
        assert_eq!(bounds.range_end, reset - Duration::hours(5));
        assert_eq!(bounds.range_start, reset - Duration::hours(10));
    }

    #[test]
    fn official_reset_reads_claude_five_hour() {
        let reset = local(2026, 8, 14, 18, 0);
        let payload = claude_payload(&reset.to_rfc3339());
        assert_eq!(
            official_five_hour_reset("claude", Some(&payload)),
            Some(reset)
        );
        assert_eq!(official_five_hour_reset("all", Some(&payload)), Some(reset));
        assert_eq!(
            official_five_hour_reset("cursor", Some(&payload)),
            Some(reset)
        );
        assert!(official_five_hour_reset("codex", Some(&payload)).is_none());
    }

    #[test]
    fn codex_five_hour_view_uses_duration_not_primary_id() {
        let now = local(2026, 12, 3, 17, 0);
        let weekly_reset = now + Duration::days(6);
        let session_reset = now + Duration::hours(2);
        let mut payload = claude_payload(&session_reset.to_rfc3339());
        let mut codex = payload.claude.take().unwrap();
        codex.provider = "codex".into();
        let window = |id: &str, minutes, reset: DateTime<Local>| {
            RateLimitWindow::new(id.into(), String::new(), 25.0, Some(reset.to_rfc3339()))
                .with_minutes(Some(minutes))
        };
        codex.windows = vec![window("primary", 10_080, weekly_reset)];
        payload.codex = Some(codex);

        let reset = official_five_hour_reset("codex", Some(&payload));
        assert_eq!(
            five_hour_range(0, now, reset),
            (now - Duration::hours(5), now)
        );

        for (five_hour_id, weekly_id) in [("primary", "secondary"), ("secondary", "primary")] {
            payload.codex.as_mut().unwrap().windows = vec![
                window(weekly_id, 10_080, weekly_reset),
                window(five_hour_id, 300, session_reset),
            ];
            assert_eq!(
                official_five_hour_reset("codex", Some(&payload)),
                Some(session_reset)
            );
        }
    }
}
