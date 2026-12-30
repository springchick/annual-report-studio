import type { ExtractionStage, FinancialMetric } from "./types";

export type MetricNormalizedStatus = "human_verified" | "warning_reconcile" | "auto_passed";

export type MetricFilterMode = "all" | MetricNormalizedStatus;

export function normalizeMetricStatus(m: Pick<FinancialMetric, "human_verified" | "check_status">): MetricNormalizedStatus {
  if (m.human_verified || m.check_status === "human_verified") {
    return "human_verified";
  }
  if (m.check_status === "warning_reconcile" || m.check_status === "warning") {
    return "warning_reconcile";
  }
  return "auto_passed";
}

export function isRestatedMetric(m: Pick<FinancialMetric, "fiscal_year" | "report_year">): boolean {
  return m.report_year > m.fiscal_year;
}

export function filterMetricsByStatus(
  metrics: FinancialMetric[],
  filter: MetricFilterMode,
): FinancialMetric[] {
  if (filter === "all") return metrics;
  return metrics.filter((m) => normalizeMetricStatus(m) === filter);
}

export function summarizeMetricStatuses(metrics: FinancialMetric[]): {
  total: number;
  verified: number;
  warning: number;
  passed: number;
} {
  let verified = 0;
  let warning = 0;
  let passed = 0;
  for (const m of metrics) {
    const st = normalizeMetricStatus(m);
    if (st === "human_verified") verified += 1;
    else if (st === "warning_reconcile") warning += 1;
    else passed += 1;
  }
  return { total: metrics.length, verified, warning, passed };
}

export const EXTRACTION_STEPS: ReadonlyArray<{
  id: Exclude<ExtractionStage, "queued" | "failed">;
  label: string;
}> = [
  { id: "locating_pages", label: "定位页码" },
  { id: "l2_extracting", label: "L2 抽取" },
  { id: "reconciling", label: "勾稽校验" },
  { id: "l3_vision", label: "L3 视觉兜底" },
  { id: "completed", label: "完成" },
];

export function stageStepIndex(stage: ExtractionStage): number {
  switch (stage) {
    case "queued":
    case "locating_pages":
      return 0;
    case "l2_extracting":
      return 1;
    case "reconciling":
      return 2;
    case "l3_vision":
      return 3;
    case "completed":
    case "failed":
      return 4;
  }
}

export const UNIT_SCALE_OPTIONS = [
  "元",
  "千元",
  "万元",
  "百万元",
  "亿元",
  "HKD",
  "千港元",
  "百万港元",
  "USD",
  "千美元",
  "百万美元",
  "十亿美元",
  "%",
  "元/股",
  "倍",
] as const;
