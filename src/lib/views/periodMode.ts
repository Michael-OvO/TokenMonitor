import type { Messages } from "../i18n/messages.js";
import type { UsagePeriod } from "../types/index.js";

export function periodTabs(rolling: boolean, t: Messages): Array<{ value: UsagePeriod; label: string }> {
  const p = t.popover;
  return [
    { value: "5h", label: p.tabUsage },
    { value: "day", label: rolling ? p.tabLast24h : p.tabToday },
    { value: "week", label: rolling ? p.tabLast7d : p.tabWeekToDate },
    { value: "month", label: rolling ? p.tabLastMonth : p.tabMonthToDate },
    { value: "year", label: rolling ? p.tabLastYear : p.tabYearToDate },
  ];
}
