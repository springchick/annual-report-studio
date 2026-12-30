import { formatMoneyUnit, formatNum } from "./format";
import type {
  ParagraphChangeType,
  ParagraphDiffItem,
  PromiseAuditRecord,
  ReportRecord,
  SectionDiffGroup,
} from "./types";

/**
 * Pick the default pair of adjacent annual reports for comparison:
 * `baseId` = older fiscal year (previous year), `targetId` = newer fiscal year (next year).
 * Prefers parsed reports (`chunk_count > 0`) and `report_type === "annual"`.
 */
export function pickDefaultReportPair(reports: ReportRecord[]): {
  baseId: string | null;
  targetId: string | null;
} {
  if (reports.length < 2) {
    return { baseId: null, targetId: null };
  }

  const parsed = reports.filter((r) => r.chunk_count > 0);
  const pool = parsed.length >= 2 ? parsed : reports;
  const annuals = pool.filter((r) => (r.report_type || "annual") === "annual");
  const candidates = annuals.length >= 2 ? annuals : pool;

  const sorted = [...candidates].sort((a, b) => {
    if (b.fiscal_year !== a.fiscal_year) return b.fiscal_year - a.fiscal_year;
    if (a.is_revised !== b.is_revised) return a.is_revised ? -1 : 1;
    return b.created_at.localeCompare(a.created_at);
  });

  // Deduplicate by fiscal year keeping preferred revision first
  const uniqueByYear: ReportRecord[] = [];
  const seenYears = new Set<number>();
  for (const r of sorted) {
    if (!seenYears.has(r.fiscal_year)) {
      seenYears.add(r.fiscal_year);
      uniqueByYear.push(r);
    }
  }

  if (uniqueByYear.length >= 2) {
    return {
      targetId: uniqueByYear[0].id,
      baseId: uniqueByYear[1].id,
    };
  }
  return {
    targetId: sorted[0].id,
    baseId: sorted[1].id,
  };
}

export function countSectionChanges(section: SectionDiffGroup): number {
  return section.added_count + section.removed_count + section.modified_count;
}

export function filterSectionParagraphs(
  paragraphs: ParagraphDiffItem[],
  opts: { changesOnly: boolean; keyword: string },
): ParagraphDiffItem[] {
  const kw = opts.keyword.trim().toLowerCase();
  return paragraphs.filter((p) => {
    if (opts.changesOnly && p.change_type === "unchanged") {
      return false;
    }
    if (!kw) return true;
    const baseMatch = p.base_text?.toLowerCase().includes(kw) ?? false;
    const targetMatch = p.target_text?.toLowerCase().includes(kw) ?? false;
    return baseMatch || targetMatch;
  });
}

export interface PromiseAuditSummaryCounts {
  total: number;
  fulfilled: number;
  partial: number;
  unfulfilled: number;
  scope_changed: number;
}

export function summarizePromiseAudits(
  items: PromiseAuditRecord[],
): PromiseAuditSummaryCounts {
  const counts: PromiseAuditSummaryCounts = {
    total: items.length,
    fulfilled: 0,
    partial: 0,
    unfulfilled: 0,
    scope_changed: 0,
  };
  for (const item of items) {
    switch (item.status) {
      case "fulfilled":
        counts.fulfilled += 1;
        break;
      case "unfulfilled":
        counts.unfulfilled += 1;
        break;
      case "scope_changed":
        counts.scope_changed += 1;
        break;
      default:
        counts.partial += 1;
        break;
    }
  }
  return counts;
}

export function filterPromiseAudits(
  items: PromiseAuditRecord[],
  statusFilter: string,
  keyword: string,
): PromiseAuditRecord[] {
  const kw = keyword.trim().toLowerCase();
  return items.filter((item) => {
    if (statusFilter !== "all" && item.status !== statusFilter) {
      return false;
    }
    if (!kw) return true;
    const haystack = [
      item.promise_title,
      item.promise_text,
      item.actual_result_text,
      item.verdict_reason,
      item.target_metric_hint ?? "",
    ]
      .join(" ")
      .toLowerCase();
    return haystack.includes(kw);
  });
}

export function changeTypeMeta(changeType: ParagraphChangeType): {
  label: string;
  badgeClass: string;
  borderClass: string;
} {
  switch (changeType) {
    case "added":
      return {
        label: "新增",
        badgeClass:
          "bg-[var(--status-safe-soft)] text-[var(--status-safe)] border-[var(--status-safe)]/30",
        borderClass: "border-l-[var(--status-safe)]",
      };
    case "removed":
      return {
        label: "删减",
        badgeClass:
          "bg-[var(--status-danger-soft)] text-[var(--status-danger)] border-[var(--status-danger)]/30",
        borderClass: "border-l-[var(--status-danger)]",
      };
    case "modified":
      return {
        label: "改写",
        badgeClass:
          "bg-[var(--status-warn-soft)] text-[var(--status-warn)] border-[var(--status-warn)]/30",
        borderClass: "border-l-[var(--status-warn)]",
      };
    default:
      return {
        label: "未变动",
        badgeClass:
          "bg-[var(--bg-surface-2)] text-[var(--fg-muted)] border-[var(--border-subtle)]",
        borderClass: "border-l-[var(--border-subtle)]",
      };
  }
}

export function promiseStatusMeta(status: string): {
  label: string;
  colorClass: string;
  bgClass: string;
} {
  switch (status) {
    case "fulfilled":
      return {
        label: "已兑现",
        colorClass: "text-[var(--status-safe)]",
        bgClass: "bg-[var(--status-safe-soft)] border-[var(--status-safe)]/30",
      };
    case "unfulfilled":
      return {
        label: "未兑现",
        colorClass: "text-[var(--status-danger)]",
        bgClass: "bg-[var(--status-danger-soft)] border-[var(--status-danger)]/30",
      };
    case "scope_changed":
      return {
        label: "口径变更",
        colorClass: "text-[var(--status-credit)]",
        bgClass: "bg-[var(--status-credit-soft)] border-[var(--status-credit)]/30",
      };
    default:
      return {
        label: "部分兑现",
        colorClass: "text-[var(--status-warn)]",
        bgClass: "bg-[var(--status-warn-soft)] border-[var(--status-warn)]/30",
      };
  }
}

export function promiseCategoryMeta(category: string): {
  label: string;
  badgeClass: string;
} {
  switch (category) {
    case "revenue":
      return {
        label: "营收业绩",
        badgeClass:
          "bg-[var(--status-asset-soft)] text-[var(--status-asset)] border-[var(--status-asset)]/25",
      };
    case "production":
      return {
        label: "产销产能",
        badgeClass:
          "bg-[var(--status-safe-soft)] text-[var(--status-safe)] border-[var(--status-safe)]/25",
      };
    case "capex":
      return {
        label: "资本开支",
        badgeClass:
          "bg-[var(--status-warn-soft)] text-[var(--status-warn)] border-[var(--status-warn)]/25",
      };
    case "new_business":
      return {
        label: "新业务战略",
        badgeClass:
          "bg-[var(--status-credit-soft)] text-[var(--status-credit)] border-[var(--status-credit)]/25",
      };
    case "dividend":
      return {
        label: "分红回报",
        badgeClass:
          "bg-[var(--status-safe-soft)] text-[var(--status-safe)] border-[var(--status-safe)]/25",
      };
    default:
      return {
        label: "经营计划",
        badgeClass:
          "bg-[var(--bg-surface-2)] text-[var(--fg-secondary)] border-[var(--border-subtle)]",
      };
  }
}

export function formatMetricSnapshotValue(
  val: number | null | undefined,
  unitScale: string,
): string {
  if (val === null || val === undefined || !Number.isFinite(val)) return "--";
  if (unitScale === "%") return `${val.toFixed(2)}%`;
  if (unitScale === "元") return formatMoneyUnit(val, unitScale);
  return `${formatNum(val, 2)}${unitScale ? ` ${unitScale}` : ""}`;
}

export function formatYoYDelta(yoy: number | null | undefined): string {
  if (yoy === null || yoy === undefined || !Number.isFinite(yoy)) return "--";
  const sign = yoy > 0 ? "+" : "";
  return `${sign}${yoy.toFixed(2)}%`;
}
