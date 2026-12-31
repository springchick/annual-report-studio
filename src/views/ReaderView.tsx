import * as React from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  BookOpen,
  Bookmark,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  CloudDownload,
  FileUp,
  KeyRound,
  Loader2,
  Search,
  Sparkles,
  Square,
} from "lucide-react";
import { toast } from "sonner";
import { BentoCard } from "@/components/shared/BentoCard";
import { ResizableSplitPane } from "@/components/shared/ResizableSplitPane";
import { PdfBboxViewer } from "@/components/pdf/PdfBboxViewer";
import { cn } from "@/lib/format";
import {
  computePresetYearRange,
  filterCandidatesByYearRange,
  getReportTypeMeta,
  REPORT_TYPE_META,
  type YearPresetKey,
} from "@/lib/report-filters";
import {
  apiCancelBatchReportDownload,
  apiDownloadAndIndexReport,
  apiFetchCninfoReports,
  apiGetReportSections,
  apiHybridSearchReports,
  apiImportLocalPdf,
  apiListCompanyReports,
  apiReadReportPdfBytes,
  apiStartBatchReportDownload,
  isTauri,
  onReportBatchFinished,
  onReportBatchProgress,
  onReportEmbeddingProgress,
} from "@/lib/tauri";
import type {
  BBox,
  CninfoReportCandidate,
  Company,
  ReportRecord,
  ReportSection,
  ReportType,
  SearchHit,
  SearchScope,
} from "@/lib/types";

interface ReaderViewProps {
  company: Company | null;
  jumpTarget: { reportId: string; page: number; bbox: BBox | null; label?: string } | null;
  onJumpConsumed: () => void;
  pdfFilter: "original" | "paper" | "dark";
  onPdfFilterChange: (mode: "original" | "paper" | "dark") => void;
  hasApiKey: boolean;
  onOpenSettings: () => void;
  onOpenAiResearch: () => void;
  onRefreshWatchlist: () => Promise<void>;
}

export function ReaderView({
  company,
  jumpTarget,
  onJumpConsumed,
  pdfFilter,
  onPdfFilterChange,
  hasApiKey,
  onOpenSettings,
  onOpenAiResearch,
  onRefreshWatchlist,
}: ReaderViewProps) {
  const [reports, setReports] = React.useState<ReportRecord[]>([]);
  const [candidates, setCandidates] = React.useState<CninfoReportCandidate[]>([]);
  const [selectedReportTypes, setSelectedReportTypes] = React.useState<ReportType[]>(["annual"]);
  const [yearPreset, setYearPreset] = React.useState<YearPresetKey>("5y");
  const [startYear, setStartYear] = React.useState<number | null>(null);
  const [endYear, setEndYear] = React.useState<number | null>(null);
  const [selectedCandIds, setSelectedCandIds] = React.useState<Set<string>>(new Set());
  const [batchRunning, setBatchRunning] = React.useState(false);

  const [activeReportId, setActiveReportId] = React.useState<string | null>(null);
  const [sections, setSections] = React.useState<ReportSection[]>([]);
  const [pdfBytes, setPdfBytes] = React.useState<Uint8Array | null>(null);
  const [pageNumber, setPageNumber] = React.useState(1);
  const [highlightBbox, setHighlightBbox] = React.useState<BBox | null>(null);
  const [highlightLabel, setHighlightLabel] = React.useState<string | null>(null);

  const [leftTab, setLeftTab] = React.useState<"reports" | "search">("reports");
  const [searchScope, setSearchScope] = React.useState<SearchScope>("narrative");
  const [fetchingList, setFetchingList] = React.useState(false);
  const [downloadingId, setDownloadingId] = React.useState<string | null>(null);

  const [searchQuery, setSearchQuery] = React.useState("");
  const [searchHits, setSearchHits] = React.useState<SearchHit[]>([]);
  const [searching, setSearching] = React.useState(false);

  const [reportsPanelOpen, setReportsPanelOpen] = React.useState(true);
  const [showAllLocalReports, setShowAllLocalReports] = React.useState(false);
  const [sectionsPanelOpen, setSectionsPanelOpen] = React.useState(true);
  const [candidatesPanelOpen, setCandidatesPanelOpen] = React.useState(true);

  const activeReport = React.useMemo(
    () => reports.find((r) => r.id === activeReportId) ?? null,
    [reports, activeReportId],
  );

  const visibleLocalReports = React.useMemo(() => {
    if (showAllLocalReports || reports.length <= 3) return reports;
    const top = reports.slice(0, 3);
    if (activeReportId && !top.some((r) => r.id === activeReportId)) {
      const active = reports.find((r) => r.id === activeReportId);
      if (active) return [active, ...reports.slice(0, 2)];
    }
    return top;
  }, [reports, showAllLocalReports, activeReportId]);

  const loadReports = React.useCallback(
    async (preferKeepCurrent = true) => {
      if (!company) return;
      const list = await apiListCompanyReports(company.id);
      setReports(list);
      setActiveReportId((prev) => {
        if (preferKeepCurrent && prev && list.some((r) => r.id === prev)) return prev;
        return list.length > 0 ? list[0].id : null;
      });
    },
    [company],
  );

  // Reset company-scoped state immediately when switching active company
  React.useEffect(() => {
    setCandidates([]);
    setSelectedCandIds(new Set());
    setStartYear(null);
    setEndYear(null);
    setYearPreset("5y");
    setSections([]);
    setSearchHits([]);
    setHighlightBbox(null);
    setHighlightLabel(null);
    setPageNumber(1);
    setActiveReportId(null);
    setPdfBytes(null);
    if (company) {
      void loadReports(false);
    }
  }, [company?.id]);

  // Listen to batch download progress to update local report list & candidate badges live
  React.useEffect(() => {
    if (!isTauri() || !company) return;
    let alive = true;
    let unlistenProg: (() => void) | null = null;
    let unlistenDone: (() => void) | null = null;
    let unlistenEmbed: (() => void) | null = null;

    onReportEmbeddingProgress((ev) => {
      if (!alive || ev.company_id !== company.id) return;
      if (ev.stage === "done") {
        void loadReports(true);
      }
    }).then((fn) => {
      unlistenEmbed = fn;
    });

    onReportBatchProgress((ev) => {
      if (!alive || ev.company_id !== company.id) return;
      if (ev.stage === "downloading" || ev.stage === "indexing") {
        setBatchRunning(true);
      } else if ((ev.stage === "done" || ev.stage === "skipped") && ev.local_report_id) {
        const rid = ev.local_report_id;
        setCandidates((prev) =>
          prev.map((c) =>
            c.announcement_id === ev.announcement_id
              ? { ...c, already_downloaded: true, local_report_id: rid }
              : c,
          ),
        );
        setSelectedCandIds((prev) => {
          const next = new Set(prev);
          next.delete(ev.announcement_id);
          return next;
        });
        void loadReports(true);
      }
    }).then((fn) => {
      unlistenProg = fn;
    });

    onReportBatchFinished((summary) => {
      if (!alive || summary.company_id !== company.id) return;
      setBatchRunning(false);
      void loadReports(true);
      void onRefreshWatchlist();
    }).then((fn) => {
      unlistenDone = fn;
    });

    return () => {
      alive = false;
      unlistenProg?.();
      unlistenDone?.();
      unlistenEmbed?.();
    };
  }, [company?.id, loadReports, onRefreshWatchlist]);

  React.useEffect(() => {
    if (!activeReportId) {
      setPdfBytes(null);
      setSections([]);
      return;
    }
    let alive = true;
    apiGetReportSections(activeReportId)
      .then((secs) => {
        if (alive) setSections(secs);
      })
      .catch(() => {});
    if (isTauri()) {
      apiReadReportPdfBytes(activeReportId)
        .then((bytes) => {
          if (alive) setPdfBytes(bytes);
        })
        .catch((e) => toast.error(`加载 PDF 字节流失败：${String(e)}`));
    }
    return () => {
      alive = false;
    };
  }, [activeReportId]);

  React.useEffect(() => {
    if (!jumpTarget) return;
    setActiveReportId(jumpTarget.reportId);
    setPageNumber(jumpTarget.page);
    setHighlightBbox(jumpTarget.bbox);
    setHighlightLabel(jumpTarget.label ?? null);
    onJumpConsumed();
  }, [jumpTarget, onJumpConsumed]);

  const availableYears = React.useMemo(() => {
    const s = new Set<number>();
    for (const c of candidates) s.add(c.fiscal_year);
    return Array.from(s).sort((a, b) => b - a);
  }, [candidates]);

  const filteredCandidates = React.useMemo(
    () => filterCandidatesByYearRange(candidates, startYear, endYear),
    [candidates, startYear, endYear],
  );

  const selectableFilteredIds = React.useMemo(
    () => filteredCandidates.filter((c) => !c.already_downloaded).map((c) => c.announcement_id),
    [filteredCandidates],
  );

  const applyYearPreset = (preset: YearPresetKey, sourceYears?: number[]) => {
    setYearPreset(preset);
    const yrs = sourceYears ?? availableYears;
    const range = computePresetYearRange(preset, yrs);
    setStartYear(range.startYear);
    setEndYear(range.endYear);
  };

  const toggleReportType = (rt: ReportType) => {
    setSelectedReportTypes((prev) => {
      if (prev.includes(rt)) {
        if (prev.length === 1) return prev; // keep at least one selected
        return prev.filter((x) => x !== rt);
      }
      return [...prev, rt];
    });
  };

  const handleFetchCninfo = async () => {
    if (!company) return;
    setFetchingList(true);
    const typeNames = selectedReportTypes
      .map((t) => getReportTypeMeta(t).label)
      .join(" / ");
    const toastId = `fetch-cninfo-${company.id}`;
    toast.loading(`正在拉取 ${company.name}（${company.code}）定期报告…`, {
      id: toastId,
      description: `类型：${typeNames}（自动过滤摘要/英文/业绩预告并优选修订版）`,
      duration: Infinity,
    });
    try {
      const list = await apiFetchCninfoReports(company.id, selectedReportTypes);
      setCandidates(list);
      const yrs = Array.from(new Set(list.map((c) => c.fiscal_year))).sort((a, b) => b - a);
      const range = computePresetYearRange(yearPreset, yrs);
      setStartYear(range.startYear);
      setEndYear(range.endYear);
      const inRange = filterCandidatesByYearRange(list, range.startYear, range.endYear);
      setSelectedCandIds(
        new Set(inRange.filter((c) => !c.already_downloaded).map((c) => c.announcement_id)),
      );
      toast.success(`已获取 ${company.name} ${list.length} 份定期报告`, {
        id: toastId,
        description: `当前范围「${yearPreset === "all" ? "全部" : `近 ${yearPreset.replace("y", "")} 年`}」已默认勾选待入库报告`,
        duration: 4500,
      });
    } catch (e) {
      toast.error(`巨潮拉取失败：${String(e)}`, { id: toastId, duration: 6000 });
    } finally {
      setFetchingList(false);
    }
  };

  const handleDownloadAndIndex = async (cand: CninfoReportCandidate) => {
    if (!company) return;
    setDownloadingId(cand.announcement_id);
    const toastId = `dl-rep-${cand.announcement_id}`;
    toast.loading(`正在下载并建库：${cand.title}`, {
      id: toastId,
      description: "阶段：巨潮下载 PDF → PDFium 坐标解析与噪声清洗 → 本地 ONNX 向量化",
      duration: Infinity,
    });
    try {
      const rec = await apiDownloadAndIndexReport(company.id, cand);
      toast.success(`入库完成：${rec.title}`, {
        id: toastId,
        description: `${rec.page_count} 页 · ${rec.chunk_count} 个清洗后切片`,
        duration: 4500,
      });
      await loadReports(true);
      await onRefreshWatchlist();
      setActiveReportId(rec.id);
      setCandidates((prev) =>
        prev.map((c) =>
          c.announcement_id === cand.announcement_id
            ? { ...c, already_downloaded: true, local_report_id: rec.id }
            : c,
        ),
      );
      setSelectedCandIds((prev) => {
        const next = new Set(prev);
        next.delete(cand.announcement_id);
        return next;
      });
    } catch (e) {
      toast.error(`下载/解析失败：${String(e)}`, { id: toastId, duration: 6000 });
    } finally {
      setDownloadingId(null);
    }
  };

  const handleStartBatch = async () => {
    if (!company) return;
    const queue = filteredCandidates.filter(
      (c) => !c.already_downloaded && selectedCandIds.has(c.announcement_id),
    );
    if (queue.length === 0) {
      toast.warning("请先勾选至少 1 份尚未入库的报告");
      return;
    }
    setBatchRunning(true);
    try {
      await apiStartBatchReportDownload(company.id, queue);
    } catch (e) {
      setBatchRunning(false);
      toast.error(`启动批量队列失败：${String(e)}`);
    }
  };

  const handleImportLocal = async () => {
    if (!company || !isTauri()) return;
    const picked = await open({
      multiple: false,
      filters: [{ name: "PDF 年报", extensions: ["pdf"] }],
    });
    if (!picked || typeof picked !== "string") return;
    const match = picked.match(/(20\d{2})/);
    const guessedYear = match ? Number.parseInt(match[1], 10) : new Date().getFullYear() - 1;
    const toastId = `import-pdf-${Date.now()}`;
    toast.loading("正在导入并离线建库…", {
      id: toastId,
      description: "阶段：PDFium 解析清洗 → 章节识别 → ONNX 向量化",
      duration: Infinity,
    });
    try {
      const rec = await apiImportLocalPdf(company.id, picked, guessedYear);
      toast.success(`已导入并索引：${rec.title}`, {
        id: toastId,
        description: `${rec.page_count} 页 · ${rec.chunk_count} 个切片`,
        duration: 4500,
      });
      await loadReports(true);
      await onRefreshWatchlist();
      setActiveReportId(rec.id);
    } catch (e) {
      toast.error(String(e), { id: toastId, duration: 6000 });
    }
  };

  const handleSearch = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!searchQuery.trim()) return;
    setSearching(true);
    try {
      const hits = await apiHybridSearchReports({
        query: searchQuery,
        companyId: company?.id ?? null,
        reportId: activeReportId,
        scope: searchScope,
        coreChaptersOnly: searchScope === "core_chapters",
        topK: 12,
      });
      setSearchHits(hits);
    } catch (err) {
      toast.error(String(err));
    } finally {
      setSearching(false);
    }
  };

  const jumpToHit = (reportId: string, page: number, bbox: BBox | null, label: string) => {
    setActiveReportId(reportId);
    setPageNumber(page);
    setHighlightBbox(bbox);
    setHighlightLabel(label);
  };

  if (!company) {
    return (
      <BentoCard padding="lg" className="text-center text-sm text-[var(--fg-muted)]">
        请先在「自选与总览」中选择一家公司，再进入年报研读台。
      </BentoCard>
    );
  }

  const checkedInRangeCount = selectableFilteredIds.filter((id) =>
    selectedCandIds.has(id),
  ).length;

  return (
    <div className="flex h-[calc(100vh-5.5rem)] min-h-[420px] flex-col gap-3">
      {/* Compact Company Attribution Header + Optional API Key Banner */}
      <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-[14px] border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-4 py-2 text-xs">
        <div className="flex flex-wrap items-center gap-2">
          <span className="h-2 w-2 rounded-full bg-[var(--status-safe)]" />
          <span className="text-sm font-semibold text-[var(--fg-primary)]">{company.name}</span>
          <span className="font-mono text-[var(--fg-muted)] tabular-nums">{company.code}</span>
          <span className="rounded border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-1.5 py-0.5 text-[10px] text-[var(--fg-secondary)]">
            {company.market}
          </span>
          <span className="text-[var(--fg-muted)]">· 已入库 {reports.length} 份报告</span>
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={onOpenAiResearch}
            className="inline-flex items-center gap-1.5 rounded-full border border-[var(--status-safe)]/45 bg-[var(--status-safe-soft)] px-3 py-1 text-[11px] font-medium text-[var(--status-safe)] hover:opacity-90"
          >
            <Sparkles className="h-3 w-3" />
            <span>去 AI 投研对话 →</span>
          </button>

          {!hasApiKey && (
            <button
              type="button"
              onClick={onOpenSettings}
              className="inline-flex items-center gap-1.5 rounded-full border border-[var(--status-warn)]/45 bg-[var(--status-warn-soft)] px-2.5 py-1 text-[11px] font-medium text-[var(--status-warn)] hover:opacity-90"
            >
              <KeyRound className="h-3 w-3" />
              <span>未配置 API Key · 前往设置</span>
            </button>
          )}
        </div>
      </div>

      {/* Main Side-by-Side Resizable Split Workspace (works in both windowed & fullscreen modes) */}
      <ResizableSplitPane
        defaultLeftPct={42}
        minLeftPct={24}
        maxLeftPct={70}
        storageKey="nbt_reader_split_left_pct_v1"
        ariaLabel="调整左侧报告目录与右侧 PDF 预览窗口占比"
        leftClassName="gap-3"
        left={
          <>
          <BentoCard padding="sm" className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-0.5 text-xs">
              {(
                [
                  { id: "reports", label: "报告与目录" },
                  { id: "search", label: "混合检索" },
                ] as const
              ).map((t) => (
                <button
                  key={t.id}
                  type="button"
                  onClick={() => setLeftTab(t.id)}
                  className={cn(
                    "rounded-md px-2.5 py-1 transition-colors",
                    leftTab === t.id
                      ? "bg-[var(--bg-surface-2)] font-medium text-[var(--fg-primary)]"
                      : "text-[var(--fg-muted)] hover:text-[var(--fg-primary)]",
                  )}
                >
                  {t.label}
                </button>
              ))}
            </div>

            <div
              className="flex items-center gap-0.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-0.5 text-[10.5px]"
              title="控制混合检索与自由问答的章节范围：默认覆盖财务报告之前的前七节正文（指标/MD&A/治理/重要事项/股东/债券），查附注明细时切全本"
            >
              {(
                [
                  { id: "narrative", label: "正文前七节" },
                  { id: "core_chapters", label: "仅前三章" },
                  { id: "all", label: "全本含报表" },
                ] as const
              ).map((opt) => (
                <button
                  key={opt.id}
                  type="button"
                  onClick={() => setSearchScope(opt.id)}
                  className={cn(
                    "rounded-md px-2 py-1 transition-colors",
                    searchScope === opt.id
                      ? "bg-[var(--status-safe-soft)] font-medium text-[var(--status-safe)]"
                      : "text-[var(--fg-muted)] hover:text-[var(--fg-primary)]",
                  )}
                >
                  {opt.label}
                </button>
              ))}
            </div>
          </BentoCard>

          <BentoCard padding="md" className="flex min-h-0 flex-1 flex-col gap-3 overflow-auto">
            {leftTab === "reports" && (
              <>
                {/* Report Type Multi-Select */}
                <div className="space-y-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-canvas)]/70 p-2.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="text-[11px] font-medium text-[var(--fg-secondary)]">
                      勾选报告周期
                    </span>
                    <div className="flex flex-wrap gap-1.5">
                      {REPORT_TYPE_META.map((rt) => {
                        const active = selectedReportTypes.includes(rt.id);
                        return (
                          <button
                            key={rt.id}
                            type="button"
                            onClick={() => toggleReportType(rt.id)}
                            className={cn(
                              "rounded-full border px-2 py-0.5 text-[11px] transition-colors",
                              active
                                ? rt.badgeClass
                                : "border-[var(--border-subtle)] bg-[var(--bg-surface-1)] text-[var(--fg-muted)] hover:text-[var(--fg-primary)]",
                            )}
                          >
                            {rt.label}
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  <div className="flex flex-wrap gap-2">
                    <button
                      type="button"
                      disabled={fetchingList}
                      onClick={handleFetchCninfo}
                      className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--status-safe)]/40 bg-[var(--status-safe-soft)] px-3 text-xs font-medium text-[var(--status-safe)] hover:opacity-90 disabled:opacity-60"
                    >
                      {fetchingList ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <CloudDownload className="h-3.5 w-3.5" />
                      )}
                      <span>
                        {fetchingList
                          ? `正在拉取 ${company.name}…`
                          : `拉取 ${company.name} 定期报告`}
                      </span>
                    </button>
                    <button
                      type="button"
                      onClick={handleImportLocal}
                      className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--border-strong)] bg-[var(--bg-surface-2)] px-3 text-xs font-medium text-[var(--fg-primary)]"
                    >
                      <FileUp className="h-3.5 w-3.5" />
                      <span>导入本地 PDF</span>
                    </button>
                  </div>
                </div>

                {/* Downloaded Reports (Collapsible + Compact Default) */}
                <div className="space-y-1.5">
                  <div className="flex items-center justify-between gap-2">
                    <button
                      type="button"
                      onClick={() => setReportsPanelOpen((v) => !v)}
                      className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--fg-muted)] transition-colors hover:text-[var(--fg-primary)]"
                    >
                      {reportsPanelOpen ? (
                        <ChevronDown className="h-3.5 w-3.5" />
                      ) : (
                        <ChevronRight className="h-3.5 w-3.5" />
                      )}
                      <span>已入库报告（{reports.length}）</span>
                    </button>

                    <div className="flex items-center gap-2">
                      {reportsPanelOpen && reports.length > 3 && (
                        <button
                          type="button"
                          onClick={() => setShowAllLocalReports((v) => !v)}
                          className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2 py-0.5 text-[10px] text-[var(--fg-secondary)] hover:border-[var(--status-safe)] hover:text-[var(--fg-primary)]"
                        >
                          {showAllLocalReports
                            ? "收起为近 3 份"
                            : `展开全部 ${reports.length} 份`}
                        </button>
                      )}
                      <button
                        type="button"
                        onClick={() => setReportsPanelOpen((v) => !v)}
                        className="text-[10px] text-[var(--fg-muted)] hover:text-[var(--fg-primary)]"
                      >
                        {reportsPanelOpen ? "收起" : "展开"}
                      </button>
                    </div>
                  </div>

                  {!reportsPanelOpen ? (
                    activeReport ? (
                      <button
                        type="button"
                        onClick={() => setReportsPanelOpen(true)}
                        className="flex w-full items-center justify-between gap-2 rounded-lg border border-[var(--status-safe)]/40 bg-[var(--status-safe-soft)]/35 px-3 py-1.5 text-left text-[11px] text-[var(--fg-primary)] hover:opacity-90"
                      >
                        <span className="truncate">
                          当前阅读：{activeReport.title}（{activeReport.page_count} 页）
                        </span>
                        <span className="shrink-0 text-[10px] text-[var(--status-safe)]">
                          点击展开切换
                        </span>
                      </button>
                    ) : null
                  ) : reports.length === 0 ? (
                    <p className="rounded-lg border border-dashed border-[var(--border-subtle)] p-3 text-xs text-[var(--fg-muted)]">
                      暂无本地报告，点击上方「拉取 {company.name} 定期报告」或「导入本地 PDF」。
                    </p>
                  ) : (
                    <div
                      className={cn(
                        "space-y-1.5",
                        showAllLocalReports && reports.length > 6 && "max-h-[300px] overflow-auto pr-1",
                      )}
                    >
                      {visibleLocalReports.map((r) => {
                        const rt = getReportTypeMeta(r.report_type);
                        return (
                          <button
                            key={r.id}
                            type="button"
                            onClick={() => {
                              setActiveReportId(r.id);
                              setPageNumber(1);
                              setHighlightBbox(null);
                            }}
                            className={cn(
                              "flex w-full items-center justify-between gap-2 rounded-lg border px-3 py-2 text-left text-xs transition-colors",
                              r.id === activeReportId
                                ? "border-[var(--status-safe)]/50 bg-[var(--status-safe-soft)]/50 text-[var(--fg-primary)]"
                                : "border-[var(--border-subtle)] bg-[var(--bg-surface-2)]/40 text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]",
                            )}
                          >
                            <div className="min-w-0">
                              <div className="flex items-center gap-1.5">
                                <span
                                  className={cn(
                                    "shrink-0 rounded border px-1 py-0 text-[9.5px] font-medium",
                                    rt.badgeClass,
                                  )}
                                >
                                  {rt.shortLabel}
                                </span>
                                <span className="truncate font-medium">{r.title}</span>
                              </div>
                              <div className="mt-0.5 text-[10px] text-[var(--fg-muted)] tabular-nums">
                                {r.page_count} 页 · {r.chunk_count} 切片 ·{" "}
                                {r.parse_status === "indexed"
                                  ? "已向量化"
                                  : r.parse_status === "parsed"
                                    ? "可研读 · 后台向量化中"
                                    : r.parse_status}
                              </div>
                            </div>
                            <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-[var(--status-safe)]" />
                          </button>
                        );
                      })}
                    </div>
                  )}
                </div>

                {/* Sections Outline (Collapsible) */}
                {sections.length > 0 && (
                  <div className="space-y-1.5 border-t border-[var(--border-subtle)] pt-3">
                    <div className="flex items-center justify-between gap-2">
                      <button
                        type="button"
                        onClick={() => setSectionsPanelOpen((v) => !v)}
                        className="inline-flex items-center gap-1.5 text-[11px] font-medium text-[var(--fg-muted)] transition-colors hover:text-[var(--fg-primary)]"
                      >
                        {sectionsPanelOpen ? (
                          <ChevronDown className="h-3.5 w-3.5" />
                        ) : (
                          <ChevronRight className="h-3.5 w-3.5" />
                        )}
                        <BookOpen className="h-3.5 w-3.5" />
                        <span>自动识别章节目录（{sections.length}）</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => setSectionsPanelOpen((v) => !v)}
                        className="text-[10px] text-[var(--fg-muted)] hover:text-[var(--fg-primary)]"
                      >
                        {sectionsPanelOpen ? "收起" : "展开"}
                      </button>
                    </div>
                    {sectionsPanelOpen && (
                      <div className="max-h-[240px] space-y-1 overflow-auto pr-1">
                        {sections.map((s) => (
                          <button
                            key={s.id}
                            type="button"
                            onClick={() => {
                              setPageNumber(s.start_page);
                              setHighlightBbox(null);
                            }}
                            className="flex w-full items-center justify-between rounded-md px-2 py-1.5 text-left text-xs hover:bg-[var(--bg-surface-2)]"
                          >
                            <span className="flex items-center gap-1.5 truncate text-[var(--fg-primary)]">
                              {s.is_core_chapter && (
                                <span className="rounded bg-[var(--status-safe-soft)] px-1 text-[10px] font-medium text-[var(--status-safe)]">
                                  核心
                                </span>
                              )}
                              <span className="truncate">{s.title}</span>
                            </span>
                            <span className="ml-2 shrink-0 font-mono text-[10px] text-[var(--fg-muted)] tabular-nums">
                              P{s.start_page}
                            </span>
                          </button>
                        ))}
                      </div>
                    )}
                  </div>
                )}

                {/* CNINFO Candidates with Year Range & Batch Queue (Collapsible) */}
                {candidates.length > 0 && (
                  <div className="space-y-2.5 border-t border-[var(--border-subtle)] pt-3">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <button
                        type="button"
                        onClick={() => setCandidatesPanelOpen((v) => !v)}
                        className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--fg-muted)] transition-colors hover:text-[var(--fg-primary)]"
                      >
                        {candidatesPanelOpen ? (
                          <ChevronDown className="h-3.5 w-3.5" />
                        ) : (
                          <ChevronRight className="h-3.5 w-3.5" />
                        )}
                        <span>
                          巨潮可下载报告（显示 {filteredCandidates.length}/{candidates.length}）
                        </span>
                      </button>
                      <div className="flex items-center gap-1">
                        {candidatesPanelOpen &&
                          (
                            [
                              { id: "3y", label: "近3年" },
                              { id: "5y", label: "近5年" },
                              { id: "10y", label: "近10年" },
                              { id: "all", label: "全部" },
                            ] as const
                          ).map((p) => (
                            <button
                              key={p.id}
                              type="button"
                              onClick={() => applyYearPreset(p.id)}
                              className={cn(
                                "rounded-md border px-1.5 py-0.5 text-[10px] transition-colors",
                                yearPreset === p.id
                                  ? "border-[var(--status-asset)]/50 bg-[var(--status-asset-soft)] font-medium text-[var(--status-asset)]"
                                  : "border-[var(--border-subtle)] bg-[var(--bg-canvas)] text-[var(--fg-muted)] hover:text-[var(--fg-primary)]",
                              )}
                            >
                              {p.label}
                            </button>
                          ))}
                        <button
                          type="button"
                          onClick={() => setCandidatesPanelOpen((v) => !v)}
                          className="ml-1 text-[10px] text-[var(--fg-muted)] hover:text-[var(--fg-primary)]"
                        >
                          {candidatesPanelOpen ? "收起" : "展开"}
                        </button>
                      </div>
                    </div>

                    {candidatesPanelOpen && (
                      <>

                    {/* Year Inputs + Select All + Batch Trigger */}
                    <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 py-2 text-[11px]">
                      <div className="flex items-center gap-1.5">
                        <input
                          type="number"
                          placeholder="起始年"
                          value={startYear ?? ""}
                          onChange={(e) => {
                            const v = e.target.value ? Number.parseInt(e.target.value, 10) : null;
                            setStartYear(Number.isFinite(v as number) ? v : null);
                            setYearPreset("all");
                          }}
                          className="h-6 w-16 rounded border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-1.5 text-center font-mono text-[var(--fg-primary)] tabular-nums"
                        />
                        <span className="text-[var(--fg-muted)]">-</span>
                        <input
                          type="number"
                          placeholder="结束年"
                          value={endYear ?? ""}
                          onChange={(e) => {
                            const v = e.target.value ? Number.parseInt(e.target.value, 10) : null;
                            setEndYear(Number.isFinite(v as number) ? v : null);
                            setYearPreset("all");
                          }}
                          className="h-6 w-16 rounded border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-1.5 text-center font-mono text-[var(--fg-primary)] tabular-nums"
                        />
                        <label className="ml-1 flex cursor-pointer items-center gap-1 text-[var(--fg-secondary)]">
                          <input
                            type="checkbox"
                            checked={
                              selectableFilteredIds.length > 0 &&
                              checkedInRangeCount === selectableFilteredIds.length
                            }
                            onChange={(e) => {
                              if (e.target.checked) {
                                setSelectedCandIds(new Set(selectableFilteredIds));
                              } else {
                                setSelectedCandIds((prev) => {
                                  const next = new Set(prev);
                                  for (const id of selectableFilteredIds) next.delete(id);
                                  return next;
                                });
                              }
                            }}
                            className="accent-[var(--status-safe)]"
                          />
                          <span>全选</span>
                        </label>
                      </div>

                      {batchRunning ? (
                        <button
                          type="button"
                          onClick={() => void apiCancelBatchReportDownload()}
                          className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--status-danger)]/45 bg-[var(--status-danger-soft)] px-2.5 text-[11px] font-medium text-[var(--status-danger)]"
                        >
                          <Square className="h-3 w-3 fill-current" />
                          <span>取消队列</span>
                        </button>
                      ) : (
                        <button
                          type="button"
                          disabled={checkedInRangeCount === 0}
                          onClick={handleStartBatch}
                          className="inline-flex h-7 items-center gap-1 rounded-md bg-[var(--status-safe)] px-2.5 text-[11px] font-semibold text-black hover:opacity-90 disabled:opacity-40"
                        >
                          <CloudDownload className="h-3 w-3" />
                          <span>一键批量下载建库（{checkedInRangeCount} 份）</span>
                        </button>
                      )}
                    </div>

                    <div className="space-y-1.5">
                      {filteredCandidates.map((c) => {
                        const rt = getReportTypeMeta(c.report_type);
                        const checked = selectedCandIds.has(c.announcement_id);
                        const isBusy = downloadingId === c.announcement_id;
                        return (
                          <div
                            key={c.announcement_id}
                            className="flex items-center justify-between gap-2 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 py-2 text-xs"
                          >
                            <div className="flex min-w-0 items-center gap-2">
                              <input
                                type="checkbox"
                                disabled={c.already_downloaded}
                                checked={c.already_downloaded ? true : checked}
                                onChange={(e) => {
                                  setSelectedCandIds((prev) => {
                                    const next = new Set(prev);
                                    if (e.target.checked) next.add(c.announcement_id);
                                    else next.delete(c.announcement_id);
                                    return next;
                                  });
                                }}
                                className="shrink-0 accent-[var(--status-safe)] disabled:opacity-45"
                              />
                              <div className="min-w-0">
                                <div className="flex items-center gap-1.5">
                                  <span
                                    className={cn(
                                      "shrink-0 rounded border px-1 py-0 text-[9.5px] font-medium",
                                      rt.badgeClass,
                                    )}
                                  >
                                    {rt.shortLabel}
                                  </span>
                                  <span className="truncate text-[var(--fg-primary)]">{c.title}</span>
                                  {c.is_revised && (
                                    <span className="shrink-0 rounded bg-[var(--status-warn-soft)] px-1 text-[9.5px] text-[var(--status-warn)]">
                                      修订版
                                    </span>
                                  )}
                                </div>
                                <div className="mt-0.5 text-[10px] text-[var(--fg-muted)] tabular-nums">
                                  {c.fiscal_year} 财年 · 披露 {c.announced_at}
                                </div>
                              </div>
                            </div>
                            <button
                              type="button"
                              disabled={isBusy || batchRunning}
                              onClick={() =>
                                c.already_downloaded && c.local_report_id
                                  ? setActiveReportId(c.local_report_id)
                                  : handleDownloadAndIndex(c)
                              }
                              className="inline-flex shrink-0 items-center gap-1 rounded-md border border-[var(--border-strong)] bg-[var(--bg-surface-2)] px-2.5 py-1 text-[11px] font-medium text-[var(--fg-primary)] hover:border-[var(--status-safe)] disabled:opacity-50"
                            >
                              {isBusy && <Loader2 className="h-3 w-3 animate-spin" />}
                              <span>
                                {isBusy
                                  ? "解析中…"
                                  : c.already_downloaded
                                    ? "打开"
                                    : "下载入库"}
                              </span>
                            </button>
                          </div>
                        );
                      })}
                    </div>
                      </>
                    )}
                  </div>
                )}
              </>
            )}

            {leftTab === "search" && (
              <>
                <form onSubmit={handleSearch} className="flex gap-2">
                  <div className="relative flex-1">
                    <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--fg-muted)]" />
                    <input
                      value={searchQuery}
                      onChange={(e) => setSearchQuery(e.target.value)}
                      placeholder="混合检索：毛利率、分红、商誉、前五大客户..."
                      className="h-9 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] pr-3 pl-8 text-xs text-[var(--fg-primary)] focus:border-[var(--status-safe)] focus:outline-none"
                    />
                  </div>
                  <button
                    type="submit"
                    disabled={searching}
                    className="inline-flex h-9 items-center gap-1 rounded-lg border border-[var(--status-safe)]/40 bg-[var(--status-safe-soft)] px-3 text-xs font-medium text-[var(--status-safe)]"
                  >
                    {searching && <Loader2 className="h-3 w-3 animate-spin" />}
                    <span>{searching ? "检索中" : "检索"}</span>
                  </button>
                </form>

                <div className="space-y-2">
                  {searchHits.map((h) => (
                    <button
                      key={h.chunk_id}
                      type="button"
                      onClick={() =>
                        jumpToHit(
                          h.report_id,
                          h.page_number,
                          h.bbox,
                          `${h.fiscal_year}年报 P${h.page_number}`,
                        )
                      }
                      className="w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-3 text-left transition-colors hover:border-[var(--status-warn)]"
                    >
                      <div className="flex items-center justify-between gap-2 text-[11px]">
                        <span className="font-medium text-[var(--status-warn)] tabular-nums">
                          [{h.fiscal_year}年报 P{h.page_number}]
                        </span>
                        <span className="font-mono text-[10px] text-[var(--fg-muted)] tabular-nums">
                          RRF {h.score.toFixed(4)}
                          {h.bm25_rank ? ` · BM25#${h.bm25_rank}` : ""}
                          {h.vec_rank ? ` · VEC#${h.vec_rank}` : ""}
                        </span>
                      </div>
                      <p className="mt-1.5 line-clamp-4 text-xs leading-relaxed text-[var(--fg-secondary)]">
                        {h.content}
                      </p>
                    </button>
                  ))}
                  {searchHits.length === 0 && (
                    <p className="py-6 text-center text-xs text-[var(--fg-muted)]">
                      输入关键词执行 jieba-rs FTS5 BM25 + 离线 ONNX 向量 RRF 混合检索，点击结果即可跳页框选高亮。
                    </p>
                  )}
                </div>
              </>
            )}
          </BentoCard>
          </>
        }
        right={
          <PdfBboxViewer
            pdfBytes={pdfBytes}
            pageNumber={pageNumber}
            onPageChange={setPageNumber}
            highlightBbox={highlightBbox}
            highlightLabel={highlightLabel}
            filterMode={pdfFilter}
            onFilterModeChange={onPdfFilterChange}
          />
        }
      />
    </div>
  );
}
