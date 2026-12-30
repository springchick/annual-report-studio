import type {
  MatrixCell,
  MatrixCellStatus,
  MatrixColumn,
  MatrixReportOption,
  MatrixRowMode,
  MatrixRun,
  MatrixScopeHint,
  SearchScope,
} from "./types";

export const MATRIX_SCOPE_OPTIONS: {
  id: MatrixScopeHint;
  label: string;
  shortLabel: string;
  hint: string;
}[] = [
  {
    id: "auto",
    label: "自动判断",
    shortLabel: "自动",
    hint: "附注/商誉/前五大客户等自动钻取全文，其余优先正文前七节",
  },
  {
    id: "narrative",
    label: "正文前七节",
    shortLabel: "正文",
    hint: "聚焦主要指标、MD&A、分红、风险与治理，避开附注噪音",
  },
  {
    id: "all",
    label: "全文含附注",
    shortLabel: "全文",
    hint: "检索整份年报包含财务报表与明细附注",
  },
  {
    id: "core_chapters",
    label: "核心章节 (2-3节)",
    shortLabel: "核心",
    hint: "仅检索主要财务指标与管理层讨论与分析",
  },
  {
    id: "financial_report",
    label: "财务报告与附注",
    shortLabel: "附注",
    hint: "定向检索财务报表及附注章节",
  },
];

const FOOTNOTE_KEYWORDS = [
  "附注",
  "商誉",
  "账龄",
  "关联交易",
  "关联方",
  "前五大客户",
  "前五名客户",
  "客户集中度",
  "前五大供应商",
  "供应商集中度",
  "在建工程",
  "资产减值",
  "信用减值",
  "坏账准备",
  "负债明细",
  "有息负债",
  "会计政策",
  "会计估计",
  "现金流明细",
  "存货跌价",
  "借款",
  "受限资产",
  "对外担保",
  "未决诉讼",
  "或有事项",
  "股权质押",
  "递延所得税",
];

/** Mirrors backend `choose_scope_for_question` so the UI previews the effective search scope. */
export function inferMatrixScopePreview(
  question: string,
  scopeHint?: MatrixScopeHint | string | null,
): SearchScope {
  const normalized = (scopeHint ?? "").trim().toLowerCase();
  if (normalized === "narrative") return "narrative";
  if (normalized === "all") return "all";
  if (normalized === "core_chapters") return "core_chapters";
  if (normalized === "financial_report") return "financial_report";

  for (const kw of FOOTNOTE_KEYWORDS) {
    if (question.includes(kw)) {
      return "all";
    }
  }
  return "narrative";
}

export function getScopeShortLabel(scope: string | null | undefined): string {
  switch (scope) {
    case "all":
      return "全文";
    case "core_chapters":
      return "核心";
    case "financial_report":
      return "附注";
    case "auto":
      return "自动";
    default:
      return "正文";
  }
}

export function getScopeLongLabel(scope: string | null | undefined): string {
  switch (scope) {
    case "all":
      return "全文含附注";
    case "core_chapters":
      return "核心章节 (2-3节)";
    case "financial_report":
      return "财务报告与附注";
    case "auto":
      return "自动判断";
    default:
      return "正文前七节";
  }
}

export function extractAvailableFiscalYears(options: MatrixReportOption[]): number[] {
  const years = new Set<number>();
  for (const opt of options) {
    if (Number.isFinite(opt.fiscal_year)) {
      years.add(opt.fiscal_year);
    }
  }
  return Array.from(years).sort((a, b) => b - a);
}

export function extractReportCompanies(
  options: MatrixReportOption[],
): { company_id: string; company_code: string; company_name: string; report_count: number }[] {
  const map = new Map<
    string,
    { company_id: string; company_code: string; company_name: string; report_count: number }
  >();
  for (const opt of options) {
    const existing = map.get(opt.company_id);
    if (existing) {
      existing.report_count += 1;
    } else {
      map.set(opt.company_id, {
        company_id: opt.company_id,
        company_code: opt.company_code,
        company_name: opt.company_name,
        report_count: 1,
      });
    }
  }
  return Array.from(map.values()).sort((a, b) => a.company_code.localeCompare(b.company_code));
}

const REPORT_TYPE_ORDER: Record<string, number> = {
  annual: 0,
  semi_annual: 1,
  q3: 2,
  q1: 3,
};

export function filterReportOptionsByMode(
  options: MatrixReportOption[],
  mode: MatrixRowMode,
  companyId: string | null,
  fiscalYear: number | null,
  watchlistCompanyIds?: Set<string>,
  watchlistOnly = false,
): MatrixReportOption[] {
  if (mode === "single_company_years") {
    if (!companyId) return [];
    return options
      .filter((o) => o.company_id === companyId)
      .sort((a, b) => {
        if (b.fiscal_year !== a.fiscal_year) return b.fiscal_year - a.fiscal_year;
        return (REPORT_TYPE_ORDER[a.report_type] ?? 9) - (REPORT_TYPE_ORDER[b.report_type] ?? 9);
      });
  }

  // multi_company_year
  return options
    .filter((o) => {
      if (fiscalYear !== null && o.fiscal_year !== fiscalYear) return false;
      if (watchlistOnly && watchlistCompanyIds && !watchlistCompanyIds.has(o.company_id)) {
        return false;
      }
      return true;
    })
    .sort((a, b) => {
      const aAnnual = a.report_type === "annual" ? 0 : 1;
      const bAnnual = b.report_type === "annual" ? 0 : 1;
      if (aAnnual !== bAnnual) return aAnnual - bAnnual;
      const aWl = watchlistCompanyIds?.has(a.company_id) ? 0 : 1;
      const bWl = watchlistCompanyIds?.has(b.company_id) ? 0 : 1;
      if (aWl !== bWl) return aWl - bWl;
      return a.company_code.localeCompare(b.company_code);
    });
}

export function getCellKey(rowKey: string, colKey: string): string {
  return `${rowKey}::${colKey}`;
}

export function buildCellIndex(cells: MatrixCell[]): Map<string, MatrixCell> {
  const map = new Map<string, MatrixCell>();
  for (const cell of cells) {
    map.set(getCellKey(cell.row_key, cell.col_key), cell);
  }
  return map;
}

export function upsertMatrixCell(cells: MatrixCell[], incoming: MatrixCell): MatrixCell[] {
  const idx = cells.findIndex(
    (c) => c.row_key === incoming.row_key && c.col_key === incoming.col_key,
  );
  if (idx === -1) {
    return [...cells, incoming];
  }
  const next = cells.slice();
  next[idx] = incoming;
  return next;
}

export interface MatrixProgressSummary {
  total: number;
  done: number;
  empty: number;
  failed: number;
  running: number;
  pending: number;
  completed: number;
  percent: number;
}

export function summarizeMatrixRunProgress(
  cells: MatrixCell[],
  totalCells?: number,
): MatrixProgressSummary {
  let done = 0;
  let empty = 0;
  let failed = 0;
  let running = 0;
  let pending = 0;
  for (const c of cells) {
    if (c.status === "done") done += 1;
    else if (c.status === "empty") empty += 1;
    else if (c.status === "failed") failed += 1;
    else if (c.status === "running") running += 1;
    else pending += 1;
  }
  const total = Math.max(totalCells ?? cells.length, cells.length);
  const completed = done + empty + failed;
  const percent = total > 0 ? Math.min(100, Math.round((completed / total) * 100)) : 0;
  return { total, done, empty, failed, running, pending, completed, percent };
}

export function getCellStatusMeta(status: MatrixCellStatus | string): {
  label: string;
  badgeClass: string;
} {
  switch (status) {
    case "done":
      return {
        label: "已完成",
        badgeClass:
          "border-[var(--status-safe)]/35 bg-[var(--status-safe-soft)] text-[var(--status-safe)]",
      };
    case "running":
      return {
        label: "抽取中",
        badgeClass:
          "border-[var(--status-asset)]/40 bg-[var(--status-asset-soft)] text-[var(--status-asset)]",
      };
    case "empty":
      return {
        label: "无匹配",
        badgeClass:
          "border-[var(--border-strong)] bg-[var(--bg-surface-2)] text-[var(--fg-muted)]",
      };
    case "failed":
      return {
        label: "失败",
        badgeClass:
          "border-[var(--status-danger)]/40 bg-[var(--status-danger-soft)] text-[var(--status-danger)]",
      };
    default:
      return {
        label: "排队中",
        badgeClass:
          "border-[var(--border-subtle)] bg-[var(--bg-canvas)] text-[var(--fg-muted)]",
      };
  }
}

export function getProviderBadgeLabel(provider: string | null | undefined): string {
  if (!provider) return "--";
  if (provider === "offline_rag") return "离线原文";
  if (provider === "offline_fallback") return "离线降级";
  if (provider.startsWith("deepseek")) return "DeepSeek";
  if (provider.startsWith("gemini")) return "Gemini";
  if (provider.startsWith("openai")) return "OpenAI 兼容";
  return provider;
}

export function createBlankMatrixColumn(existingCols: MatrixColumn[]): MatrixColumn {
  const existingKeys = new Set(existingCols.map((c) => c.col_key));
  let idx = existingCols.length + 1;
  while (existingKeys.has(`custom_col_${idx}`)) {
    idx += 1;
  }
  return {
    col_key: `custom_col_${idx}`,
    label: `自定义维度 ${idx}`,
    question: "",
    scope_hint: "auto",
  };
}

export function sanitizeMatrixColumns(columns: MatrixColumn[]): MatrixColumn[] {
  const seen = new Set<string>();
  const out: MatrixColumn[] = [];
  for (let i = 0; i < columns.length; i += 1) {
    const col = columns[i];
    const label = col.label.trim();
    const question = col.question.trim();
    if (!label || !question) continue;
    const base = col.col_key.trim() || `col_${i + 1}`;
    let key = base;
    let suffix = 2;
    while (seen.has(key)) {
      key = `${base}_${suffix}`;
      suffix += 1;
    }
    seen.add(key);
    out.push({
      col_key: key,
      label,
      question,
      scope_hint: col.scope_hint ?? "auto",
    });
  }
  return out;
}

export function buildDefaultMatrixExportFilename(run: MatrixRun): string {
  const safeTitle = run.title
    .replace(/[\\/:*?"<>|]/g, "_")
    .replace(/\s+/g, "_")
    .slice(0, 48);
  return `${safeTitle || "年报矩阵研究"}_${run.id.slice(0, 12)}.xlsx`;
}
