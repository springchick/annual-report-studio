import { describe, expect, it } from "vitest";
import {
  buildCellIndex,
  buildDefaultMatrixExportFilename,
  createBlankMatrixColumn,
  extractAvailableFiscalYears,
  extractReportCompanies,
  filterReportOptionsByMode,
  getCellKey,
  getCellStatusMeta,
  getProviderBadgeLabel,
  getScopeLongLabel,
  getScopeShortLabel,
  inferMatrixScopePreview,
  sanitizeMatrixColumns,
  summarizeMatrixRunProgress,
  upsertMatrixCell,
} from "../lib/matrix-utils";
import type { MatrixCell, MatrixColumn, MatrixReportOption, MatrixRun } from "../lib/types";

function makeReportOption(overrides: Partial<MatrixReportOption> = {}): MatrixReportOption {
  return {
    report_id: "rep-1",
    company_id: "A_SH:600519",
    company_code: "600519",
    company_name: "贵州茅台",
    fiscal_year: 2024,
    report_type: "annual",
    title: "贵州茅台2024年年度报告",
    page_count: 180,
    chunk_count: 420,
    ...overrides,
  };
}

function makeCell(overrides: Partial<MatrixCell> = {}): MatrixCell {
  return {
    id: "c1",
    run_id: "run-1",
    row_key: "rep-1",
    col_key: "revenue_drivers",
    report_id: "rep-1",
    company_id: "A_SH:600519",
    fiscal_year: 2024,
    scope_used: "narrative",
    status: "pending",
    answer_summary: "",
    answer_detail: "",
    source_report_id: null,
    source_page: null,
    source_bbox: null,
    source_snippet: null,
    citations: [],
    provider_used: null,
    error_message: null,
    updated_at: "2026-12-30T00:00:00Z",
    ...overrides,
  };
}

describe("matrix workbench utilities", () => {
  it("routes question scope preview consistently with backend rules", () => {
    expect(inferMatrixScopePreview("商誉减值明细", "narrative")).toBe("narrative");
    expect(inferMatrixScopePreview("核心营收驱动", "all")).toBe("all");
    expect(inferMatrixScopePreview("核心营收驱动", "core_chapters")).toBe("core_chapters");
    expect(inferMatrixScopePreview("核心营收驱动", "financial_report")).toBe("financial_report");

    expect(inferMatrixScopePreview("报告期前五大客户销售占比及集中度变化", "auto")).toBe("all");
    expect(inferMatrixScopePreview("应收账款账龄与坏账准备", null)).toBe("all");
    expect(inferMatrixScopePreview("报告期核心营收驱动与毛利率变化", "auto")).toBe("narrative");
    expect(inferMatrixScopePreview("现金分红预案与股东回报承诺", undefined)).toBe("narrative");
  });

  it("extracts fiscal years, companies, and filters reports by row mode", () => {
    const options: MatrixReportOption[] = [
      makeReportOption({
        report_id: "mt-2023",
        fiscal_year: 2023,
        report_type: "annual",
      }),
      makeReportOption({
        report_id: "mt-2024-semi",
        fiscal_year: 2024,
        report_type: "semi_annual",
      }),
      makeReportOption({
        report_id: "mt-2024",
        fiscal_year: 2024,
        report_type: "annual",
      }),
      makeReportOption({
        report_id: "wly-2024",
        company_id: "A_SZ:000858",
        company_code: "000858",
        company_name: "五粮液",
        fiscal_year: 2024,
        report_type: "annual",
      }),
    ];

    expect(extractAvailableFiscalYears(options)).toEqual([2024, 2023]);
    expect(extractReportCompanies(options).map((c) => c.company_code)).toEqual([
      "000858",
      "600519",
    ]);

    const single = filterReportOptionsByMode(options, "single_company_years", "A_SH:600519", null);
    expect(single.map((r) => r.report_id)).toEqual(["mt-2024", "mt-2024-semi", "mt-2023"]);

    const watchlistIds = new Set(["A_SH:600519"]);
    const multiAll = filterReportOptionsByMode(
      options,
      "multi_company_year",
      null,
      2024,
      watchlistIds,
      false,
    );
    expect(multiAll.map((r) => r.report_id)).toEqual(["mt-2024", "wly-2024", "mt-2024-semi"]);

    const multiWl = filterReportOptionsByMode(
      options,
      "multi_company_year",
      null,
      2024,
      watchlistIds,
      true,
    );
    expect(multiWl.map((r) => r.report_id)).toEqual(["mt-2024", "mt-2024-semi"]);
  });

  it("indexes, upserts cells, and summarizes progress accurately", () => {
    const initial = [
      makeCell({ id: "1", row_key: "r1", col_key: "c1", status: "done" }),
      makeCell({ id: "2", row_key: "r1", col_key: "c2", status: "running" }),
      makeCell({ id: "3", row_key: "r2", col_key: "c1", status: "pending" }),
      makeCell({ id: "4", row_key: "r2", col_key: "c2", status: "failed" }),
    ];

    const updated = upsertMatrixCell(
      initial,
      makeCell({ id: "2", row_key: "r1", col_key: "c2", status: "empty" }),
    );
    expect(updated).toHaveLength(4);
    const idx = buildCellIndex(updated);
    expect(idx.get(getCellKey("r1", "c2"))?.status).toBe("empty");

    const summary = summarizeMatrixRunProgress(updated, 4);
    expect(summary).toEqual({
      total: 4,
      done: 1,
      empty: 1,
      failed: 1,
      running: 0,
      pending: 1,
      completed: 3,
      percent: 75,
    });
  });

  it("sanitizes columns, creates blank unique keys, and formats labels & export filename", () => {
    const cols: MatrixColumn[] = [
      { col_key: "rev", label: " 核心营收 ", question: " 营收增长原因？ ", scope_hint: "auto" },
      { col_key: "rev", label: "毛利率", question: "毛利率变化？", scope_hint: "narrative" },
      { col_key: "empty", label: "   ", question: "无效列", scope_hint: "auto" },
    ];
    const clean = sanitizeMatrixColumns(cols);
    expect(clean.map((c) => c.col_key)).toEqual(["rev", "rev_2"]);
    expect(clean[0].label).toBe("核心营收");

    const blank = createBlankMatrixColumn([
      { col_key: "custom_col_1", label: "A", question: "Q" },
    ]);
    expect(blank.col_key).toBe("custom_col_2");

    expect(getScopeShortLabel("all")).toBe("全文");
    expect(getScopeLongLabel("narrative")).toBe("正文前七节");
    expect(getProviderBadgeLabel("offline_rag")).toBe("离线原文");
    expect(getProviderBadgeLabel("offline_fallback")).toBe("离线降级");
    expect(getCellStatusMeta("done").label).toBe("已完成");

    const run: MatrixRun = {
      id: "mrun-1234567890abcd",
      title: "2024白酒 / 矩阵:对比",
      row_mode: "multi_company_year",
      template_id: null,
      company_id: null,
      fiscal_year: 2024,
      columns: clean,
      rows: [],
      status: "completed",
      total_cells: 2,
      completed_cells: 2,
      created_at: "2026-12-30T00:00:00Z",
      updated_at: "2026-12-30T00:00:00Z",
    };
    expect(buildDefaultMatrixExportFilename(run)).toBe("2024白酒___矩阵_对比_mrun-1234567.xlsx");
  });
});
