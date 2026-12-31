import * as React from "react";
import { save } from "@tauri-apps/plugin-dialog";
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  Bookmark,
  Building2,
  CalendarRange,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Download,
  ExternalLink,
  FileSpreadsheet,
  FolderOpen,
  KeyRound,
  Layers,
  PanelRightClose,
  Play,
  Plus,
  RefreshCw,
  Save,
  SlidersHorizontal,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { PdfBboxViewer } from "@/components/pdf/PdfBboxViewer";
import { BentoCard } from "@/components/shared/BentoCard";
import { cn } from "@/lib/format";
import {
  MATRIX_SCOPE_OPTIONS,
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
} from "@/lib/matrix-utils";
import { getReportTypeMeta } from "@/lib/report-filters";
import {
  apiDeleteMatrixRun,
  apiDeleteMatrixTemplate,
  apiExportMatrixXlsx,
  apiGetMatrixRunDetail,
  apiListMatrixReportOptions,
  apiListMatrixRuns,
  apiListMatrixTemplates,
  apiReadReportPdfBytes,
  apiRetryMatrixCell,
  apiSaveMatrixTemplate,
  apiStartMatrixRun,
  isTauri,
  onMatrixCellProgress,
  onMatrixRunFinished,
} from "@/lib/tauri";
import type {
  BBox,
  Citation,
  Company,
  MatrixCell,
  MatrixColumn,
  MatrixReportOption,
  MatrixRowMode,
  MatrixRun,
  MatrixRunDetail,
  MatrixScopeHint,
  MatrixTemplate,
  WatchlistItem,
} from "@/lib/types";

export interface MatrixViewProps {
  company: Company | null;
  watchlist: WatchlistItem[];
  pdfFilter: "original" | "paper" | "dark";
  onPdfFilterChange: (mode: "original" | "paper" | "dark") => void;
  hasApiKey: boolean;
  onOpenSettings: () => void;
  onJumpToSource: (reportId: string, page: number, bbox: BBox | null, label: string) => void;
}

export function MatrixView({
  company,
  watchlist,
  pdfFilter,
  onPdfFilterChange,
  hasApiKey,
  onOpenSettings,
  onJumpToSource,
}: MatrixViewProps) {
  // Reference datasets
  const [templates, setTemplates] = React.useState<MatrixTemplate[]>([]);
  const [reportOptions, setReportOptions] = React.useState<MatrixReportOption[]>([]);
  const [runs, setRuns] = React.useState<MatrixRun[]>([]);

  // Setup builder state
  const [configExpanded, setConfigExpanded] = React.useState(true);
  const [rowMode, setRowMode] = React.useState<MatrixRowMode>("single_company_years");
  const [selectedCompanyId, setSelectedCompanyId] = React.useState<string | null>(
    company?.id ?? null,
  );
  const [selectedFiscalYear, setSelectedFiscalYear] = React.useState<number | null>(null);
  const [watchlistOnly, setWatchlistOnly] = React.useState(true);
  const [selectedReportIds, setSelectedReportIds] = React.useState<Set<string>>(new Set());

  const [selectedTemplateId, setSelectedTemplateId] = React.useState<string>("");
  const [columns, setColumns] = React.useState<MatrixColumn[]>([]);
  const [runTitleInput, setRunTitleInput] = React.useState("");

  // Save custom template dialog state
  const [saveTplOpen, setSaveTplOpen] = React.useState(false);
  const [tplNameDraft, setTplNameDraft] = React.useState("");
  const [tplDescDraft, setTplDescDraft] = React.useState("");
  const [savingTpl, setSavingTpl] = React.useState(false);

  // Active matrix run & cell execution state
  const [activeDetail, setActiveDetail] = React.useState<MatrixRunDetail | null>(null);
  const [startingRun, setStartingRun] = React.useState(false);
  const [retryingCellKeys, setRetryingCellKeys] = React.useState<Set<string>>(new Set());
  const [exportingXlsx, setExportingXlsx] = React.useState(false);

  // Right inspection drawer & embedded PdfBboxViewer state
  const [selectedCellCoords, setSelectedCellCoords] = React.useState<{
    rowKey: string;
    colKey: string;
  } | null>(null);
  const [previewReportId, setPreviewReportId] = React.useState<string | null>(null);
  const [previewPage, setPreviewPage] = React.useState(1);
  const [previewBbox, setPreviewBbox] = React.useState<BBox | null>(null);
  const [previewLabel, setPreviewLabel] = React.useState<string | null>(null);
  const [pdfBytes, setPdfBytes] = React.useState<Uint8Array | null>(null);
  const [loadingPdf, setLoadingPdf] = React.useState(false);
  const pdfCacheRef = React.useRef<Map<string, Uint8Array>>(new Map());

  const activeRunIdRef = React.useRef<string | null>(null);
  activeRunIdRef.current = activeDetail?.run.id ?? null;

  const watchlistCompanyIds = React.useMemo(
    () => new Set(watchlist.map((w) => w.company.id)),
    [watchlist],
  );
  const reportCompanies = React.useMemo(
    () => extractReportCompanies(reportOptions),
    [reportOptions],
  );
  const availableYears = React.useMemo(
    () => extractAvailableFiscalYears(reportOptions),
    [reportOptions],
  );

  // Initial load of templates, report options, and history runs
  const refreshBaseData = React.useCallback(async () => {
    if (!isTauri()) return;
    try {
      const [tpls, opts, history] = await Promise.all([
        apiListMatrixTemplates(),
        apiListMatrixReportOptions(),
        apiListMatrixRuns(25),
      ]);
      setTemplates(tpls);
      setReportOptions(opts);
      setRuns(history);

      if (tpls.length > 0) {
        setSelectedTemplateId((prev) => {
          if (prev && tpls.some((t) => t.id === prev)) return prev;
          return tpls[0].id;
        });
        setColumns((prev) => (prev.length > 0 ? prev : tpls[0].columns));
      }

      const years = extractAvailableFiscalYears(opts);
      setSelectedFiscalYear((prev) => (prev !== null && years.includes(prev) ? prev : (years[0] ?? null)));

      // Load most recent run automatically if nothing active yet
      if (!activeRunIdRef.current && history.length > 0) {
        const latest = await apiGetMatrixRunDetail(history[0].id);
        if (latest) {
          setActiveDetail(latest);
        }
      }
    } catch (e) {
      toast.error(`加载矩阵工作台数据失败：${String(e)}`);
    }
  }, []);

  React.useEffect(() => {
    void refreshBaseData();
  }, [refreshBaseData]);

  // Sync default company selection with global activeCompany when switching in TopBar
  React.useEffect(() => {
    if (company?.id) {
      setSelectedCompanyId(company.id);
    } else if (reportCompanies.length > 0 && !selectedCompanyId) {
      setSelectedCompanyId(reportCompanies[0].company_id);
    }
  }, [company?.id, reportCompanies, selectedCompanyId]);

  // Visible report options for current row mode
  const modeReportOptions = React.useMemo(
    () =>
      filterReportOptionsByMode(
        reportOptions,
        rowMode,
        selectedCompanyId,
        selectedFiscalYear,
        watchlistCompanyIds,
        rowMode === "multi_company_year" ? watchlistOnly : false,
      ),
    [reportOptions, rowMode, selectedCompanyId, selectedFiscalYear, watchlistCompanyIds, watchlistOnly],
  );

  // Auto-select sensible default reports whenever mode / company / year changes
  React.useEffect(() => {
    if (modeReportOptions.length === 0) {
      setSelectedReportIds(new Set());
      return;
    }
    const annuals = modeReportOptions.filter((r) => r.report_type === "annual");
    const preferred = annuals.length > 0 ? annuals : modeReportOptions;
    const defaultPick =
      rowMode === "single_company_years" ? preferred.slice(0, 5) : preferred.slice(0, 8);
    setSelectedReportIds(new Set(defaultPick.map((r) => r.report_id)));
  }, [rowMode, selectedCompanyId, selectedFiscalYear, watchlistOnly, reportOptions.length]);

  // Subscribe to live Tauri Matrix progress & finished events
  React.useEffect(() => {
    if (!isTauri()) return;
    let alive = true;
    let unlistenCell: (() => void) | null = null;
    let unlistenDone: (() => void) | null = null;

    onMatrixCellProgress((ev) => {
      if (!alive) return;
      setRuns((prev) =>
        prev.map((r) =>
          r.id === ev.run_id
            ? {
                ...r,
                completed_cells: ev.completed_cells,
                total_cells: ev.total_cells,
                status: ev.run_status,
              }
            : r,
        ),
      );
      setActiveDetail((prev) => {
        if (!prev || prev.run.id !== ev.run_id) return prev;
        return {
          run: {
            ...prev.run,
            completed_cells: ev.completed_cells,
            total_cells: ev.total_cells,
            status: ev.run_status,
          },
          cells: upsertMatrixCell(prev.cells, ev.cell),
        };
      });
    }).then((fn) => {
      unlistenCell = fn;
    });

    onMatrixRunFinished((ev) => {
      if (!alive) return;
      setRuns((prev) =>
        prev.map((r) =>
          r.id === ev.run_id
            ? {
                ...r,
                status: ev.status,
                completed_cells: ev.completed_cells,
                total_cells: ev.total_cells,
              }
            : r,
        ),
      );
      setActiveDetail((prev) => {
        if (!prev || prev.run.id !== ev.run_id) return prev;
        return {
          ...prev,
          run: {
            ...prev.run,
            status: ev.status,
            completed_cells: ev.completed_cells,
            total_cells: ev.total_cells,
          },
        };
      });
      if (ev.failed_cells > 0) {
        toast.warning(ev.message);
      } else {
        toast.success(ev.message);
      }
      // Refresh full detail from SQLite to guarantee consistency
      if (activeRunIdRef.current === ev.run_id) {
        void apiGetMatrixRunDetail(ev.run_id).then((d) => {
          if (alive && d) setActiveDetail(d);
        });
      }
    }).then((fn) => {
      unlistenDone = fn;
    });

    return () => {
      alive = false;
      unlistenCell?.();
      unlistenDone?.();
    };
  }, []);

  // Load PDF bytes for right drawer PdfBboxViewer (with per-report in-memory cache)
  React.useEffect(() => {
    if (!selectedCellCoords || !previewReportId || !isTauri()) return;
    const cached = pdfCacheRef.current.get(previewReportId);
    if (cached) {
      setPdfBytes(cached);
      setLoadingPdf(false);
      return;
    }
    let alive = true;
    setLoadingPdf(true);
    apiReadReportPdfBytes(previewReportId)
      .then((bytes) => {
        pdfCacheRef.current.set(previewReportId, bytes);
        if (alive) {
          setPdfBytes(bytes);
          setLoadingPdf(false);
        }
      })
      .catch((e) => {
        if (alive) {
          setLoadingPdf(false);
          setPdfBytes(null);
          toast.error(`读取原报 PDF 失败：${String(e)}`);
        }
      });
    return () => {
      alive = false;
    };
  }, [selectedCellCoords, previewReportId]);

  // Derived active run helpers
  const cellIndex = React.useMemo(
    () => buildCellIndex(activeDetail?.cells ?? []),
    [activeDetail?.cells],
  );
  const progressSummary = React.useMemo(
    () =>
      activeDetail
        ? summarizeMatrixRunProgress(activeDetail.cells, activeDetail.run.total_cells)
        : null,
    [activeDetail],
  );

  const selectedCell: MatrixCell | null = React.useMemo(() => {
    if (!selectedCellCoords) return null;
    return cellIndex.get(getCellKey(selectedCellCoords.rowKey, selectedCellCoords.colKey)) ?? null;
  }, [cellIndex, selectedCellCoords]);

  const selectedRowDesc = React.useMemo(() => {
    if (!selectedCellCoords || !activeDetail) return null;
    return activeDetail.run.rows.find((r) => r.row_key === selectedCellCoords.rowKey) ?? null;
  }, [activeDetail, selectedCellCoords]);

  const selectedColDesc = React.useMemo(() => {
    if (!selectedCellCoords || !activeDetail) return null;
    return activeDetail.run.columns.find((c) => c.col_key === selectedCellCoords.colKey) ?? null;
  }, [activeDetail, selectedCellCoords]);

  const selectedTemplate = React.useMemo(
    () => templates.find((t) => t.id === selectedTemplateId) ?? null,
    [templates, selectedTemplateId],
  );

  const handleSelectTemplate = (tplId: string) => {
    setSelectedTemplateId(tplId);
    const tpl = templates.find((t) => t.id === tplId);
    if (tpl) {
      setColumns(tpl.columns.map((c) => ({ ...c })));
    }
  };

  const handleUpdateColumn = (idx: number, patch: Partial<MatrixColumn>) => {
    setColumns((prev) => prev.map((c, i) => (i === idx ? { ...c, ...patch } : c)));
  };

  const handleMoveColumn = (idx: number, delta: -1 | 1) => {
    setColumns((prev) => {
      const target = idx + delta;
      if (target < 0 || target >= prev.length) return prev;
      const next = prev.slice();
      const [item] = next.splice(idx, 1);
      next.splice(target, 0, item);
      return next;
    });
  };

  const handleRemoveColumn = (idx: number) => {
    setColumns((prev) => (prev.length <= 1 ? prev : prev.filter((_, i) => i !== idx)));
  };

  const handleAddColumn = () => {
    setColumns((prev) => [...prev, createBlankMatrixColumn(prev)]);
  };

  const handleToggleReport = (reportId: string) => {
    setSelectedReportIds((prev) => {
      const next = new Set(prev);
      if (next.has(reportId)) next.delete(reportId);
      else next.add(reportId);
      return next;
    });
  };

  const handleSaveCustomTemplate = async (updateCurrent: boolean) => {
    const cleanCols = sanitizeMatrixColumns(columns);
    if (cleanCols.length === 0) {
      toast.error("请至少填写一个包含标题和问题的研究列");
      return;
    }
    const name = (updateCurrent && selectedTemplate ? selectedTemplate.name : tplNameDraft).trim();
    if (!name) {
      toast.error("请输入模板名称");
      return;
    }
    setSavingTpl(true);
    try {
      const payload: MatrixTemplate =
        updateCurrent && selectedTemplate && !selectedTemplate.is_builtin
          ? {
              ...selectedTemplate,
              name,
              description: tplDescDraft.trim() || selectedTemplate.description,
              columns: cleanCols,
            }
          : {
              id: "",
              slug: "",
              name,
              description: tplDescDraft.trim() || `自定义 ${cleanCols.length} 维研究模板`,
              columns: cleanCols,
              is_builtin: false,
              updated_at: "",
            };
      const saved = await apiSaveMatrixTemplate(payload);
      const updatedList = await apiListMatrixTemplates();
      setTemplates(updatedList);
      setSelectedTemplateId(saved.id);
      setColumns(saved.columns);
      setSaveTplOpen(false);
      setTplNameDraft("");
      setTplDescDraft("");
      toast.success(updateCurrent ? `已更新模板「${saved.name}」` : `已保存自定义模板「${saved.name}」`);
    } catch (e) {
      toast.error(String(e));
    } finally {
      setSavingTpl(false);
    }
  };

  const handleDeleteCurrentTemplate = async () => {
    if (!selectedTemplate || selectedTemplate.is_builtin) return;
    try {
      await apiDeleteMatrixTemplate(selectedTemplate.id);
      const updatedList = await apiListMatrixTemplates();
      setTemplates(updatedList);
      if (updatedList.length > 0) {
        setSelectedTemplateId(updatedList[0].id);
        setColumns(updatedList[0].columns);
      }
      toast.success(`已删除自定义模板「${selectedTemplate.name}」`);
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleStartMatrixRun = async () => {
    if (!isTauri()) {
      toast.error("请在桌面客户端中运行矩阵抽取");
      return;
    }
    const orderedReportIds = modeReportOptions
      .filter((opt) => selectedReportIds.has(opt.report_id))
      .map((opt) => opt.report_id);
    if (orderedReportIds.length === 0) {
      toast.error("请至少勾选一份本地已入库定期报告");
      return;
    }
    const cleanCols = sanitizeMatrixColumns(columns);
    if (cleanCols.length === 0) {
      toast.error("请至少填写一个有效的问题列（标题与提问均不可为空）");
      return;
    }

    setStartingRun(true);
    try {
      const detail = await apiStartMatrixRun({
        title: runTitleInput.trim() || null,
        row_mode: rowMode,
        template_id: selectedTemplateId || null,
        company_id: rowMode === "single_company_years" ? selectedCompanyId : null,
        fiscal_year: rowMode === "multi_company_year" ? selectedFiscalYear : null,
        report_ids: orderedReportIds,
        columns: cleanCols,
      });
      setActiveDetail(detail);
      setSelectedCellCoords(null);
      setRuns((prev) => [detail.run, ...prev.filter((r) => r.id !== detail.run.id)]);
      setConfigExpanded(false);
      toast.message(
        `已启动矩阵研究任务「${detail.run.title}」（${detail.run.rows.length} 行 × ${detail.run.columns.length} 列，共 ${detail.run.total_cells} 格，受控 3 路并发）`,
      );
    } catch (e) {
      toast.error(`启动矩阵任务失败：${String(e)}`);
    } finally {
      setStartingRun(false);
    }
  };

  const handleSelectHistoryRun = async (runId: string) => {
    if (!runId) return;
    try {
      const detail = await apiGetMatrixRunDetail(runId);
      if (detail) {
        setActiveDetail(detail);
        setSelectedCellCoords(null);
      }
    } catch (e) {
      toast.error(`读取历史矩阵失败：${String(e)}`);
    }
  };

  const handleDeleteActiveRun = async () => {
    if (!activeDetail) return;
    const idToDelete = activeDetail.run.id;
    const title = activeDetail.run.title;
    try {
      await apiDeleteMatrixRun(idToDelete);
      const remaining = runs.filter((r) => r.id !== idToDelete);
      setRuns(remaining);
      setSelectedCellCoords(null);
      if (remaining.length > 0) {
        const nextDetail = await apiGetMatrixRunDetail(remaining[0].id);
        setActiveDetail(nextDetail);
      } else {
        setActiveDetail(null);
        setConfigExpanded(true);
      }
      toast.success(`已删除矩阵记录「${title}」`);
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleInspectCell = (cell: MatrixCell, rowTitle: string, colLabel: string) => {
    setSelectedCellCoords({ rowKey: cell.row_key, colKey: cell.col_key });
    const targetReportId = cell.source_report_id || cell.report_id;
    const targetPage = cell.source_page || cell.citations[0]?.page_number || 1;
    const targetBbox = cell.source_bbox ?? cell.citations[0]?.bbox ?? null;
    setPreviewReportId(targetReportId);
    setPreviewPage(targetPage);
    setPreviewBbox(targetBbox);
    setPreviewLabel(
      cell.source_page
        ? `${rowTitle} · ${colLabel} · P${targetPage}`
        : `${rowTitle} · ${colLabel}`,
    );
  };

  const handleSelectCitation = (cit: Citation) => {
    setPreviewReportId(cit.report_id);
    setPreviewPage(cit.page_number);
    setPreviewBbox(cit.bbox);
    setPreviewLabel(`${cit.label}`);
  };

  const handleRetryCell = async (runId: string, rowKey: string, colKey: string) => {
    const key = getCellKey(rowKey, colKey);
    setRetryingCellKeys((prev) => new Set(prev).add(key));
    try {
      const updated = await apiRetryMatrixCell(runId, rowKey, colKey);
      setActiveDetail((prev) => {
        if (!prev || prev.run.id !== runId) return prev;
        return {
          ...prev,
          cells: upsertMatrixCell(prev.cells, updated),
        };
      });
      if (
        selectedCellCoords &&
        selectedCellCoords.rowKey === rowKey &&
        selectedCellCoords.colKey === colKey &&
        updated.source_page
      ) {
        setPreviewReportId(updated.source_report_id || updated.report_id);
        setPreviewPage(updated.source_page);
        setPreviewBbox(updated.source_bbox);
      }
      toast.success("单元格重跑完成");
    } catch (e) {
      toast.error(`单格重试失败：${String(e)}`);
    } finally {
      setRetryingCellKeys((prev) => {
        const next = new Set(prev);
        next.delete(key);
        return next;
      });
    }
  };

  const handleExportXlsx = async () => {
    if (!activeDetail || !isTauri()) return;
    const outPath = await save({
      defaultPath: buildDefaultMatrixExportFilename(activeDetail.run),
      filters: [{ name: "Excel 矩阵底稿", extensions: ["xlsx"] }],
    });
    if (!outPath) return;
    setExportingXlsx(true);
    try {
      const saved = await apiExportMatrixXlsx(activeDetail.run.id, outPath);
      toast.success(`已导出双工作表 Matrix 底稿：${saved}`);
    } catch (e) {
      toast.error(`导出失败：${String(e)}`);
    } finally {
      setExportingXlsx(false);
    }
  };

  const isRunningActive = activeDetail?.run.status === "running";
  const selectedValidReportCount = modeReportOptions.filter((r) =>
    selectedReportIds.has(r.report_id),
  ).length;
  const validColumnCount = sanitizeMatrixColumns(columns).length;

  return (
    <div className="space-y-4">
      {/* Top Header & Global Action Bar */}
      <BentoCard padding="md" className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <div className="flex items-center gap-2">
            <FileSpreadsheet className="h-4.5 w-4.5 text-[var(--status-safe)]" />
            <h1 className="text-lg font-semibold text-[var(--fg-primary)]">
              矩阵研究台 · Matrix Workbench
            </h1>
            {activeDetail && (
              <span className="rounded-full border border-[var(--border-strong)] bg-[var(--bg-surface-2)] px-2.5 py-0.5 font-mono text-[11px] text-[var(--fg-secondary)] tabular-nums">
                {activeDetail.run.rows.length} 行 × {activeDetail.run.columns.length} 列
              </span>
            )}
          </div>
          <p className="mt-0.5 text-xs text-[var(--fg-muted)]">
            Hebbia 式跨年度 / 跨公司批量问答矩阵 · 自动区分正文与附注检索 · 点击任意单元格右侧框选 PDF 原文溯源
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {/* History Run Switcher */}
          {runs.length > 0 && (
            <div className="flex items-center gap-1">
              <select
                aria-label="切换历史矩阵任务"
                value={activeDetail?.run.id ?? ""}
                onChange={(e) => void handleSelectHistoryRun(e.target.value)}
                className="h-8 max-w-[240px] rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 text-xs text-[var(--fg-primary)]"
              >
                {runs.map((r) => (
                  <option key={r.id} value={r.id}>
                    {r.title} ({r.completed_cells}/{r.total_cells})
                  </option>
                ))}
              </select>
              {activeDetail && (
                <button
                  type="button"
                  title="删除当前历史矩阵"
                  onClick={() => void handleDeleteActiveRun()}
                  className="inline-flex h-8 w-8 items-center justify-center rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] text-[var(--fg-muted)] hover:border-[var(--status-danger)]/50 hover:text-[var(--status-danger)]"
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </button>
              )}
            </div>
          )}

          <button
            type="button"
            onClick={() => setConfigExpanded((v) => !v)}
            className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--border-strong)] bg-[var(--bg-surface-2)] px-2.5 text-xs text-[var(--fg-primary)] hover:border-[var(--status-asset)]"
          >
            <SlidersHorizontal className="h-3.5 w-3.5" />
            <span>{configExpanded ? "收起配置" : "新建/调整矩阵"}</span>
            {configExpanded ? (
              <ChevronUp className="h-3.5 w-3.5" />
            ) : (
              <ChevronDown className="h-3.5 w-3.5" />
            )}
          </button>

          <button
            type="button"
            disabled={startingRun || selectedValidReportCount === 0 || validColumnCount === 0}
            onClick={() => void handleStartMatrixRun()}
            className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-[var(--status-safe)] px-3.5 text-xs font-semibold text-black hover:opacity-90 disabled:opacity-45"
          >
            <Play className="h-3.5 w-3.5 fill-current" />
            <span>
              {startingRun
                ? "正在创建..."
                : `开始矩阵抽取 (${selectedValidReportCount}×${validColumnCount})`}
            </span>
          </button>

          <button
            type="button"
            disabled={!activeDetail || exportingXlsx}
            onClick={() => void handleExportXlsx()}
            className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--status-safe)]/40 bg-[var(--status-safe-soft)] px-3 text-xs font-medium text-[var(--status-safe)] hover:opacity-90 disabled:opacity-45"
          >
            <Download className="h-3.5 w-3.5" />
            <span>{exportingXlsx ? "导出中..." : "导出 .xlsx"}</span>
          </button>
        </div>
      </BentoCard>

      {/* Unconfigured API Key Notice (safe offline RAG mode) */}
      {!hasApiKey && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--status-warn)]/40 bg-[var(--status-warn-soft)] px-4 py-2.5 text-xs text-[var(--status-warn)]">
          <div className="flex items-center gap-2">
            <KeyRound className="h-4 w-4 shrink-0" />
            <span>
              当前未配置外部付费 API Key：矩阵将自动以<strong>离线高相关原文摘要模式</strong>运行，依然完整保留精准 PDF 页码与 BBox 框选溯源。
            </span>
          </div>
          <button
            type="button"
            onClick={onOpenSettings}
            className="rounded-lg border border-[var(--status-warn)]/50 bg-[var(--bg-surface-1)] px-3 py-1 text-[11px] font-medium text-[var(--status-warn)] hover:opacity-90"
          >
            前往设置与 MCP
          </button>
        </div>
      )}

      {/* Collapsible Setup Builder: Report Rows + Template/Columns */}
      {configExpanded && (
        <div className="grid grid-cols-1 gap-4 xl:grid-cols-12">
          {/* Left: Row Mode & Report Selector */}
          <BentoCard padding="md" className="space-y-3 xl:col-span-5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <h2 className="text-sm font-semibold text-[var(--fg-primary)]">
                1. 选择矩阵行（定期报告）
              </h2>
              <div className="flex rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-0.5 text-[11px]">
                <button
                  type="button"
                  onClick={() => setRowMode("single_company_years")}
                  className={cn(
                    "inline-flex items-center gap-1 rounded-md px-2.5 py-1 transition-colors",
                    rowMode === "single_company_years"
                      ? "bg-[var(--bg-surface-2)] font-medium text-[var(--fg-primary)]"
                      : "text-[var(--fg-muted)] hover:text-[var(--fg-primary)]",
                  )}
                >
                  <CalendarRange className="h-3 w-3" />
                  单公司多年度
                </button>
                <button
                  type="button"
                  onClick={() => setRowMode("multi_company_year")}
                  className={cn(
                    "inline-flex items-center gap-1 rounded-md px-2.5 py-1 transition-colors",
                    rowMode === "multi_company_year"
                      ? "bg-[var(--bg-surface-2)] font-medium text-[var(--fg-primary)]"
                      : "text-[var(--fg-muted)] hover:text-[var(--fg-primary)]",
                  )}
                >
                  <Building2 className="h-3 w-3" />
                  多公司同年对比
                </button>
              </div>
            </div>

            {/* Filter controls for chosen mode */}
            <div className="flex flex-wrap items-center gap-2 text-xs">
              {rowMode === "single_company_years" ? (
                <select
                  aria-label="选择目标公司"
                  value={selectedCompanyId ?? ""}
                  onChange={(e) => setSelectedCompanyId(e.target.value || null)}
                  className="h-8 flex-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 text-xs text-[var(--fg-primary)]"
                >
                  {reportCompanies.length === 0 && <option value="">暂无已入库报告的公司</option>}
                  {reportCompanies.map((c) => (
                    <option key={c.company_id} value={c.company_id}>
                      {c.company_name} ({c.company_code}) · {c.report_count} 份报告
                    </option>
                  ))}
                </select>
              ) : (
                <>
                  <select
                    aria-label="选择目标财年"
                    value={selectedFiscalYear ?? ""}
                    onChange={(e) =>
                      setSelectedFiscalYear(
                        e.target.value ? Number.parseInt(e.target.value, 10) : null,
                      )
                    }
                    className="h-8 w-32 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 font-mono text-xs text-[var(--fg-primary)]"
                  >
                    {availableYears.length === 0 && <option value="">无财年</option>}
                    {availableYears.map((y) => (
                      <option key={y} value={y}>
                        {y} 财年
                      </option>
                    ))}
                  </select>
                  <label className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 py-1.5 text-[11px] text-[var(--fg-secondary)]">
                    <input
                      type="checkbox"
                      checked={watchlistOnly}
                      onChange={(e) => setWatchlistOnly(e.target.checked)}
                      className="accent-[var(--status-safe)]"
                    />
                    仅自选公司
                  </label>
                </>
              )}

              <div className="ml-auto flex items-center gap-1.5 text-[11px]">
                <button
                  type="button"
                  onClick={() =>
                    setSelectedReportIds(new Set(modeReportOptions.map((o) => o.report_id)))
                  }
                  className="rounded px-1.5 py-0.5 text-[var(--status-asset)] hover:bg-[var(--bg-surface-2)]"
                >
                  全选
                </button>
                <button
                  type="button"
                  onClick={() =>
                    setSelectedReportIds(
                      new Set(
                        modeReportOptions
                          .filter((o) => o.report_type === "annual")
                          .map((o) => o.report_id),
                      ),
                    )
                  }
                  className="rounded px-1.5 py-0.5 text-[var(--fg-secondary)] hover:bg-[var(--bg-surface-2)]"
                >
                  仅年报
                </button>
                <button
                  type="button"
                  onClick={() => setSelectedReportIds(new Set())}
                  className="rounded px-1.5 py-0.5 text-[var(--fg-muted)] hover:bg-[var(--bg-surface-2)]"
                >
                  清空
                </button>
              </div>
            </div>

            {/* Report checkbox list */}
            <div className="max-h-[268px] space-y-1.5 overflow-y-auto pr-1">
              {modeReportOptions.length === 0 ? (
                <div className="rounded-xl border border-dashed border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-6 text-center text-xs text-[var(--fg-muted)]">
                  <FolderOpen className="mx-auto mb-2 h-6 w-6 opacity-40" />
                  当前筛选条件下无本地已入库定期报告。请先前往「年报研读台」下载或导入 PDF。
                </div>
              ) : (
                modeReportOptions.map((opt) => {
                  const checked = selectedReportIds.has(opt.report_id);
                  const rtMeta = getReportTypeMeta(opt.report_type);
                  return (
                    <label
                      key={opt.report_id}
                      className={cn(
                        "flex cursor-pointer items-center justify-between gap-2 rounded-xl border px-3 py-2 text-xs transition-colors",
                        checked
                          ? "border-[var(--status-safe)]/45 bg-[var(--status-safe-soft)]/50"
                          : "border-[var(--border-subtle)] bg-[var(--bg-canvas)] hover:border-[var(--border-strong)]",
                      )}
                    >
                      <div className="flex min-w-0 items-center gap-2.5">
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => handleToggleReport(opt.report_id)}
                          className="h-3.5 w-3.5 shrink-0 accent-[var(--status-safe)]"
                        />
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5">
                            <span className="font-medium text-[var(--fg-primary)]">
                              {opt.company_name}
                            </span>
                            <span className="font-mono text-[10px] text-[var(--fg-muted)]">
                              {opt.company_code}
                            </span>
                            <span className="font-mono text-[11px] font-semibold text-[var(--fg-secondary)]">
                              {opt.fiscal_year}
                            </span>
                            <span
                              className={cn(
                                "rounded-full border px-1.5 py-0.2 text-[10px]",
                                rtMeta.badgeClass,
                              )}
                            >
                              {rtMeta.shortLabel}
                            </span>
                          </div>
                          <div className="truncate text-[11px] text-[var(--fg-muted)]">
                            {opt.title}
                          </div>
                        </div>
                      </div>
                      <div className="shrink-0 text-right font-mono text-[10px] text-[var(--fg-muted)] tabular-nums">
                        <div>{opt.page_count} 页</div>
                        <div>{opt.chunk_count} 切片</div>
                      </div>
                    </label>
                  );
                })
              )}
            </div>

            <div className="pt-1">
              <label className="text-[11px] text-[var(--fg-muted)]">任务名称（可选，留空自动生成）</label>
              <input
                value={runTitleInput}
                onChange={(e) => setRunTitleInput(e.target.value)}
                placeholder={
                  rowMode === "multi_company_year"
                    ? `例如：${selectedFiscalYear ?? 2024}年核心自选对比矩阵`
                    : "例如：贵州茅台近5年深度复盘"
                }
                className="mt-1 h-8 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 text-xs text-[var(--fg-primary)]"
              />
            </div>
          </BentoCard>

          {/* Right: Research Template & Question Column Builder */}
          <BentoCard padding="md" className="space-y-3 xl:col-span-7">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <h2 className="text-sm font-semibold text-[var(--fg-primary)]">
                2. 研究模板与自然语言问题列
              </h2>
              <div className="flex flex-wrap items-center gap-1.5">
                <select
                  aria-label="选择研究模板"
                  value={selectedTemplateId}
                  onChange={(e) => handleSelectTemplate(e.target.value)}
                  className="h-8 max-w-[230px] rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 text-xs text-[var(--fg-primary)]"
                >
                  {templates.map((tpl) => (
                    <option key={tpl.id} value={tpl.id}>
                      {tpl.is_builtin ? "★ " : ""}
                      {tpl.name} ({tpl.columns.length}列)
                    </option>
                  ))}
                </select>

                {selectedTemplate && !selectedTemplate.is_builtin && (
                  <>
                    <button
                      type="button"
                      disabled={savingTpl}
                      onClick={() => void handleSaveCustomTemplate(true)}
                      className="inline-flex h-8 items-center gap-1 rounded-lg border border-[var(--status-asset)]/40 bg-[var(--status-asset-soft)] px-2.5 text-[11px] font-medium text-[var(--status-asset)]"
                    >
                      <Save className="h-3 w-3" />
                      更新模板
                    </button>
                    <button
                      type="button"
                      onClick={() => void handleDeleteCurrentTemplate()}
                      className="inline-flex h-8 items-center gap-1 rounded-lg border border-[var(--status-danger)]/35 bg-[var(--status-danger-soft)] px-2 text-[11px] text-[var(--status-danger)]"
                    >
                      <Trash2 className="h-3 w-3" />
                      删除
                    </button>
                  </>
                )}

                <button
                  type="button"
                  onClick={() => {
                    setSaveTplOpen((v) => !v);
                    if (!tplNameDraft) {
                      setTplNameDraft(
                        selectedTemplate ? `${selectedTemplate.name} (自定义)` : "我的研究模板",
                      );
                    }
                  }}
                  className="inline-flex h-8 items-center gap-1 rounded-lg border border-[var(--border-strong)] bg-[var(--bg-surface-2)] px-2.5 text-[11px] text-[var(--fg-primary)] hover:border-[var(--status-safe)]"
                >
                  <Save className="h-3 w-3" />
                  另存为模板
                </button>
              </div>
            </div>

            {saveTplOpen && (
              <div className="flex flex-wrap items-center gap-2 rounded-xl border border-[var(--status-safe)]/35 bg-[var(--status-safe-soft)]/35 p-2.5 text-xs">
                <input
                  value={tplNameDraft}
                  onChange={(e) => setTplNameDraft(e.target.value)}
                  placeholder="输入自定义模板名称"
                  className="h-8 min-w-[160px] flex-1 rounded-lg border border-[var(--border-strong)] bg-[var(--bg-canvas)] px-2.5 text-xs text-[var(--fg-primary)]"
                />
                <input
                  value={tplDescDraft}
                  onChange={(e) => setTplDescDraft(e.target.value)}
                  placeholder="模板说明（可选）"
                  className="h-8 min-w-[180px] flex-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 text-xs text-[var(--fg-primary)]"
                />
                <button
                  type="button"
                  disabled={savingTpl}
                  onClick={() => void handleSaveCustomTemplate(false)}
                  className="inline-flex h-8 items-center gap-1 rounded-lg bg-[var(--status-safe)] px-3 text-xs font-semibold text-black"
                >
                  <Check className="h-3.5 w-3.5" />
                  保存
                </button>
                <button
                  type="button"
                  onClick={() => setSaveTplOpen(false)}
                  className="rounded-lg p-1.5 text-[var(--fg-muted)] hover:text-[var(--fg-primary)]"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>
            )}

            {/* Editable columns list */}
            <div className="max-h-[288px] space-y-2 overflow-y-auto pr-1">
              {columns.map((col, idx) => {
                const effectiveScope = inferMatrixScopePreview(col.question, col.scope_hint);
                const isAuto = !col.scope_hint || col.scope_hint === "auto";
                return (
                  <div
                    key={`${col.col_key}-${idx}`}
                    className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-2.5"
                  >
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-md bg-[var(--bg-surface-2)] font-mono text-[10px] font-semibold text-[var(--fg-secondary)]">
                        {idx + 1}
                      </span>
                      <input
                        value={col.label}
                        onChange={(e) => handleUpdateColumn(idx, { label: e.target.value })}
                        placeholder="列标题（如：核心营收驱动）"
                        className="h-7 min-w-[140px] flex-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-2 text-xs font-medium text-[var(--fg-primary)]"
                      />
                      <select
                        aria-label={`列 ${col.label} 检索范围`}
                        value={(col.scope_hint as MatrixScopeHint) || "auto"}
                        onChange={(e) =>
                          handleUpdateColumn(idx, {
                            scope_hint: e.target.value as MatrixScopeHint,
                          })
                        }
                        className="h-7 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-2 text-[11px] text-[var(--fg-secondary)]"
                      >
                        {MATRIX_SCOPE_OPTIONS.map((opt) => (
                          <option key={opt.id} value={opt.id}>
                            {opt.label}
                          </option>
                        ))}
                      </select>
                      {isAuto && (
                        <span
                          title={`自动路由预览：将使用「${getScopeLongLabel(effectiveScope)}」`}
                          className={cn(
                            "rounded-full border px-2 py-0.5 text-[10px]",
                            effectiveScope === "all"
                              ? "border-[var(--status-credit)]/35 bg-[var(--status-credit-soft)] text-[var(--status-credit)]"
                              : "border-[var(--status-asset)]/35 bg-[var(--status-asset-soft)] text-[var(--status-asset)]",
                          )}
                        >
                          自动→{getScopeShortLabel(effectiveScope)}
                        </span>
                      )}
                      <div className="flex items-center gap-0.5">
                        <button
                          type="button"
                          disabled={idx === 0}
                          onClick={() => handleMoveColumn(idx, -1)}
                          title="上移"
                          className="rounded p-1 text-[var(--fg-muted)] hover:bg-[var(--bg-surface-2)] hover:text-[var(--fg-primary)] disabled:opacity-30"
                        >
                          <ArrowUp className="h-3 w-3" />
                        </button>
                        <button
                          type="button"
                          disabled={idx === columns.length - 1}
                          onClick={() => handleMoveColumn(idx, 1)}
                          title="下移"
                          className="rounded p-1 text-[var(--fg-muted)] hover:bg-[var(--bg-surface-2)] hover:text-[var(--fg-primary)] disabled:opacity-30"
                        >
                          <ArrowDown className="h-3 w-3" />
                        </button>
                        <button
                          type="button"
                          disabled={columns.length <= 1}
                          onClick={() => handleRemoveColumn(idx)}
                          title="删除此列"
                          className="rounded p-1 text-[var(--fg-muted)] hover:bg-[var(--status-danger-soft)] hover:text-[var(--status-danger)] disabled:opacity-30"
                        >
                          <X className="h-3 w-3" />
                        </button>
                      </div>
                    </div>
                    <input
                      value={col.question}
                      onChange={(e) => handleUpdateColumn(idx, { question: e.target.value })}
                      placeholder="输入自然语言投研问题（例：报告期前五大客户销售占比及变化情况？）"
                      className="mt-1.5 h-7 w-full rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-2 text-xs text-[var(--fg-secondary)]"
                    />
                  </div>
                );
              })}
            </div>

            <div className="flex items-center justify-between pt-1">
              <button
                type="button"
                onClick={handleAddColumn}
                className="inline-flex h-7 items-center gap-1 rounded-lg border border-dashed border-[var(--border-strong)] px-2.5 text-xs text-[var(--fg-secondary)] hover:border-[var(--status-safe)] hover:text-[var(--fg-primary)]"
              >
                <Plus className="h-3.5 w-3.5" />
                添加研究问题列
              </button>
              <span className="text-[11px] text-[var(--fg-muted)]">
                提示：涉及附注/商誉/前五大客户/账龄的问题会自动穿透全文，其余默认聚焦正文前七节
              </span>
            </div>
          </BentoCard>
        </div>
      )}

      {/* Active Matrix Run Progress Bar */}
      {activeDetail && progressSummary && (
        <BentoCard padding="sm" className="space-y-2">
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
            <div className="flex flex-wrap items-center gap-2">
              <span className="font-semibold text-[var(--fg-primary)]">
                {activeDetail.run.title}
              </span>
              <span
                className={cn(
                  "rounded-full border px-2 py-0.5 text-[10px] font-medium",
                  isRunningActive
                    ? "border-[var(--status-asset)]/40 bg-[var(--status-asset-soft)] text-[var(--status-asset)]"
                    : activeDetail.run.status === "failed"
                      ? "border-[var(--status-danger)]/40 bg-[var(--status-danger-soft)] text-[var(--status-danger)]"
                      : "border-[var(--status-safe)]/35 bg-[var(--status-safe-soft)] text-[var(--status-safe)]",
                )}
              >
                {isRunningActive
                  ? "受控并发抽取中 (最多3路)"
                  : activeDetail.run.status === "failed"
                    ? "部分/全部失败"
                    : "矩阵已完成"}
              </span>
              <span className="text-[11px] text-[var(--fg-muted)]">
                {activeDetail.run.row_mode === "multi_company_year"
                  ? "多公司同年横向模式"
                  : "单公司多年度纵向模式"}
              </span>
            </div>

            <div className="flex flex-wrap items-center gap-3 font-mono text-[11px] tabular-nums">
              <span className="text-[var(--status-safe)]">完成 {progressSummary.done}</span>
              {progressSummary.empty > 0 && (
                <span className="text-[var(--fg-muted)]">无匹配 {progressSummary.empty}</span>
              )}
              {progressSummary.failed > 0 && (
                <span className="text-[var(--status-danger)]">失败 {progressSummary.failed}</span>
              )}
              {progressSummary.running + progressSummary.pending > 0 && (
                <span className="text-[var(--status-asset)]">
                  剩余 {progressSummary.running + progressSummary.pending}
                </span>
              )}
              <span className="font-semibold text-[var(--fg-primary)]">
                {progressSummary.completed}/{progressSummary.total} ({progressSummary.percent}%)
              </span>
            </div>
          </div>

          <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--bg-surface-2)]">
            <div
              className={cn(
                "h-full rounded-full transition-[width] duration-200",
                activeDetail.run.status === "failed"
                  ? "bg-[var(--status-danger)]"
                  : isRunningActive
                    ? "bg-[var(--status-asset)]"
                    : "bg-[var(--status-safe)]",
              )}
              style={{ width: `${Math.max(progressSummary.percent, isRunningActive ? 4 : 0)}%` }}
            />
          </div>
        </BentoCard>
      )}

      {/* Main Split Workspace: Matrix Grid + Right PdfBboxViewer Inspection Drawer */}
      {!activeDetail ? (
        <BentoCard padding="lg" className="text-center">
          <Layers className="mx-auto mb-2.5 h-8 w-8 text-[var(--fg-muted)] opacity-45" />
          <p className="text-sm font-medium text-[var(--fg-primary)]">
            尚未生成矩阵研究结果
          </p>
          <p className="mt-1 text-xs text-[var(--fg-muted)]">
            请在上方勾选至少一份已入库定期报告，确认研究问题列后点击「开始矩阵抽取」。
          </p>
        </BentoCard>
      ) : (
        <div
          className={cn(
            "grid grid-cols-1 gap-4",
            selectedCell ? "md:grid-cols-12" : "grid-cols-1",
          )}
        >
          {/* Matrix Grid */}
          <div className={cn(selectedCell ? "md:col-span-7" : "col-span-1", "min-w-0")}>
            <BentoCard padding="none" className="overflow-hidden">
              <div
                tabIndex={0}
                role="region"
                aria-label="矩阵研究网格"
                className="max-h-[calc(100vh-14.5rem)] overflow-auto"
              >
                <table className="w-full border-collapse text-left text-xs">
                  <thead className="sticky top-0 z-20 bg-[var(--bg-surface-2)]">
                    <tr className="border-b border-[var(--border-strong)]">
                      <th className="sticky left-0 z-30 min-w-[180px] border-r border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-3.5 py-3 text-[11px] font-semibold text-[var(--fg-primary)]">
                        标的 / 定期报告
                      </th>
                      {activeDetail.run.columns.map((col) => {
                        const previewScope = inferMatrixScopePreview(col.question, col.scope_hint);
                        return (
                          <th
                            key={col.col_key}
                            title={col.question}
                            className="min-w-[230px] max-w-[290px] border-r border-[var(--border-subtle)] px-3 py-2.5 align-top last:border-r-0"
                          >
                            <div className="flex items-center justify-between gap-1.5">
                              <span className="font-semibold text-[var(--fg-primary)]">
                                {col.label}
                              </span>
                              <span className="shrink-0 rounded border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-1.5 py-0.5 text-[10px] font-normal text-[var(--fg-muted)]">
                                {getScopeShortLabel(previewScope)}
                              </span>
                            </div>
                            <p className="mt-1 line-clamp-2 text-[10.5px] font-normal leading-snug text-[var(--fg-muted)]">
                              {col.question}
                            </p>
                          </th>
                        );
                      })}
                    </tr>
                  </thead>

                  <tbody className="divide-y divide-[var(--border-subtle)]">
                    {activeDetail.run.rows.map((row) => {
                      const rtMeta = getReportTypeMeta(row.report_type);
                      const rowShortTitle = `${row.company_name} ${row.fiscal_year}${rtMeta.shortLabel}`;
                      return (
                        <tr key={row.row_key} className="align-top">
                          <th className="sticky left-0 z-10 border-r border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-3.5 py-3 font-normal">
                            <div className="font-semibold text-[var(--fg-primary)]">
                              {row.company_name}
                            </div>
                            <div className="mt-0.5 flex flex-wrap items-center gap-1.5 font-mono text-[10.5px] text-[var(--fg-muted)]">
                              <span>{row.company_code}</span>
                              <span>·</span>
                              <span className="font-semibold text-[var(--fg-secondary)]">
                                {row.fiscal_year}
                              </span>
                              <span
                                className={cn(
                                  "rounded-full border px-1.5 py-0.2 text-[9.5px]",
                                  rtMeta.badgeClass,
                                )}
                              >
                                {rtMeta.shortLabel}
                              </span>
                            </div>
                          </th>

                          {activeDetail.run.columns.map((col) => {
                            const cell = cellIndex.get(getCellKey(row.row_key, col.col_key));
                            const cellKey = getCellKey(row.row_key, col.col_key);
                            const isSelected =
                              selectedCellCoords?.rowKey === row.row_key &&
                              selectedCellCoords?.colKey === col.col_key;
                            const isRetrying = retryingCellKeys.has(cellKey);

                            if (!cell) {
                              return (
                                <td
                                  key={col.col_key}
                                  className="border-r border-[var(--border-subtle)] px-3 py-3 text-[var(--fg-muted)] last:border-r-0"
                                >
                                  --
                                </td>
                              );
                            }

                            const stMeta = getCellStatusMeta(cell.status);

                            return (
                              <td
                                key={col.col_key}
                                onClick={() => handleInspectCell(cell, rowShortTitle, col.label)}
                                className={cn(
                                  "cursor-pointer border-r border-[var(--border-subtle)] px-3 py-2.5 transition-colors last:border-r-0",
                                  isSelected
                                    ? "bg-[var(--status-asset-soft)]/55 ring-1 ring-inset ring-[var(--status-asset)]"
                                    : "hover:bg-[var(--bg-surface-2)]/65",
                                )}
                              >
                                <div className="flex items-center justify-between gap-1.5">
                                  <div className="flex items-center gap-1">
                                    <span
                                      className={cn(
                                        "rounded-full border px-1.5 py-0.2 text-[10px] font-medium",
                                        stMeta.badgeClass,
                                      )}
                                    >
                                      {isRetrying ? "重试中" : stMeta.label}
                                    </span>
                                    {cell.provider_used && cell.status === "done" && (
                                      <span
                                        className={cn(
                                          "rounded px-1 py-0.2 text-[9.5px]",
                                          cell.provider_used === "offline_fallback"
                                            ? "bg-[var(--status-warn-soft)] text-[var(--status-warn)]"
                                            : "bg-[var(--bg-surface-2)] text-[var(--fg-muted)]",
                                        )}
                                      >
                                        {getProviderBadgeLabel(cell.provider_used)}
                                      </span>
                                    )}
                                  </div>

                                  <button
                                    type="button"
                                    disabled={isRetrying || cell.status === "running"}
                                    title="重试该单元格"
                                    onClick={(e) => {
                                      e.stopPropagation();
                                      void handleRetryCell(
                                        activeDetail.run.id,
                                        row.row_key,
                                        col.col_key,
                                      );
                                    }}
                                    className="rounded p-1 text-[var(--fg-muted)] hover:bg-[var(--bg-surface-2)] hover:text-[var(--fg-primary)] disabled:opacity-35"
                                  >
                                    <RefreshCw className="h-3 w-3" />
                                  </button>
                                </div>

                                <div className="mt-1.5 min-h-[54px] text-[12px] leading-relaxed text-[var(--fg-primary)]">
                                  {cell.answer_summary ? (
                                    <p className="line-clamp-3">{cell.answer_summary}</p>
                                  ) : cell.status === "running" ? (
                                    <p className="text-[11px] text-[var(--status-asset)]">
                                      正在检索年报切片并提炼结论...
                                    </p>
                                  ) : cell.status === "pending" ? (
                                    <p className="text-[11px] text-[var(--fg-muted)]">
                                      等待受控并发队列执行...
                                    </p>
                                  ) : cell.error_message ? (
                                    <p className="line-clamp-3 text-[11px] text-[var(--status-danger)]">
                                      {cell.error_message}
                                    </p>
                                  ) : (
                                    <p className="text-[11px] text-[var(--fg-muted)]">
                                      暂无直接匹配原文
                                    </p>
                                  )}
                                </div>

                                <div className="mt-2 flex items-center justify-between gap-1.5 pt-1 text-[10.5px]">
                                  {cell.source_page ? (
                                    <span className="inline-flex items-center gap-1 rounded-full border border-[var(--border-strong)] bg-[var(--bg-canvas)] px-2 py-0.5 font-mono text-[10px] text-[var(--status-asset)]">
                                      <Bookmark className="h-2.5 w-2.5" />
                                      P{cell.source_page}
                                    </span>
                                  ) : (
                                    <span className="text-[10px] text-[var(--fg-muted)]">--</span>
                                  )}
                                  <span className="text-[10px] text-[var(--fg-muted)]">
                                    {getScopeShortLabel(cell.scope_used)}
                                    {cell.citations.length > 0
                                      ? ` · ${cell.citations.length}条引用`
                                      : ""}
                                  </span>
                                </div>
                              </td>
                            );
                          })}
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            </BentoCard>
          </div>

          {/* Right Inspection Drawer + Embedded PdfBboxViewer */}
          {selectedCell && selectedRowDesc && selectedColDesc && (
            <div className="flex min-h-0 flex-col gap-3 md:col-span-5">
              <BentoCard padding="md" className="space-y-3">
                {/* Drawer Header */}
                <div className="flex items-start justify-between gap-2">
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="text-sm font-semibold text-[var(--fg-primary)]">
                        {selectedRowDesc.company_name} ({selectedRowDesc.fiscal_year})
                      </span>
                      <span className="text-[var(--fg-muted)]">×</span>
                      <span className="text-sm font-semibold text-[var(--status-asset)]">
                        {selectedColDesc.label}
                      </span>
                    </div>
                    <p className="mt-0.5 text-[11px] text-[var(--fg-muted)]">
                      {selectedColDesc.question}
                    </p>
                  </div>

                  <div className="flex shrink-0 items-center gap-1.5">
                    <button
                      type="button"
                      disabled={
                        retryingCellKeys.has(
                          getCellKey(selectedCell.row_key, selectedCell.col_key),
                        ) || selectedCell.status === "running"
                      }
                      onClick={() =>
                        void handleRetryCell(
                          activeDetail.run.id,
                          selectedCell.row_key,
                          selectedCell.col_key,
                        )
                      }
                      title="重跑该单元格"
                      className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2 text-[11px] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)] disabled:opacity-40"
                    >
                      <RefreshCw className="h-3 w-3" />
                      重试
                    </button>
                    {previewReportId && (
                      <button
                        type="button"
                        onClick={() =>
                          onJumpToSource(
                            previewReportId,
                            previewPage,
                            previewBbox,
                            previewLabel || `${selectedColDesc.label} P${previewPage}`,
                          )
                        }
                        className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--status-asset)]/40 bg-[var(--status-asset-soft)] px-2 text-[11px] font-medium text-[var(--status-asset)] hover:opacity-90"
                      >
                        <ExternalLink className="h-3 w-3" />
                        在年报研读台打开
                      </button>
                    )}
                    <button
                      type="button"
                      aria-label="收起单元格详情抽屉"
                      onClick={() => setSelectedCellCoords(null)}
                      className="rounded-md border border-[var(--border-subtle)] p-1 text-[var(--fg-muted)] hover:text-[var(--fg-primary)]"
                    >
                      <PanelRightClose className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>

                {/* Metadata strip */}
                <div className="flex flex-wrap items-center gap-2 text-[11px]">
                  <span
                    className={cn(
                      "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[10px] font-medium",
                      getCellStatusMeta(selectedCell.status).badgeClass,
                    )}
                  >
                    <CheckCircle2 className="h-2.5 w-2.5" />
                    {getCellStatusMeta(selectedCell.status).label}
                  </span>
                  <span className="rounded-full border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2 py-0.5 text-[10px] text-[var(--fg-secondary)]">
                    检索范围：{getScopeLongLabel(selectedCell.scope_used)}
                  </span>
                  {selectedCell.provider_used && (
                    <span className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2 py-0.5 text-[10px] text-[var(--fg-secondary)]">
                      <Sparkles className="h-2.5 w-2.5" />
                      来源：{getProviderBadgeLabel(selectedCell.provider_used)}
                    </span>
                  )}
                </div>

                {selectedCell.error_message && (
                  <div className="flex items-start gap-2 rounded-lg border border-[var(--status-warn)]/40 bg-[var(--status-warn-soft)] px-2.5 py-2 text-[11px] text-[var(--status-warn)]">
                    <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                    <span>{selectedCell.error_message}</span>
                  </div>
                )}

                {/* Answer Detail */}
                <div className="max-h-[210px] space-y-2 overflow-y-auto rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-3 text-xs">
                  {selectedCell.answer_summary && (
                    <div className="rounded-lg border border-[var(--status-safe)]/25 bg-[var(--status-safe-soft)]/35 px-2.5 py-2 font-medium leading-relaxed text-[var(--fg-primary)]">
                      {selectedCell.answer_summary}
                    </div>
                  )}
                  {selectedCell.answer_detail && (
                    <div className="whitespace-pre-wrap leading-relaxed text-[var(--fg-secondary)]">
                      {selectedCell.answer_detail}
                    </div>
                  )}
                </div>

                {/* Citations list */}
                {selectedCell.citations.length > 0 && (
                  <div className="space-y-1.5">
                    <div className="text-[11px] font-medium text-[var(--fg-muted)]">
                      原文引用证据（点击下方页码芯片立即跳页框选）
                    </div>
                    <div className="flex flex-wrap gap-1.5">
                      {selectedCell.citations.map((cit, idx) => {
                        const isActiveCit =
                          previewReportId === cit.report_id && previewPage === cit.page_number;
                        return (
                          <button
                            key={`${cit.report_id}-${cit.page_number}-${idx}`}
                            type="button"
                            title={cit.snippet}
                            onClick={() => handleSelectCitation(cit)}
                            className={cn(
                              "inline-flex items-center gap-1 rounded-full border px-2.5 py-0.5 font-mono text-[10.5px] transition-colors",
                              isActiveCit
                                ? "border-[var(--status-warn)] bg-[var(--status-warn-soft)] font-semibold text-[var(--status-warn)]"
                                : "border-[var(--border-strong)] bg-[var(--bg-surface-2)] text-[var(--status-asset)] hover:border-[var(--status-asset)]",
                            )}
                          >
                            <Bookmark className="h-2.5 w-2.5" />
                            {cit.label}
                          </button>
                        );
                      })}
                    </div>
                  </div>
                )}
              </BentoCard>

              {/* Embedded PdfBboxViewer */}
              <div className="relative h-[min(34rem,calc(100vh-17rem))] min-h-[360px]">
                {loadingPdf && (
                  <div className="absolute inset-0 z-20 flex items-center justify-center rounded-[var(--radius-card)] bg-[var(--bg-canvas)]/75 text-xs text-[var(--fg-secondary)]">
                    正在加载原报 PDF...
                  </div>
                )}
                <PdfBboxViewer
                  pdfBytes={pdfBytes}
                  pageNumber={previewPage}
                  onPageChange={setPreviewPage}
                  highlightBbox={previewBbox}
                  highlightLabel={previewLabel}
                  filterMode={pdfFilter}
                  onFilterModeChange={onPdfFilterChange}
                />
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
