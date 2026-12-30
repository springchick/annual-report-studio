import type { CninfoReportCandidate, ReportType } from "./types";

export const REPORT_TYPE_META: {
  id: ReportType;
  label: string;
  shortLabel: string;
  badgeClass: string;
}[] = [
  {
    id: "annual",
    label: "年报",
    shortLabel: "年报",
    badgeClass:
      "border-[var(--status-safe)]/35 bg-[var(--status-safe-soft)] text-[var(--status-safe)]",
  },
  {
    id: "semi_annual",
    label: "半年报",
    shortLabel: "半年",
    badgeClass:
      "border-[var(--status-asset)]/35 bg-[var(--status-asset-soft)] text-[var(--status-asset)]",
  },
  {
    id: "q1",
    label: "一季报",
    shortLabel: "一季",
    badgeClass:
      "border-[var(--status-credit)]/35 bg-[var(--status-credit-soft)] text-[var(--status-credit)]",
  },
  {
    id: "q3",
    label: "三季报",
    shortLabel: "三季",
    badgeClass:
      "border-[var(--status-warn)]/35 bg-[var(--status-warn-soft)] text-[var(--status-warn)]",
  },
];

export function getReportTypeMeta(reportType: string) {
  return (
    REPORT_TYPE_META.find((m) => m.id === reportType) ?? {
      id: "annual" as ReportType,
      label: "年报",
      shortLabel: "年报",
      badgeClass:
        "border-[var(--status-safe)]/35 bg-[var(--status-safe-soft)] text-[var(--status-safe)]",
    }
  );
}

export type YearPresetKey = "3y" | "5y" | "10y" | "all";

export function computePresetYearRange(
  preset: YearPresetKey,
  availableYears: number[],
): { startYear: number | null; endYear: number | null } {
  if (availableYears.length === 0 || preset === "all") {
    return { startYear: null, endYear: null };
  }
  const maxYear = Math.max(...availableYears);
  const span = preset === "3y" ? 3 : preset === "5y" ? 5 : 10;
  return {
    startYear: maxYear - (span - 1),
    endYear: maxYear,
  };
}

export function filterCandidatesByYearRange(
  candidates: CninfoReportCandidate[],
  startYear: number | null,
  endYear: number | null,
): CninfoReportCandidate[] {
  return candidates.filter((c) => {
    if (startYear !== null && c.fiscal_year < startYear) return false;
    if (endYear !== null && c.fiscal_year > endYear) return false;
    return true;
  });
}
