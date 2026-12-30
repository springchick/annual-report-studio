import * as React from "react";
import { toast } from "sonner";
import {
  AlertTriangle,
  ArrowLeftRight,
  BookOpen,
  CheckCircle2,
  ExternalLink,
  FileDiff,
  FileText,
  Filter,
  Loader2,
  PanelRightClose,
  PanelRightOpen,
  RefreshCw,
  Search,
  Settings,
  ShieldCheck,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { BentoCard } from "@/components/shared/BentoCard";
import { PdfBboxViewer } from "@/components/pdf/PdfBboxViewer";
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
} from "@/lib/diff-utils";
import { cn } from "@/lib/format";
import {
  apiComputeReportSectionDiff,
  apiDeletePromiseAudit,
  apiListCompanyReports,
  apiListPromiseAudits,
  apiReadReportPdfBytes,
  apiRunPromiseAudit,
} from "@/lib/tauri";
import type {
  BBox,
  Company,
  DiffToken,
  ParagraphDiffItem,
  PromiseAuditRecord,
  ReportDiffResult,
  ReportRecord,
  SectionDiffGroup,
} from "@/lib/types";

export interface DiffViewProps {
  company: Company | null;
  pdfFilter: "original" | "paper" | "dark";
  onPdfFilterChange: (mode: "original" | "paper" | "dark") => void;
  hasApiKey: boolean;
  onOpenSettings: () => void;
  onJumpToSource: (reportId: string, page: number, bbox: BBox | null, label: string) => void;
}

type DiffTab = "diff" | "promises";
type PromiseStatusFilter = "all" | "fulfilled" | "partial" | "unfulfilled" | "scope_changed";

function renderSideTokens(tokens: DiffToken[], side: "base" | "target") {
  return tokens.map((tok, idx) => {
    if (side === "base") {
      if (tok.op === "insert") return null;
      if (tok.op === "delete") {
        return (
          <span
            key={idx}
            className="rounded bg-[var(--status-danger-soft)] px-0.5 text-[var(--status-danger)] line-through decoration-[var(--status-danger)]/60"
          >
            {tok.text}
          </span>
        );
      }
      return <React.Fragment key={idx}>{tok.text}</React.Fragment>;
    }
    if (tok.op === "delete") return null;
    if (tok.op === "insert") {
      return (
        <span
          key={idx}
          className="rounded bg-[var(--status-safe-soft)] px-0.5 font-medium text-[var(--status-safe)]"
        >
          {tok.text}
        </span>
      );
    }
    return <React.Fragment key={idx}>{tok.text}</React.Fragment>;
  });
}

function reportOptionLabel(r: ReportRecord): string {
  const typeZh =
    r.report_type === "semi_annual"
      ? "半年报"
      : r.report_type === "q1"
        ? "一季报"
        : r.report_type === "q3"
          ? "三季报"
          : "年报";
  const rev = r.is_revised ? " · 修订版" : "";
  return `${r.fiscal_year}${typeZh}${rev} (${r.page_count}页)`;
}

export function DiffView({
  company,
  pdfFilter,
  onPdfFilterChange,
  hasApiKey,
  onOpenSettings,
  onJumpToSource,
}: DiffViewProps) {
  const [activeTab, setActiveTab] = React.useState<DiffTab>("diff");
  const [reports, setReports] = React.useState<ReportRecord[]>([]);
  const [loadingReports, setLoadingReports] = React.useState(false);

  const [baseReportId, setBaseReportId] = React.useState<string>("");
  const [targetReportId, setTargetReportId] = React.useState<string>("");

  // Tab 1: Red/Green Section Diff state
  const [narrativeOnly, setNarrativeOnly] = React.useState(true);
  const [changesOnly, setChangesOnly] = React.useState(true);
  const [diffKeyword, setDiffKeyword] = React.useState("");
  const [diffResult, setDiffResult] = React.useState<ReportDiffResult | null>(null);
  const [diffLoading, setDiffLoading] = React.useState(false);
  const [diffError, setDiffError] = React.useState<string | null>(null);
  const [activeSectionKey, setActiveSectionKey] = React.useState<string>("");

  // Tab 2: Management Promise Audit state
  const [audits, setAudits] = React.useState<PromiseAuditRecord[]>([]);
  const [auditLoading, setAuditLoading] = React.useState(false);
  const [auditRunning, setAuditRunning] = React.useState(false);
  const [auditWarning, setAuditWarning] = React.useState<string | null>(null);
  const [auditProvider, setAuditProvider] = React.useState<string | null>(null);
  const [statusFilter, setStatusFilter] = React.useState<PromiseStatusFilter>("all");
  const [auditKeyword, setAuditKeyword] = React.useState("");

  // Right-hand PDF split drawer with dual-report byte cache
  const [pdfOpen, setPdfOpen] = React.useState(false);
  const [pdfReportId, setPdfReportId] = React.useState<string>("");
  const [pdfBytes, setPdfBytes] = React.useState<Uint8Array | null>(null);
  const [pdfLoading, setPdfLoading] = React.useState(false);
  const [pdfPage, setPdfPage] = React.useState(1);
  const [pdfBbox, setPdfBbox] = React.useState<BBox | null>(null);
  const [pdfLabel, setPdfLabel] = React.useState<string>("");
  const pdfCacheRef = React.useRef<Map<string, Uint8Array>>(new Map());
  const pdfLoadSeqRef = React.useRef(0);

  const baseReport = React.useMemo(
    () => reports.find((r) => r.id === baseReportId) ?? null,
    [reports, baseReportId],
  );
  const targetReport = React.useMemo(
    () => reports.find((r) => r.id === targetReportId) ?? null,
    [reports, targetReportId],
  );

  // Load reports whenever active company changes
  React.useEffect(() => {
    let cancelled = false;
    setDiffResult(null);
    setDiffError(null);
    setAudits([]);
    setAuditWarning(null);
    setAuditProvider(null);
    setPdfOpen(false);
    setPdfBytes(null);
    setPdfReportId("");

    if (!company) {
      setReports([]);
      setBaseReportId("");
      setTargetReportId("");
      return;
    }

    setLoadingReports(true);
    apiListCompanyReports(company.id)
      .then((list) => {
        if (cancelled) return;
        setReports(list);
        const pair = pickDefaultReportPair(list);
        setBaseReportId(pair.baseId ?? "");
        setTargetReportId(pair.targetId ?? "");
      })
      .catch((err) => {
        if (!cancelled) {
          toast.error(`读取年报列表失败：${String(err)}`);
        }
      })
      .finally(() => {
        if (!cancelled) setLoadingReports(false);
      });

    return () => {
      cancelled = true;
    };
  }, [company?.id]);

  // Compute section diff whenever report pair or narrativeOnly changes
  const refreshDiff = React.useCallback(async () => {
    if (!baseReportId || !targetReportId || baseReportId === targetReportId) {
      setDiffResult(null);
      return;
    }
    setDiffLoading(true);
    setDiffError(null);
    try {
      const res = await apiComputeReportSectionDiff(baseReportId, targetReportId, narrativeOnly);
      setDiffResult(res);
      setActiveSectionKey((prev) => {
        if (prev && res.sections.some((s) => s.section_key === prev)) return prev;
        const firstChanged = res.sections.find((s) => countSectionChanges(s) > 0);
        return firstChanged?.section_key ?? res.sections[0]?.section_key ?? "";
      });
    } catch (err) {
      setDiffError(String(err));
      setDiffResult(null);
    } finally {
      setDiffLoading(false);
    }
  }, [baseReportId, targetReportId, narrativeOnly]);

  React.useEffect(() => {
    void refreshDiff();
  }, [refreshDiff]);

  // Load persisted promise audits for the active report pair
  const refreshAudits = React.useCallback(async () => {
    if (!company || !baseReportId || !targetReportId || baseReportId === targetReportId) {
      setAudits([]);
      return;
    }
    setAuditLoading(true);
    try {
      const list = await apiListPromiseAudits(company.id, baseReportId, targetReportId);
      setAudits(list);
      setAuditProvider(list[0]?.provider_used ?? null);
    } catch (err) {
      toast.error(`读取画饼核验记录失败：${String(err)}`);
    } finally {
      setAuditLoading(false);
    }
  }, [company, baseReportId, targetReportId]);

  React.useEffect(() => {
    void refreshAudits();
  }, [refreshAudits]);

  const handleRunPromiseAudit = async () => {
    if (!company || !baseReportId || !targetReportId || baseReportId === targetReportId) {
      toast.warning("请先选择两份不同年份的年报");
      return;
    }
    setAuditRunning(true);
    setAuditWarning(null);
    try {
      const res = await apiRunPromiseAudit(company.id, baseReportId, targetReportId);
      setAudits(res.items);
      setAuditProvider(res.provider_used);
      setAuditWarning(res.warning);
      if (res.warning) {
        toast.info(`画饼核验完成（${res.items.length} 条 · 离线规则模式）`);
      } else {
        toast.success(`画饼核验完成：共核验 ${res.items.length} 条管理层承诺`);
      }
    } catch (err) {
      toast.error(`画饼核验失败：${String(err)}`);
    } finally {
      setAuditRunning(false);
    }
  };

  const handleDeleteAudit = async (auditId: string) => {
    try {
      await apiDeletePromiseAudit(auditId);
      setAudits((prev) => prev.filter((a) => a.id !== auditId));
      toast.success("已删除该条核验记录");
    } catch (err) {
      toast.error(`删除失败：${String(err)}`);
    }
  };

  // Open right-hand PDF drawer with instant cached switching between base & target PDFs
  const openPdfAt = React.useCallback(
    async (reportId: string, page: number, bbox: BBox | null, label: string) => {
      if (!reportId) return;
      const reqSeq = ++pdfLoadSeqRef.current;
      setPdfOpen(true);
      setPdfReportId(reportId);
      setPdfPage(Math.max(1, page));
      setPdfBbox(bbox);
      setPdfLabel(label);

      const cached = pdfCacheRef.current.get(reportId);
      if (cached) {
        setPdfLoading(false);
        setPdfBytes(cached);
        return;
      }

      setPdfLoading(true);
      try {
        const bytes = await apiReadReportPdfBytes(reportId);
        pdfCacheRef.current.set(reportId, bytes);
        if (pdfLoadSeqRef.current === reqSeq) {
          setPdfBytes(bytes);
        }
      } catch (err) {
        if (pdfLoadSeqRef.current === reqSeq) {
          toast.error(`加载 PDF 原件失败：${String(err)}`);
        }
      } finally {
        if (pdfLoadSeqRef.current === reqSeq) {
          setPdfLoading(false);
        }
      }
    },
    [],
  );

  const handleSwapPair = () => {
    if (!baseReportId || !targetReportId) return;
    setBaseReportId(targetReportId);
    setTargetReportId(baseReportId);
  };

  const activeSection: SectionDiffGroup | null = React.useMemo(() => {
    if (!diffResult) return null;
    return (
      diffResult.sections.find((s) => s.section_key === activeSectionKey) ??
      diffResult.sections[0] ??
      null
    );
  }, [diffResult, activeSectionKey]);

  const visibleParagraphs: ParagraphDiffItem[] = React.useMemo(() => {
    if (!activeSection) return [];
    return filterSectionParagraphs(activeSection.paragraphs, {
      changesOnly,
      keyword: diffKeyword,
    });
  }, [activeSection, changesOnly, diffKeyword]);

  const auditCounts = React.useMemo(() => summarizePromiseAudits(audits), [audits]);
  const visibleAudits = React.useMemo(
    () => filterPromiseAudits(audits, statusFilter, auditKeyword),
    [audits, statusFilter, auditKeyword],
  );

  if (!company) {
    return (
      <BentoCard className="p-8 text-center">
        <FileDiff className="mx-auto h-9 w-9 text-[var(--fg-muted)]" />
        <h2 className="mt-3 text-base font-semibold text-[var(--fg-primary)]">
          请先选择一家公司
        </h2>
        <p className="mt-1 text-xs text-[var(--fg-secondary)]">
          在「自选观察池」选择任意上市公司后，即可对比相邻年份年报并执行管理层「画饼核验」。
        </p>
      </BentoCard>
    );
  }

  return (
    <div className="space-y-4">
      {/* Top Control Bar */}
      <BentoCard padding="sm" className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="flex h-9 w-9 items-center justify-center rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] text-[var(--fg-primary)]">
              <FileDiff className="h-4.5 w-4.5" />
            </div>
            <div>
              <div className="flex items-center gap-2">
                <h1 className="text-sm font-semibold text-[var(--fg-primary)]">
                  年报对比与画饼核验
                </h1>
                <span className="rounded-full border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2 py-0.5 font-mono text-[11px] text-[var(--fg-secondary)] tabular-nums">
                  {company.name} · {company.code}
                </span>
              </div>
              <p className="text-[11px] text-[var(--fg-muted)]">
                同章节自动对齐红绿 Diff + 管理层承诺兑现度追踪（点击页码直达双年原页）
              </p>
            </div>
          </div>

          {/* Sub-tabs & PDF Drawer Toggle */}
          <div className="flex flex-wrap items-center gap-2">
            <div className="inline-flex rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] p-0.5">
              <button
                type="button"
                onClick={() => setActiveTab("diff")}
                className={cn(
                  "inline-flex items-center gap-1.5 rounded-[9px] px-3 py-1.5 text-xs font-medium transition-colors",
                  activeTab === "diff"
                    ? "bg-[var(--bg-surface-1)] text-[var(--fg-primary)] shadow-xs"
                    : "text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]",
                )}
              >
                <FileDiff className="h-3.5 w-3.5" />
                同章节红绿 Diff
              </button>
              <button
                type="button"
                onClick={() => setActiveTab("promises")}
                className={cn(
                  "inline-flex items-center gap-1.5 rounded-[9px] px-3 py-1.5 text-xs font-medium transition-colors",
                  activeTab === "promises"
                    ? "bg-[var(--bg-surface-1)] text-[var(--fg-primary)] shadow-xs"
                    : "text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]",
                )}
              >
                <Sparkles className="h-3.5 w-3.5" />
                管理层「画饼核验」
                {audits.length > 0 && (
                  <span className="rounded-full bg-[var(--status-asset-soft)] px-1.5 py-0.2 font-mono text-[10px] text-[var(--status-asset)] tabular-nums">
                    {audits.length}
                  </span>
                )}
              </button>
            </div>

            <button
              type="button"
              onClick={() => {
                if (!pdfOpen && targetReportId) {
                  void openPdfAt(
                    pdfReportId || targetReportId,
                    pdfPage,
                    pdfBbox,
                    pdfLabel || `${targetReport?.fiscal_year ?? ""}年报 P${pdfPage}`,
                  );
                } else {
                  setPdfOpen((v) => !v);
                }
              }}
              disabled={reports.length === 0}
              className={cn(
                "inline-flex items-center gap-1.5 rounded-[var(--radius-control)] border px-3 py-1.5 text-xs font-medium transition-colors disabled:opacity-40",
                pdfOpen
                  ? "border-[var(--status-asset)]/40 bg-[var(--status-asset-soft)] text-[var(--status-asset)]"
                  : "border-[var(--border-subtle)] bg-[var(--bg-surface-2)] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]",
              )}
            >
              {pdfOpen ? (
                <PanelRightClose className="h-3.5 w-3.5" />
              ) : (
                <PanelRightOpen className="h-3.5 w-3.5" />
              )}
              {pdfOpen ? "收起 PDF 原页" : "双年 PDF 对照"}
            </button>
          </div>
        </div>

        {/* Report Pair Selector Row */}
        <div className="flex flex-wrap items-center gap-2 border-t border-[var(--border-subtle)] pt-3">
          <div className="flex flex-1 flex-wrap items-center gap-2">
            <label className="flex items-center gap-1.5 text-xs text-[var(--fg-secondary)]">
              <span className="shrink-0 text-[var(--fg-muted)]">基准年报（前一年）</span>
              <select
                value={baseReportId}
                onChange={(e) => setBaseReportId(e.target.value)}
                disabled={loadingReports || reports.length < 2}
                className="h-8 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2.5 text-xs text-[var(--fg-primary)] outline-none focus:border-[var(--border-glow)]"
              >
                {reports.length === 0 && <option value="">暂无已入库年报</option>}
                {reports.map((r) => (
                  <option key={r.id} value={r.id}>
                    {reportOptionLabel(r)}
                  </option>
                ))}
              </select>
            </label>

            <button
              type="button"
              onClick={handleSwapPair}
              disabled={!baseReportId || !targetReportId}
              title="交换基准与对比年报"
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] text-[var(--fg-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--fg-primary)] disabled:opacity-40"
            >
              <ArrowLeftRight className="h-3.5 w-3.5" />
            </button>

            <label className="flex items-center gap-1.5 text-xs text-[var(--fg-secondary)]">
              <span className="shrink-0 text-[var(--fg-muted)]">对比年报（次年）</span>
              <select
                value={targetReportId}
                onChange={(e) => setTargetReportId(e.target.value)}
                disabled={loadingReports || reports.length < 2}
                className="h-8 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2.5 text-xs text-[var(--fg-primary)] outline-none focus:border-[var(--border-glow)]"
              >
                {reports.length === 0 && <option value="">暂无已入库年报</option>}
                {reports.map((r) => (
                  <option key={r.id} value={r.id}>
                    {reportOptionLabel(r)}
                  </option>
                ))}
              </select>
            </label>
          </div>

          {baseReportId && targetReportId && baseReportId === targetReportId && (
            <span className="text-xs text-[var(--status-warn)]">
              请选择两份不同年份的年报进行对比
            </span>
          )}
        </div>
      </BentoCard>

      {/* Friendly Empty Guidance when < 2 reports */}
      {!loadingReports && reports.length < 2 ? (
        <BentoCard className="p-8 text-center">
          <BookOpen className="mx-auto h-9 w-9 text-[var(--fg-muted)]" />
          <h3 className="mt-3 text-sm font-semibold text-[var(--fg-primary)]">
            {company.name} 当前仅有 {reports.length} 份本地年报
          </h3>
          <p className="mx-auto mt-1.5 max-w-md text-xs leading-relaxed text-[var(--fg-secondary)]">
            同章节红绿 Diff 与管理层「画饼核验」需要至少 2 份不同年份的年报。请前往「年报研读台」一键批量下载巨潮资讯网历年年报或导入本地 PDF。
          </p>
        </BentoCard>
      ) : (
        <div
          className={cn(
            "grid gap-4",
            pdfOpen ? "grid-cols-1 xl:grid-cols-12" : "grid-cols-1",
          )}
        >
          {/* Main Workspace Column */}
          <div className={cn("min-w-0 space-y-4", pdfOpen ? "xl:col-span-7" : "")}>
            {activeTab === "diff" ? (
              <>
                {/* Diff Stats & Filter Bar */}
                <BentoCard padding="sm" className="space-y-3">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex flex-wrap items-center gap-1.5 text-xs tabular-nums">
                      <span className="inline-flex items-center gap-1 rounded-full border border-[var(--status-safe)]/30 bg-[var(--status-safe-soft)] px-2.5 py-0.5 font-medium text-[var(--status-safe)]">
                        新增 +{diffResult?.total_added ?? 0}
                      </span>
                      <span className="inline-flex items-center gap-1 rounded-full border border-[var(--status-danger)]/30 bg-[var(--status-danger-soft)] px-2.5 py-0.5 font-medium text-[var(--status-danger)]">
                        删减 -{diffResult?.total_removed ?? 0}
                      </span>
                      <span className="inline-flex items-center gap-1 rounded-full border border-[var(--status-warn)]/30 bg-[var(--status-warn-soft)] px-2.5 py-0.5 font-medium text-[var(--status-warn)]">
                        改写 ~{diffResult?.total_modified ?? 0}
                      </span>
                      <span className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2.5 py-0.5 text-[var(--fg-muted)]">
                        未变动 {diffResult?.total_unchanged ?? 0}
                      </span>
                    </div>

                    <div className="flex flex-wrap items-center gap-3 text-xs">
                      <label className="inline-flex cursor-pointer items-center gap-1.5 text-[var(--fg-secondary)] select-none">
                        <input
                          type="checkbox"
                          checked={changesOnly}
                          onChange={(e) => setChangesOnly(e.target.checked)}
                          className="h-3.5 w-3.5 rounded accent-[var(--status-safe)]"
                        />
                        仅看变动段落
                      </label>
                      <label className="inline-flex cursor-pointer items-center gap-1.5 text-[var(--fg-secondary)] select-none">
                        <input
                          type="checkbox"
                          checked={narrativeOnly}
                          onChange={(e) => setNarrativeOnly(e.target.checked)}
                          className="h-3.5 w-3.5 rounded accent-[var(--status-asset)]"
                        />
                        仅前七节正文
                      </label>
                      <button
                        type="button"
                        onClick={() => void refreshDiff()}
                        disabled={diffLoading}
                        className="inline-flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2.5 py-1 text-xs text-[var(--fg-secondary)] hover:text-[var(--fg-primary)] disabled:opacity-40"
                      >
                        <RefreshCw className={cn("h-3 w-3", diffLoading && "animate-spin")} />
                        重算
                      </button>
                    </div>
                  </div>

                  {/* Keyword search */}
                  <div className="relative">
                    <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--fg-muted)]" />
                    <input
                      type="text"
                      value={diffKeyword}
                      onChange={(e) => setDiffKeyword(e.target.value)}
                      placeholder="按关键词筛选当前章节对比段落（如：毛利率、海外、风险、产能、研发）..."
                      className="h-8 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] pr-8 pl-8 text-xs text-[var(--fg-primary)] placeholder:text-[var(--fg-muted)] outline-none focus:border-[var(--border-glow)]"
                    />
                    {diffKeyword && (
                      <button
                        type="button"
                        onClick={() => setDiffKeyword("")}
                        className="absolute top-1/2 right-2 -translate-y-1/2 text-[var(--fg-muted)] hover:text-[var(--fg-primary)]"
                      >
                        <X className="h-3.5 w-3.5" />
                      </button>
                    )}
                  </div>
                </BentoCard>

                {/* Error or Loading */}
                {diffError && (
                  <BentoCard padding="sm" className="border-[var(--status-danger)]/40 bg-[var(--status-danger-soft)]">
                    <div className="flex items-center gap-2 text-xs text-[var(--status-danger)]">
                      <AlertTriangle className="h-4 w-4 shrink-0" />
                      <span>对比计算失败：{diffError}</span>
                    </div>
                  </BentoCard>
                )}

                {diffLoading ? (
                  <BentoCard className="flex items-center justify-center gap-2 p-10 text-xs text-[var(--fg-secondary)]">
                    <Loader2 className="h-4 w-4 animate-spin" />
                    正在自动对齐章节与段落红绿 Diff...
                  </BentoCard>
                ) : diffResult && diffResult.sections.length > 0 ? (
                  <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
                    {/* Left Section Directory */}
                    <BentoCard padding="sm" className="lg:col-span-4 xl:col-span-3">
                      <div className="mb-2 flex items-center justify-between text-[11px] font-medium text-[var(--fg-muted)]">
                        <span>对齐章节目录</span>
                        <span className="tabular-nums">{diffResult.sections.length} 章</span>
                      </div>
                      <div className="max-h-[640px] space-y-1 overflow-y-auto pr-1">
                        {diffResult.sections.map((sec) => {
                          const isActive = activeSection?.section_key === sec.section_key;
                          const changes = countSectionChanges(sec);
                          return (
                            <button
                              key={sec.section_key}
                              type="button"
                              onClick={() => setActiveSectionKey(sec.section_key)}
                              className={cn(
                                "w-full rounded-xl border px-2.5 py-2 text-left transition-colors",
                                isActive
                                  ? "border-[var(--border-strong)] bg-[var(--bg-surface-2)] text-[var(--fg-primary)]"
                                  : "border-transparent bg-transparent text-[var(--fg-secondary)] hover:bg-[var(--bg-surface-2)]/60 hover:text-[var(--fg-primary)]",
                              )}
                            >
                              <div className="flex items-start justify-between gap-2">
                                <span className="line-clamp-2 text-xs font-medium leading-snug">
                                  {sec.section_title}
                                </span>
                                <span
                                  className={cn(
                                    "shrink-0 rounded-full px-1.5 py-0.5 font-mono text-[10px] tabular-nums",
                                    changes > 0
                                      ? "bg-[var(--status-warn-soft)] text-[var(--status-warn)]"
                                      : "bg-[var(--bg-surface-2)] text-[var(--fg-muted)]",
                                  )}
                                >
                                  {changes}
                                </span>
                              </div>
                              <div className="mt-1 flex flex-wrap items-center gap-1.5 font-mono text-[10px] text-[var(--fg-muted)] tabular-nums">
                                {sec.added_count > 0 && (
                                  <span className="text-[var(--status-safe)]">+{sec.added_count}</span>
                                )}
                                {sec.removed_count > 0 && (
                                  <span className="text-[var(--status-danger)]">-{sec.removed_count}</span>
                                )}
                                {sec.modified_count > 0 && (
                                  <span className="text-[var(--status-warn)]">~{sec.modified_count}</span>
                                )}
                                {!sec.is_narrative && (
                                  <span className="rounded bg-[var(--bg-surface-2)] px-1 text-[9px]">
                                    财务报告
                                  </span>
                                )}
                              </div>
                            </button>
                          );
                        })}
                      </div>
                    </BentoCard>

                    {/* Right Dual-Column Paragraph Diff Stream */}
                    <div className="min-w-0 space-y-3 lg:col-span-8 xl:col-span-9">
                      {activeSection && (
                        <BentoCard padding="sm" className="flex flex-wrap items-center justify-between gap-2">
                          <div>
                            <h2 className="text-sm font-semibold text-[var(--fg-primary)]">
                              {activeSection.section_title}
                            </h2>
                            <div className="mt-0.5 flex flex-wrap items-center gap-2 text-[11px] text-[var(--fg-muted)] tabular-nums">
                              <span>
                                {diffResult.base_fiscal_year}年：
                                {activeSection.base_section_title ?? "无对应章"}
                                {activeSection.base_pages
                                  ? ` (P${activeSection.base_pages[0]}-P${activeSection.base_pages[1]})`
                                  : ""}
                              </span>
                              <span>→</span>
                              <span>
                                {diffResult.target_fiscal_year}年：
                                {activeSection.target_section_title ?? "无对应章"}
                                {activeSection.target_pages
                                  ? ` (P${activeSection.target_pages[0]}-P${activeSection.target_pages[1]})`
                                  : ""}
                              </span>
                            </div>
                          </div>
                          <span className="font-mono text-[11px] text-[var(--fg-muted)] tabular-nums">
                            展示 {visibleParagraphs.length} / {activeSection.paragraphs.length} 段
                          </span>
                        </BentoCard>
                      )}

                      {visibleParagraphs.length === 0 ? (
                        <BentoCard className="p-8 text-center text-xs text-[var(--fg-muted)]">
                          当前筛选条件下无匹配段落。可取消「仅看变动段落」或清空关键词查看全文。
                        </BentoCard>
                      ) : (
                        <div className="space-y-2.5">
                          {visibleParagraphs.map((item) => {
                            const meta = changeTypeMeta(item.change_type);
                            return (
                              <BentoCard
                                key={item.id}
                                padding="sm"
                                sheen={false}
                                className={cn("border-l-[3px]", meta.borderClass)}
                              >
                                <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
                                  <div className="flex items-center gap-2">
                                    <span
                                      className={cn(
                                        "rounded-full border px-2 py-0.5 text-[10px] font-medium",
                                        meta.badgeClass,
                                      )}
                                    >
                                      {meta.label}
                                    </span>
                                    {item.change_type === "modified" && (
                                      <span className="font-mono text-[10px] text-[var(--fg-muted)] tabular-nums">
                                        相似度 {(item.similarity * 100).toFixed(0)}%
                                      </span>
                                    )}
                                  </div>
                                  <div className="flex items-center gap-1.5">
                                    {item.base_page !== null && (
                                      <button
                                        type="button"
                                        onClick={() =>
                                          void openPdfAt(
                                            diffResult.base_report_id,
                                            item.base_page!,
                                            item.base_bbox,
                                            `${diffResult.base_fiscal_year}年报 P${item.base_page}`,
                                          )
                                        }
                                        className="inline-flex items-center gap-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2 py-0.5 font-mono text-[11px] text-[var(--fg-secondary)] tabular-nums hover:border-[var(--status-danger)]/40 hover:text-[var(--fg-primary)]"
                                      >
                                        <FileText className="h-3 w-3 text-[var(--status-danger)]" />
                                        {diffResult.base_fiscal_year} P{item.base_page}
                                      </button>
                                    )}
                                    {item.target_page !== null && (
                                      <button
                                        type="button"
                                        onClick={() =>
                                          void openPdfAt(
                                            diffResult.target_report_id,
                                            item.target_page!,
                                            item.target_bbox,
                                            `${diffResult.target_fiscal_year}年报 P${item.target_page}`,
                                          )
                                        }
                                        className="inline-flex items-center gap-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2 py-0.5 font-mono text-[11px] text-[var(--fg-secondary)] tabular-nums hover:border-[var(--status-safe)]/40 hover:text-[var(--fg-primary)]"
                                      >
                                        <FileText className="h-3 w-3 text-[var(--status-safe)]" />
                                        {diffResult.target_fiscal_year} P{item.target_page}
                                      </button>
                                    )}
                                  </div>
                                </div>

                                <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                                  {/* Base year side */}
                                  <div
                                    className={cn(
                                      "rounded-xl border border-[var(--border-subtle)] p-2.5 text-xs leading-relaxed",
                                      item.change_type === "removed"
                                        ? "border-[var(--status-danger)]/30 bg-[var(--status-danger-soft)]/50 text-[var(--fg-primary)]"
                                        : "bg-[var(--bg-surface-2)]/50 text-[var(--fg-secondary)]",
                                    )}
                                  >
                                    <div className="mb-1 text-[10px] font-medium text-[var(--fg-muted)]">
                                      {diffResult.base_fiscal_year}年基准原文
                                    </div>
                                    {item.change_type === "modified" && item.inline_tokens.length > 0 ? (
                                      <p className="whitespace-pre-wrap break-words text-[var(--fg-primary)]">
                                        {renderSideTokens(item.inline_tokens, "base")}
                                      </p>
                                    ) : item.base_text ? (
                                      <p className="whitespace-pre-wrap break-words">{item.base_text}</p>
                                    ) : (
                                      <p className="italic text-[var(--fg-muted)]">
                                        基准年报无对应表述
                                      </p>
                                    )}
                                  </div>

                                  {/* Target year side */}
                                  <div
                                    className={cn(
                                      "rounded-xl border border-[var(--border-subtle)] p-2.5 text-xs leading-relaxed",
                                      item.change_type === "added"
                                        ? "border-[var(--status-safe)]/30 bg-[var(--status-safe-soft)]/50 text-[var(--fg-primary)]"
                                        : "bg-[var(--bg-surface-2)]/50 text-[var(--fg-secondary)]",
                                    )}
                                  >
                                    <div className="mb-1 text-[10px] font-medium text-[var(--fg-muted)]">
                                      {diffResult.target_fiscal_year}年对比原文
                                    </div>
                                    {item.change_type === "modified" && item.inline_tokens.length > 0 ? (
                                      <p className="whitespace-pre-wrap break-words text-[var(--fg-primary)]">
                                        {renderSideTokens(item.inline_tokens, "target")}
                                      </p>
                                    ) : item.target_text ? (
                                      <p className="whitespace-pre-wrap break-words">{item.target_text}</p>
                                    ) : (
                                      <p className="italic text-[var(--fg-muted)]">
                                        次年年报已删减该表述
                                      </p>
                                    )}
                                  </div>
                                </div>
                              </BentoCard>
                            );
                          })}
                        </div>
                      )}
                    </div>
                  </div>
                ) : (
                  <BentoCard className="p-8 text-center text-xs text-[var(--fg-muted)]">
                    所选两份年报尚未产生有效文本切片，请确认已完成解析。
                  </BentoCard>
                )}
              </>
            ) : (
              /* Tab 2: Management Promise Audit */
              <>
                <BentoCard padding="sm" className="space-y-3">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex flex-wrap items-center gap-2">
                      <button
                        type="button"
                        onClick={() => void handleRunPromiseAudit()}
                        disabled={auditRunning || !baseReportId || !targetReportId || baseReportId === targetReportId}
                        className="inline-flex items-center gap-1.5 rounded-[var(--radius-control)] border border-[var(--status-asset)]/40 bg-[var(--status-asset-soft)] px-3.5 py-1.5 text-xs font-semibold text-[var(--status-asset)] transition-colors hover:bg-[var(--status-asset)]/20 disabled:opacity-40"
                      >
                        {auditRunning ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        ) : (
                          <Sparkles className="h-3.5 w-3.5" />
                        )}
                        {auditRunning
                          ? "正在核验双年承诺..."
                          : audits.length > 0
                            ? "重新核验"
                            : "开始画饼核验"}
                      </button>

                      {!hasApiKey && (
                        <button
                          type="button"
                          onClick={onOpenSettings}
                          className="inline-flex items-center gap-1 rounded-lg border border-[var(--status-warn)]/35 bg-[var(--status-warn-soft)] px-2.5 py-1 text-[11px] text-[var(--status-warn)] hover:opacity-90"
                        >
                          <Settings className="h-3 w-3" />
                          离线规则可用 · 配置 API Key 开启深度核验
                        </button>
                      )}
                    </div>

                    {auditProvider && (
                      <span className="font-mono text-[11px] text-[var(--fg-muted)]">
                        引擎：{auditProvider === "offline_heuristic" ? "离线确定性规则" : auditProvider}
                      </span>
                    )}
                  </div>

                  {/* Status filter pills + search */}
                  <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--border-subtle)] pt-3">
                    <div className="flex flex-wrap items-center gap-1.5 text-xs tabular-nums">
                      <Filter className="h-3.5 w-3.5 text-[var(--fg-muted)]" />
                      {(
                        [
                          ["all", `全部 (${auditCounts.total})`],
                          ["fulfilled", `已兑现 (${auditCounts.fulfilled})`],
                          ["partial", `部分兑现 (${auditCounts.partial})`],
                          ["unfulfilled", `未兑现 (${auditCounts.unfulfilled})`],
                          ["scope_changed", `口径变更 (${auditCounts.scope_changed})`],
                        ] as const
                      ).map(([key, label]) => (
                        <button
                          key={key}
                          type="button"
                          onClick={() => setStatusFilter(key)}
                          className={cn(
                            "rounded-full border px-2.5 py-0.5 text-[11px] transition-colors",
                            statusFilter === key
                              ? "border-[var(--border-strong)] bg-[var(--bg-surface-elevated)] font-medium text-[var(--fg-primary)]"
                              : "border-[var(--border-subtle)] bg-[var(--bg-surface-2)] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]",
                          )}
                        >
                          {label}
                        </button>
                      ))}
                    </div>

                    <div className="relative w-full sm:w-56">
                      <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--fg-muted)]" />
                      <input
                        type="text"
                        value={auditKeyword}
                        onChange={(e) => setAuditKeyword(e.target.value)}
                        placeholder="搜索承诺或判词..."
                        className="h-7 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] pr-2 pl-8 text-xs text-[var(--fg-primary)] placeholder:text-[var(--fg-muted)] outline-none focus:border-[var(--border-glow)]"
                      />
                    </div>
                  </div>
                </BentoCard>

                {auditWarning && (
                  <BentoCard
                    padding="sm"
                    sheen={false}
                    className="border-[var(--status-warn)]/35 bg-[var(--status-warn-soft)]"
                  >
                    <div className="flex items-start gap-2 text-xs text-[var(--status-warn)]">
                      <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                      <span>{auditWarning}</span>
                    </div>
                  </BentoCard>
                )}

                {auditLoading ? (
                  <BentoCard className="flex items-center justify-center gap-2 p-10 text-xs text-[var(--fg-secondary)]">
                    <Loader2 className="h-4 w-4 animate-spin" />
                    加载已保存核验记录...
                  </BentoCard>
                ) : visibleAudits.length === 0 ? (
                  <BentoCard className="p-8 text-center">
                    <CheckCircle2 className="mx-auto h-9 w-9 text-[var(--fg-muted)]" />
                    <h3 className="mt-3 text-sm font-semibold text-[var(--fg-primary)]">
                      {audits.length === 0 ? "尚未执行管理层「画饼核验」" : "当前筛选条件下无核验记录"}
                    </h3>
                    <p className="mx-auto mt-1 max-w-md text-xs text-[var(--fg-secondary)]">
                      {audits.length === 0
                        ? "点击上方「开始画饼核验」，系统将从基准年报 MD&A 提取经营计划、资本开支与分红承诺，结合次年实际披露及 SQLite 财务指标自动逐条对账。"
                        : "请切换状态筛选或清空搜索关键词。"}
                    </p>
                  </BentoCard>
                ) : (
                  <div className="space-y-3">
                    {visibleAudits.map((rec) => {
                      const st = promiseStatusMeta(rec.status);
                      const cat = promiseCategoryMeta(rec.category);
                      return (
                        <BentoCard key={rec.id} padding="md" className="space-y-3">
                          {/* Card Header */}
                          <div className="flex flex-wrap items-start justify-between gap-2">
                            <div className="flex flex-wrap items-center gap-2">
                              <span
                                className={cn(
                                  "rounded-full border px-2 py-0.5 text-[10px] font-medium",
                                  cat.badgeClass,
                                )}
                              >
                                {cat.label}
                              </span>
                              <h3 className="text-sm font-semibold text-[var(--fg-primary)]">
                                {rec.promise_title}
                              </h3>
                              {rec.target_metric_hint && (
                                <span className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2 py-0.5 font-mono text-[10px] text-[var(--fg-secondary)]">
                                  目标：{rec.target_metric_hint}
                                </span>
                              )}
                            </div>

                            <div className="flex items-center gap-2">
                              <span
                                className={cn(
                                  "rounded-full border px-2.5 py-0.5 text-[11px] font-semibold",
                                  st.bgClass,
                                  st.colorClass,
                                )}
                              >
                                {st.label}
                              </span>
                              <button
                                type="button"
                                onClick={() => void handleDeleteAudit(rec.id)}
                                title="删除此条核验记录"
                                className="inline-flex h-7 w-7 items-center justify-center rounded-lg border border-transparent text-[var(--fg-muted)] hover:border-[var(--status-danger)]/30 hover:bg-[var(--status-danger-soft)] hover:text-[var(--status-danger)]"
                              >
                                <Trash2 className="h-3.5 w-3.5" />
                              </button>
                            </div>
                          </div>

                          {/* Dual-year Promise vs Actual */}
                          <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                            <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-surface-2)]/60 p-3">
                              <div className="mb-1 text-[11px] font-medium text-[var(--fg-muted)]">
                                {rec.base_fiscal_year}年管理层承诺摘录
                              </div>
                              <p className="text-xs leading-relaxed text-[var(--fg-primary)]">
                                {rec.promise_text}
                              </p>
                            </div>

                            <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-surface-2)]/60 p-3">
                              <div className="mb-1 text-[11px] font-medium text-[var(--fg-muted)]">
                                {rec.target_fiscal_year}年实际披露结果
                              </div>
                              <p className="text-xs leading-relaxed text-[var(--fg-primary)]">
                                {rec.actual_result_text || "暂无对应原文披露"}
                              </p>
                            </div>
                          </div>

                          {/* SQLite Financial Metric Snapshots */}
                          {rec.metric_snapshots.length > 0 && (
                            <div className="space-y-1.5">
                              <div className="text-[11px] font-medium text-[var(--fg-muted)]">
                                关联 SQLite 财务指标同比快照
                              </div>
                              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 xl:grid-cols-4">
                                {rec.metric_snapshots.map((snap) => {
                                  const positive = (snap.yoy_pct ?? 0) >= 0;
                                  return (
                                    <div
                                      key={snap.metric_key}
                                      className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-surface-2)]/40 px-2.5 py-2"
                                    >
                                      <div className="flex items-center justify-between gap-1">
                                        <span className="truncate text-[11px] font-medium text-[var(--fg-secondary)]">
                                          {snap.metric_label}
                                        </span>
                                        {snap.human_verified && (
                                          <span
                                            title="已人工核对锁定，受防覆盖保护"
                                            className="inline-flex shrink-0 items-center gap-0.5 rounded bg-[var(--status-safe-soft)] px-1 py-0.2 text-[9px] font-medium text-[var(--status-safe)]"
                                          >
                                            <ShieldCheck className="h-2.5 w-2.5" />
                                            锁定
                                          </span>
                                        )}
                                      </div>
                                      <div className="mt-1 flex items-baseline justify-between gap-1 font-mono text-xs tabular-nums">
                                        <span className="text-[var(--fg-primary)]">
                                          {formatMetricSnapshotValue(snap.target_value, snap.unit_scale)}
                                        </span>
                                        <span
                                          className={cn(
                                            "text-[11px] font-medium",
                                            snap.yoy_pct === null
                                              ? "text-[var(--fg-muted)]"
                                              : positive
                                                ? "text-[var(--status-safe)]"
                                                : "text-[var(--status-danger)]",
                                          )}
                                        >
                                          {formatYoYDelta(snap.yoy_pct)}
                                        </span>
                                      </div>
                                      <div className="mt-0.5 font-mono text-[10px] text-[var(--fg-muted)] tabular-nums">
                                        {rec.base_fiscal_year}年：
                                        {formatMetricSnapshotValue(snap.base_value, snap.unit_scale)}
                                      </div>
                                    </div>
                                  );
                                })}
                              </div>
                            </div>
                          )}

                          {/* Verdict & Dual-Year PDF Jump Buttons */}
                          <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-surface-2)]/40 px-3 py-2">
                            <p className="min-w-0 flex-1 text-xs leading-relaxed text-[var(--fg-secondary)]">
                              <span className="mr-1.5 font-semibold text-[var(--fg-primary)]">
                                核验判词：
                              </span>
                              {rec.verdict_reason || "请点击下方双年原页按钮进行核对。"}
                            </p>

                            <div className="flex flex-wrap items-center gap-2">
                              {rec.base_source_page !== null && (
                                <button
                                  type="button"
                                  onClick={() =>
                                    void openPdfAt(
                                      rec.base_report_id,
                                      rec.base_source_page!,
                                      rec.base_source_bbox,
                                      `${rec.base_fiscal_year}年报 P${rec.base_source_page} · 承诺原文`,
                                    )
                                  }
                                  className="inline-flex items-center gap-1 rounded-lg border border-[var(--border-strong)] bg-[var(--bg-surface-1)] px-2.5 py-1 font-mono text-[11px] font-medium text-[var(--fg-primary)] tabular-nums hover:border-[var(--status-warn)]/50 hover:text-[var(--status-warn)]"
                                >
                                  <FileText className="h-3 w-3" />
                                  查看前一年原页 P{rec.base_source_page}
                                </button>
                              )}
                              {rec.target_source_page !== null && (
                                <button
                                  type="button"
                                  onClick={() =>
                                    void openPdfAt(
                                      rec.target_report_id,
                                      rec.target_source_page!,
                                      rec.target_source_bbox,
                                      `${rec.target_fiscal_year}年报 P${rec.target_source_page} · 实际披露`,
                                    )
                                  }
                                  className="inline-flex items-center gap-1 rounded-lg border border-[var(--border-strong)] bg-[var(--bg-surface-1)] px-2.5 py-1 font-mono text-[11px] font-medium text-[var(--fg-primary)] tabular-nums hover:border-[var(--status-safe)]/50 hover:text-[var(--status-safe)]"
                                >
                                  <FileText className="h-3 w-3" />
                                  查看次年原页 P{rec.target_source_page}
                                </button>
                              )}
                            </div>
                          </div>
                        </BentoCard>
                      );
                    })}
                  </div>
                )}
              </>
            )}
          </div>

          {/* Right-hand Toggleable Dual-Year PDF Bbox Viewer Split Pane */}
          {pdfOpen && (
            <div className="min-w-0 xl:col-span-5">
              <div className="sticky top-4 space-y-2">
                <BentoCard padding="sm" sheen={false} className="space-y-2">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-1.5">
                      {baseReport && (
                        <button
                          type="button"
                          onClick={() =>
                            void openPdfAt(
                              baseReport.id,
                              pdfReportId === baseReport.id ? pdfPage : 1,
                              pdfReportId === baseReport.id ? pdfBbox : null,
                              `${baseReport.fiscal_year}年报`,
                            )
                          }
                          className={cn(
                            "rounded-lg border px-2.5 py-1 font-mono text-[11px] font-medium tabular-nums transition-colors",
                            pdfReportId === baseReport.id
                              ? "border-[var(--status-danger)]/40 bg-[var(--status-danger-soft)] text-[var(--status-danger)]"
                              : "border-[var(--border-subtle)] bg-[var(--bg-surface-2)] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]",
                          )}
                        >
                          {baseReport.fiscal_year}年基准
                        </button>
                      )}
                      {targetReport && (
                        <button
                          type="button"
                          onClick={() =>
                            void openPdfAt(
                              targetReport.id,
                              pdfReportId === targetReport.id ? pdfPage : 1,
                              pdfReportId === targetReport.id ? pdfBbox : null,
                              `${targetReport.fiscal_year}年报`,
                            )
                          }
                          className={cn(
                            "rounded-lg border px-2.5 py-1 font-mono text-[11px] font-medium tabular-nums transition-colors",
                            pdfReportId === targetReport.id
                              ? "border-[var(--status-safe)]/40 bg-[var(--status-safe-soft)] text-[var(--status-safe)]"
                              : "border-[var(--border-subtle)] bg-[var(--bg-surface-2)] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]",
                          )}
                        >
                          {targetReport.fiscal_year}年对比
                        </button>
                      )}
                    </div>

                    <div className="flex items-center gap-1.5">
                      {pdfReportId && (
                        <button
                          type="button"
                          onClick={() =>
                            onJumpToSource(
                              pdfReportId,
                              pdfPage,
                              pdfBbox,
                              pdfLabel || `P${pdfPage}`,
                            )
                          }
                          className="inline-flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2 py-1 text-[11px] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]"
                        >
                          <ExternalLink className="h-3 w-3" />
                          在年报研读台打开
                        </button>
                      )}
                      <button
                        type="button"
                        onClick={() => setPdfOpen(false)}
                        title="收起 PDF 面板"
                        className="inline-flex h-7 w-7 items-center justify-center rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]"
                      >
                        <X className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  </div>

                  {pdfLoading ? (
                    <div className="flex h-[540px] items-center justify-center gap-2 text-xs text-[var(--fg-secondary)]">
                      <Loader2 className="h-4 w-4 animate-spin" />
                      正在读取本地 PDF 原件...
                    </div>
                  ) : (
                    <div className="h-[680px]">
                      <PdfBboxViewer
                        pdfBytes={pdfBytes}
                        pageNumber={pdfPage}
                        onPageChange={setPdfPage}
                        highlightBbox={pdfBbox}
                        highlightLabel={pdfLabel}
                        filterMode={pdfFilter}
                        onFilterModeChange={onPdfFilterChange}
                      />
                    </div>
                  )}
                </BentoCard>
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
