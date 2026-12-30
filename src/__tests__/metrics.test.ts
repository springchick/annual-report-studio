import { describe, expect, it } from "vitest";
import {
  filterMetricsByStatus,
  isRestatedMetric,
  normalizeMetricStatus,
  stageStepIndex,
  summarizeMetricStatuses,
} from "../lib/metrics-utils";
import type { FinancialMetric } from "../lib/types";

function makeMetric(overrides: Partial<FinancialMetric> = {}): FinancialMetric {
  return {
    id: "m1",
    company_id: "A_SH:600519",
    metric_key: "revenue",
    metric_label: "营业收入",
    fiscal_year: 2023,
    report_year: 2023,
    accounting_standard: "CAS",
    currency: "CNY",
    unit_scale: "亿元",
    value_num: 1500,
    value_text: "1500.00",
    source_report_id: "r1",
    source_page: 12,
    source_bbox: { x: 0.1, y: 0.2, w: 0.8, h: 0.08 },
    check_status: "auto_passed",
    check_note: null,
    human_verified: false,
    updated_at: "2026-12-30T00:00:00Z",
    ...overrides,
  };
}

describe("metrics review helpers", () => {
  it("normalizes locked, warning, and auto_passed statuses", () => {
    expect(
      normalizeMetricStatus(makeMetric({ human_verified: true, check_status: "warning_reconcile" })),
    ).toBe("human_verified");
    expect(normalizeMetricStatus(makeMetric({ check_status: "warning_reconcile" }))).toBe(
      "warning_reconcile",
    );
    expect(normalizeMetricStatus(makeMetric({ check_status: "warning" }))).toBe(
      "warning_reconcile",
    );
    expect(normalizeMetricStatus(makeMetric({ check_status: "auto_passed" }))).toBe("auto_passed");
  });

  it("detects restated filings accurately", () => {
    expect(isRestatedMetric(makeMetric({ fiscal_year: 2023, report_year: 2024 }))).toBe(true);
    expect(isRestatedMetric(makeMetric({ fiscal_year: 2024, report_year: 2024 }))).toBe(false);
  });

  it("filters and summarizes metric statuses", () => {
    const rows = [
      makeMetric({ id: "1", check_status: "auto_passed" }),
      makeMetric({ id: "2", check_status: "warning_reconcile" }),
      makeMetric({ id: "3", human_verified: true, check_status: "human_verified" }),
    ];
    expect(summarizeMetricStatuses(rows)).toEqual({
      total: 3,
      verified: 1,
      warning: 1,
      passed: 1,
    });
    expect(filterMetricsByStatus(rows, "warning_reconcile").map((r) => r.id)).toEqual(["2"]);
    expect(filterMetricsByStatus(rows, "human_verified").map((r) => r.id)).toEqual(["3"]);
    expect(filterMetricsByStatus(rows, "auto_passed").map((r) => r.id)).toEqual(["1"]);
  });

  it("maps extraction pipeline stages to step indices", () => {
    expect(stageStepIndex("queued")).toBe(0);
    expect(stageStepIndex("locating_pages")).toBe(0);
    expect(stageStepIndex("l2_extracting")).toBe(1);
    expect(stageStepIndex("reconciling")).toBe(2);
    expect(stageStepIndex("l3_vision")).toBe(3);
    expect(stageStepIndex("completed")).toBe(4);
  });
});
