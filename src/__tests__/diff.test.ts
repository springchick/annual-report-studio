import { describe, expect, it } from "vitest";
import {
  changeTypeMeta,
  countSectionChanges,
  filterPromiseAudits,
  filterSectionParagraphs,
  formatMetricSnapshotValue,
  formatYoYDelta,
  pickDefaultReportPair,
  promiseCategoryMeta,
  promiseStatusMeta,
  summarizePromiseAudits,
} from "../lib/diff-utils";
import type {
  ParagraphDiffItem,
  PromiseAuditRecord,
  ReportRecord,
  SectionDiffGroup,
} from "../lib/types";

function makeReport(overrides: Partial<ReportRecord>): ReportRecord {
  return {
    id: "rep-1",
    company_id: "A_SH:600519",
    market: "A_SH",
    fiscal_year: 2024,
    report_type: "annual",
    title: "2024年年度报告",
    announcement_id: null,
    sha256: "sha",
    file_path: "/tmp/a.pdf",
    page_count: 150,
    is_revised: false,
    parse_status: "parsed",
    error_message: null,
    indexed_at: null,
    created_at: "2026-01-01T00:00:00Z",
    chunk_count: 120,
    ...overrides,
  };
}

function makeAudit(overrides: Partial<PromiseAuditRecord>): PromiseAuditRecord {
  return {
    id: "pa-1",
    company_id: "A_SH:600519",
    base_report_id: "rep-2024",
    target_report_id: "rep-2025",
    base_fiscal_year: 2024,
    target_fiscal_year: 2025,
    category: "revenue",
    promise_title: "营收增长15%目标",
    promise_text: "2025年力争实现营业收入增长15%",
    target_metric_hint: "营收+15%",
    actual_result_text: "实际实现营收增长16.2%",
    metric_snapshots: [],
    status: "fulfilled",
    verdict_reason: "超额完成目标",
    base_source_page: 22,
    base_source_bbox: null,
    base_source_snippet: null,
    target_source_page: 18,
    target_source_bbox: null,
    target_source_snippet: null,
    provider_used: "deepseek",
    created_at: "2026-04-01T00:00:00Z",
    updated_at: "2026-04-01T00:00:00Z",
    ...overrides,
  };
}

describe("diff-utils pure helpers", () => {
  it("picks two most recent adjacent annual reports preferring parsed & revised", () => {
    const reports: ReportRecord[] = [
      makeReport({ id: "r-2023", fiscal_year: 2023 }),
      makeReport({ id: "r-2024-orig", fiscal_year: 2024, is_revised: false }),
      makeReport({ id: "r-2024-rev", fiscal_year: 2024, is_revised: true }),
      makeReport({ id: "r-2025-semi", fiscal_year: 2025, report_type: "semi_annual" }),
      makeReport({ id: "r-2025", fiscal_year: 2025 }),
    ];

    const pair = pickDefaultReportPair(reports);
    expect(pair.baseId).toBe("r-2024-rev");
    expect(pair.targetId).toBe("r-2025");

    expect(pickDefaultReportPair([reports[0]])).toEqual({
      baseId: null,
      targetId: null,
    });
  });

  it("filters section paragraphs by changesOnly and keyword", () => {
    const paragraphs: ParagraphDiffItem[] = [
      {
        id: "p1",
        change_type: "unchanged",
        similarity: 1,
        base_text: "公司坚持稳健经营。",
        target_text: "公司坚持稳健经营。",
        base_page: 10,
        base_bbox: null,
        target_page: 10,
        target_bbox: null,
        inline_tokens: [],
      },
      {
        id: "p2",
        change_type: "modified",
        similarity: 0.72,
        base_text: "研发投入占比达到5.2%。",
        target_text: "研发投入占比提升至6.8%。",
        base_page: 12,
        base_bbox: null,
        target_page: 13,
        target_bbox: null,
        inline_tokens: [],
      },
      {
        id: "p3",
        change_type: "added",
        similarity: 0,
        base_text: null,
        target_text: "新增海外东南亚产能布局。",
        base_page: null,
        base_bbox: null,
        target_page: 15,
        target_bbox: null,
        inline_tokens: [],
      },
    ];

    expect(filterSectionParagraphs(paragraphs, { changesOnly: true, keyword: "" })).toHaveLength(2);
    expect(filterSectionParagraphs(paragraphs, { changesOnly: false, keyword: "" })).toHaveLength(3);
    const filtered = filterSectionParagraphs(paragraphs, {
      changesOnly: true,
      keyword: "海外",
    });
    expect(filtered.map((p) => p.id)).toEqual(["p3"]);

    const sec: SectionDiffGroup = {
      section_key: "mda",
      section_title: "管理层讨论与分析",
      base_section_title: null,
      target_section_title: null,
      base_pages: [10, 40],
      target_pages: [10, 42],
      is_narrative: true,
      added_count: 1,
      removed_count: 2,
      modified_count: 3,
      unchanged_count: 10,
      paragraphs,
    };
    expect(countSectionChanges(sec)).toBe(6);
  });

  it("summarizes and filters management promise audits", () => {
    const audits: PromiseAuditRecord[] = [
      makeAudit({ id: "1", status: "fulfilled", promise_title: "营收目标达成" }),
      makeAudit({ id: "2", status: "partial", promise_title: "华南产能扩建" }),
      makeAudit({ id: "3", status: "unfulfilled", promise_title: "海外收入翻倍计划" }),
      makeAudit({ id: "4", status: "scope_changed", promise_title: "研发费用口径变更" }),
    ];

    expect(summarizePromiseAudits(audits)).toEqual({
      total: 4,
      fulfilled: 1,
      partial: 1,
      unfulfilled: 1,
      scope_changed: 1,
    });

    expect(filterPromiseAudits(audits, "unfulfilled", "").map((a) => a.id)).toEqual(["3"]);
    expect(filterPromiseAudits(audits, "all", "华南").map((a) => a.id)).toEqual(["2"]);
  });

  it("formats metric snapshot values, YoY deltas, and metadata badges", () => {
    expect(formatMetricSnapshotValue(125_000_000, "元")).toBe("1.25 亿");
    expect(formatMetricSnapshotValue(34.567, "%")).toBe("34.57%");
    expect(formatMetricSnapshotValue(120.5, "亿元")).toBe("120.50 亿元");
    expect(formatMetricSnapshotValue(null, "亿元")).toBe("--");

    expect(formatYoYDelta(15.2)).toBe("+15.20%");
    expect(formatYoYDelta(-4.5)).toBe("-4.50%");
    expect(formatYoYDelta(null)).toBe("--");

    expect(changeTypeMeta("added").label).toBe("新增");
    expect(changeTypeMeta("removed").label).toBe("删减");
    expect(changeTypeMeta("modified").label).toBe("改写");
    expect(promiseStatusMeta("fulfilled").label).toBe("已兑现");
    expect(promiseStatusMeta("scope_changed").label).toBe("口径变更");
    expect(promiseCategoryMeta("dividend").label).toBe("分红回报");
    expect(promiseCategoryMeta("capex").label).toBe("资本开支");
  });
});
