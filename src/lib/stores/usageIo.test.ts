import { describe, it, expect } from "vitest";
import { getMessages } from "../i18n/index.js";
import {
  exportFileName,
  formatExportSummary,
  formatImportSummary,
  type ExportResult,
  type ImportResult,
} from "./usageIo.js";

const EN = getMessages("en");
const ZH = getMessages("zh-Hans");

describe("exportFileName", () => {
  it("extracts the file name from a Windows path", () => {
    expect(exportFileName("C:\\Users\\me\\Downloads\\TokenMonitor-Usage-20260602.json")).toBe(
      "TokenMonitor-Usage-20260602.json",
    );
  });

  it("extracts the file name from a POSIX path", () => {
    expect(exportFileName("/home/me/Downloads/TokenMonitor-Usage.json")).toBe(
      "TokenMonitor-Usage.json",
    );
  });
});

describe("formatExportSummary", () => {
  it("summarizes a multi-source export", () => {
    const r: ExportResult = { path: "/tmp/a.json", sourceCount: 2, recordCount: 1240 };
    expect(formatExportSummary(r, EN)).toBe("Saved 1,240 records from 2 sources → a.json");
  });

  it("uses singular for one source", () => {
    const r: ExportResult = { path: "/tmp/a.json", sourceCount: 1, recordCount: 5 };
    expect(formatExportSummary(r, EN)).toContain("from 1 source");
  });

  it("handles an empty archive", () => {
    const r: ExportResult = { path: "/tmp/a.json", sourceCount: 0, recordCount: 0 };
    expect(formatExportSummary(r, EN)).toBe("Nothing to export yet");
  });
});

describe("formatImportSummary", () => {
  it("reports new vs deduplicated counts", () => {
    const r: ImportResult = {
      sources: [],
      totalSeen: 1240,
      totalNew: 30,
      totalDeduped: 1210,
      skipped: 0,
    };
    expect(formatImportSummary(r, EN)).toBe("Imported 1,240 records · 30 new · 1,210 deduplicated");
  });

  it("appends a skipped count when JSONL lines were dropped", () => {
    const r: ImportResult = {
      sources: [],
      totalSeen: 1240,
      totalNew: 30,
      totalDeduped: 1210,
      skipped: 3,
    };
    expect(formatImportSummary(r, EN)).toBe(
      "Imported 1,240 records · 30 new · 1,210 deduplicated · 3 lines skipped",
    );
  });

  it("handles an empty/foreign file", () => {
    const r: ImportResult = { sources: [], totalSeen: 0, totalNew: 0, totalDeduped: 0, skipped: 0 };
    expect(formatImportSummary(r, EN)).toBe("No usage records found in that file");
  });

  it("reports skipped-only when every line was corrupt", () => {
    const r: ImportResult = { sources: [], totalSeen: 0, totalNew: 0, totalDeduped: 0, skipped: 2 };
    expect(formatImportSummary(r, EN)).toBe("No usable records found · 2 lines skipped");
  });
});

describe("summaries in zh-Hans", () => {
  const imported = { sources: [], totalSeen: 1240, totalNew: 30, totalDeduped: 1210 };

  it("words export results", () => {
    expect(formatExportSummary({ path: "/tmp/a.json", sourceCount: 2, recordCount: 1240 }, ZH)).toBe(
      "已从 2 个来源保存 1,240 条记录 → a.json",
    );
    expect(formatExportSummary({ path: "/home/u/b.json", sourceCount: 1, recordCount: 5 }, ZH)).toBe(
      "已从 1 个来源保存 5 条记录 → b.json",
    );
    expect(formatExportSummary({ path: "/tmp/a.json", sourceCount: 0, recordCount: 0 }, ZH)).toBe("暂无可导出的数据");
  });

  it("words import results, with and without skipped lines", () => {
    expect(formatImportSummary({ ...imported, skipped: 0 } as ImportResult, ZH)).toBe(
      "已导入 1,240 条记录 · 新增 30 条 · 去重 1,210 条",
    );
    expect(formatImportSummary({ ...imported, skipped: 1 } as ImportResult, ZH)).toBe(
      "已导入 1,240 条记录 · 新增 30 条 · 去重 1,210 条 · 已跳过 1 行",
    );
    const none = { sources: [], totalSeen: 0, totalNew: 0, totalDeduped: 0 };
    expect(formatImportSummary({ ...none, skipped: 0 } as ImportResult, ZH)).toBe("该文件中没有用量记录");
    expect(formatImportSummary({ ...none, skipped: 3 } as ImportResult, ZH)).toBe("未找到可用记录 · 已跳过 3 行");
  });

  it("keeps the English singular forms", () => {
    const none = { sources: [], totalSeen: 0, totalNew: 0, totalDeduped: 0 };
    expect(formatImportSummary({ ...none, skipped: 1 } as ImportResult, EN)).toBe("No usable records found · 1 line skipped");
    expect(formatImportSummary({ ...imported, skipped: 1 } as ImportResult, EN)).toBe(
      "Imported 1,240 records · 30 new · 1,210 deduplicated · 1 line skipped",
    );
  });
});
