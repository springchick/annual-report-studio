import type { BBox, Citation, ReportRecord } from "./types";

export interface ParsedCitationToken {
  raw: string;
  label: string;
  fiscalYear: number | null;
  reportTypeHint: "annual" | "semi_annual" | "q1" | "q3" | null;
  page: number;
}

export interface TextOrCitationSegment {
  kind: "text" | "citation";
  text: string;
  token?: ParsedCitationToken;
}

// Matches:
// [2025年报 P21], [2024年年度报告 P8], [2025半年报 P12], [2025一季报 P5], [2025三季报 P9], [P21]
// Also supports full-width brackets 【2025年报 P21】 or multiple comma-separated inside one bracket? Keep crisp single-ref match.
const CITATION_REGEX =
  /[\[【](?:(20\d{2})\s*年?\s*(年度报告|年报|半年度报告|半年报|中报|第一季度报告|一季报|第三季度报告|三季报)?\s*)?[Pp]\.?\s*(\d{1,4})\s*页?[\]】]/g;

function normalizeReportTypeHint(
  rawType?: string,
): "annual" | "semi_annual" | "q1" | "q3" | null {
  if (!rawType) return null;
  if (rawType.includes("半年度") || rawType.includes("半年报") || rawType.includes("中报")) {
    return "semi_annual";
  }
  if (rawType.includes("第一季度") || rawType.includes("一季报")) {
    return "q1";
  }
  if (rawType.includes("第三季度") || rawType.includes("三季报")) {
    return "q3";
  }
  if (rawType.includes("年度") || rawType.includes("年报")) {
    return "annual";
  }
  return null;
}

export function parseCitationTokens(text: string): TextOrCitationSegment[] {
  const segments: TextOrCitationSegment[] = [];
  let lastIndex = 0;
  CITATION_REGEX.lastIndex = 0;

  let match: RegExpExecArray | null;
  while ((match = CITATION_REGEX.exec(text)) !== null) {
    const start = match.index;
    const raw = match[0];
    if (start > lastIndex) {
      segments.push({ kind: "text", text: text.slice(lastIndex, start) });
    }
    const yearStr = match[1];
    const typeStr = match[2];
    const pageStr = match[3];
    const page = Number.parseInt(pageStr, 10);
    if (!Number.isFinite(page) || page <= 0) {
      segments.push({ kind: "text", text: raw });
    } else {
      const fiscalYear = yearStr ? Number.parseInt(yearStr, 10) : null;
      const reportTypeHint = normalizeReportTypeHint(typeStr);
      const shortType =
        reportTypeHint === "semi_annual"
          ? "半年报"
          : reportTypeHint === "q1"
            ? "一季报"
            : reportTypeHint === "q3"
              ? "三季报"
              : "年报";
      const label = fiscalYear ? `${fiscalYear}${shortType} P${page}` : `P${page}`;
      segments.push({
        kind: "citation",
        text: raw,
        token: {
          raw,
          label,
          fiscalYear,
          reportTypeHint,
          page,
        },
      });
    }
    lastIndex = start + raw.length;
  }

  if (lastIndex < text.length) {
    segments.push({ kind: "text", text: text.slice(lastIndex) });
  }
  return segments;
}

export interface ResolvedCitationTarget {
  reportId: string;
  page: number;
  bbox: BBox | null;
  label: string;
}

export function resolveCitationTarget(
  token: ParsedCitationToken,
  citations: Citation[],
  reports: ReportRecord[],
  activeReportId: string | null,
): ResolvedCitationTarget | null {
  // 1. Exact match in returned citations (same fiscal_year + page)
  if (token.fiscalYear !== null) {
    const exact = citations.find(
      (c) => c.fiscal_year === token.fiscalYear && c.page_number === token.page,
    );
    if (exact) {
      return {
        reportId: exact.report_id,
        page: exact.page_number,
        bbox: exact.bbox,
        label: token.label,
      };
    }
  }

  // 2. Same page in returned citations
  const pageHit = citations.find((c) => c.page_number === token.page);
  if (pageHit && (token.fiscalYear === null || pageHit.fiscal_year === token.fiscalYear)) {
    return {
      reportId: pageHit.report_id,
      page: pageHit.page_number,
      bbox: pageHit.bbox,
      label: token.label,
    };
  }

  // 3. Match against company's local downloaded reports
  if (token.fiscalYear !== null) {
    const byYearAndType = reports.find(
      (r) =>
        r.fiscal_year === token.fiscalYear &&
        (!token.reportTypeHint || r.report_type === token.reportTypeHint),
    );
    if (byYearAndType) {
      return {
        reportId: byYearAndType.id,
        page: token.page,
        bbox: null,
        label: token.label,
      };
    }
    const byYearOnly = reports.find((r) => r.fiscal_year === token.fiscalYear);
    if (byYearOnly) {
      return {
        reportId: byYearOnly.id,
        page: token.page,
        bbox: null,
        label: token.label,
      };
    }
  }

  // 4. Fallback to active report or first available report
  const fallbackId = activeReportId ?? reports[0]?.id ?? citations[0]?.report_id ?? null;
  if (!fallbackId) return null;
  return {
    reportId: fallbackId,
    page: token.page,
    bbox: pageHit?.bbox ?? null,
    label: token.label,
  };
}
