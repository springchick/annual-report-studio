import * as React from "react";
import { save } from "@tauri-apps/plugin-dialog";
import {
  AlertTriangle,
  Bookmark,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Download,
  ExternalLink,
  Eye,
  KeyRound,
  Lock,
  PanelRightClose,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  X,
} from "lucide-react";
import { toast } from "sonner";
import { PdfBboxViewer } from "@/components/pdf/PdfBboxViewer";
import { BentoCard } from "@/components/shared/BentoCard";
import { cn, formatMoneyUnit } from "@/lib/format";
import {
  EXTRACTION_STEPS,
  UNIT_SCALE_OPTIONS,
  filterMetricsByStatus,
  isRestatedMetric,
  normalizeMetricStatus,
  stageStepIndex,
  summarizeMetricStatuses,
  type MetricFilterMode,
} from "@/lib/metrics-utils";
import {
  apiEnqueueMetricsExtraction,
  apiExportMetricsXlsx,
  apiGetFinancialMetrics,
  apiListCompanyReports,
  apiReadReportPdfBytes,
  apiRerunAccountingChecks,
  apiSaveVerifiedMetric,
  isTauri,
  onMetricsExtractionFinished,
  onMetricsExtractionProgress,
} from "@/lib/tauri";
import type {
  BBox,
  Company,
  ExtractionBatchSummary,
  ExtractionProgressEvent,
  FinancialMetric,
  ReportRecord,
} from "@/lib/types";

interface MetricsViewProps {
  company: Company | null;
  pdfFilter: "original" | "paper" | "dark";
  onPdfFilterChange: (mode: "original" | "paper" | "dark") => void;
  hasApiKey: boolean;
  onOpenSettings: () => void;
  onJumpToSource: (reportId: string, page: number, bbox: BBox | null, label: string) => void;
}

export function MetricsView({
  company,
  pdfFilter,
  onPdfFilterChange,
  hasApiKey,
  onOpenSettings,
  onJumpToSource,
}: MetricsViewProps) {
  const [restated, setRestated] = React.useState(true);
  const [statusFilter, setStatusFilter] = React.useState<MetricFilterMode>("all");
  const [metrics, setMetrics] = React.useState<FinancialMetric[]>([]);
  const [reports, setReports] = React.useState<ReportRecord[]>([]);
  const [selectedReportId, setSelectedReportId] = React.useState<string>("all");

  // Extraction progress state
  const [extracting, setExtracting] = React.useState(false);
  const [checking, setChecking] = React.useState(false);
  const [progress, setProgress] = React.useState<ExtractionProgressEvent | null>(null);
  const [lastSummary, setLastSummary] = React.useState<ExtractionBatchSummary | null>(null);
  const [expandedWarningIds, setExpandedWarningIds] = React.useState<Record<string, boolean>>({});

  // Embedded side-by-side PDF.js bbox preview state
  const [showPdfPanel, setShowPdfPanel] = React.useState(false);
  const [previewReportId, setPreviewReportId] = React.useState<string | null>(null);
  const [previewPage, setPreviewPage] = React.useState(1);
  const [previewBbox, setPreviewBbox] = React.useState<BBox | null>(null);
  const [previewLabel, setPreviewLabel] = React.useState<string | null>(null);
  const [previewMetricId, setPreviewMetricId] = React.useState<string | null>(null);
  const [pdfBytes, setPdfBytes] = React.useState<Uint8Array | null>(null);
  const pdfCacheRef = React.useRef<Map<string, Uint8Array>>(new Map());

  // Native <dialog> edit/lock state
  const dialogRef = React.useRef<HTMLDialogElement | null>(null);
  const dialogTitleId = React.useId();
  const [editing, setEditing] = React.useState<FinancialMetric | null>(null);
  const [editVal, setEditVal] = React.useState("");
  const [editUnit, setEditUnit] = React.useState("元");
  const [editNote, setEditNote] = React.useState("");

  const loadData = React.useCallback(async () => {
    if (!company) return;
    const [rows, reps] = await Promise.all([
      apiGetFinancialMetrics(company.id, restated),
      apiListCompanyReports(company.id),
    ]);
    setMetrics(rows);
    setReports(reps);
  }, [company, restated]);

  React.useEffect(() => {
    void loadData();
  }, [loadData]);

  // Reset company-scoped UI state when switching companies
  React.useEffect(() => {
    setSelectedReportId("all");
    setExpandedWarningIds({});
    setPreviewMetricId(null);
    setProgress(null);
    setLastSummary(null);
  }, [company?.id]);

  // Subscribe to background extraction queue events
  React.useEffect(() => {
    if (!isTauri() || !company) return;
    let active = true;
    let unlistenProg: (() => void) | null = null;
    let unlistenDone: (() => void) | null = null;

    onMetricsExtractionProgress((ev) => {
      if (!active || ev.company_id !== company.id) return;
      setProgress(ev);
      if (ev.stage !== "completed" && ev.stage !== "failed") {
        setExtracting(true);
      }
    }).then((fn) => {
      unlistenProg = fn;
    });

    onMetricsExtractionFinished((summary) => {
      if (!active || summary.company_id !== company.id) return;
      setExtracting(false);
      setLastSummary(summary);
      void loadData();
      if (summary.l3_degraded_notices.length > 0) {
        toast.warning("抽取已完成（部分页面因未启用视觉模型已安全降级）");
      } else {
        toast.success(
          `AI 深度抽取完成：处理 ${summary.succeeded_reports}/${summary.total_reports} 份年报，写入 ${summary.total_metrics_saved} 条，待复核 ${summary.total_warnings} 条`,
        );
      }
    }).then((fn) => {
      unlistenDone = fn;
    });

    return () => {
      active = false;
      unlistenProg?.();
      unlistenDone?.();
    };
  }, [company, loadData]);

  // Load PDF bytes for side-by-side preview (with in-memory cache per reportId)
  React.useEffect(() => {
    if (!showPdfPanel || !previewReportId || !isTauri()) return;
    const cached = pdfCacheRef.current.get(previewReportId);
    if (cached) {
      setPdfBytes(cached);
      return;
    }
    let alive = true;
    apiReadReportPdfBytes(previewReportId)
      .then((bytes) => {
        pdfCacheRef.current.set(previewReportId, bytes);
        if (alive) setPdfBytes(bytes);
      })
      .catch((e) => {
        toast.error(`加载原表 PDF 失败：${String(e)}`);
      });
    return () => {
      alive = false;
    };
  }, [showPdfPanel, previewReportId]);

  // Sync native <dialog> open/close and fallback light-dismiss for older WebViews
  React.useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    if (editing && !dlg.open) {
      dlg.showModal();
    } else if (!editing && dlg.open) {
      dlg.close();
    }
  }, [editing]);

  React.useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg || "closedBy" in HTMLDialogElement.prototype) return;
    const outside = (e: PointerEvent) => {
      const r = dlg.getBoundingClientRect();
      return (
        e.clientX < r.left ||
        e.clientX > r.right ||
        e.clientY < r.top ||
        e.clientY > r.bottom
      );
    };
    let pressedOutside = false;
    const onDown = (e: PointerEvent) => {
      pressedOutside = outside(e);
    };
    const onUp = (e: PointerEvent) => {
      if (pressedOutside && outside(e)) setEditing(null);
    };
    dlg.addEventListener("pointerdown", onDown);
    dlg.addEventListener("pointerup", onUp);
    return () => {
      dlg.removeEventListener("pointerdown", onDown);
      dlg.removeEventListener("pointerup", onUp);
    };
  }, []);

  const openEditDialog = (m: FinancialMetric) => {
    setEditing(m);
    setEditVal(m.value_num !== null ? String(m.value_num) : "");
    setEditUnit(m.unit_scale || "元");
    setEditNote(m.human_verified ? m.check_note || "" : "人工核对原表无误并锁定");
  };

  const handleStartExtraction = async () => {
    if (!company || !isTauri()) {
      toast.error("请在桌面客户端中运行 AI 深度抽取");
      return;
    }
    setLastSummary(null);
    setExtracting(true);
    try {
      const reportArg = selectedReportId === "all" ? null : selectedReportId;
      const accepted = await apiEnqueueMetricsExtraction(company.id, reportArg);
      toast.message(`已启动后台抽取队列（共 ${accepted.total_reports} 份年报）`);
    } catch (e) {
      setExtracting(false);
      toast.error(String(e));
    }
  };

  const handleRerunChecks = async () => {
    if (!company || !isTauri()) return;
    setChecking(true);
    try {
      const report = await apiRerunAccountingChecks(company.id);
      await loadData();
      if (report.warning_count > 0) {
        toast.warning(
          `勾稽校验完成：自动通过 ${report.auto_passed_count} 条，待复核异常 ${report.warning_count} 条（已锁定 ${report.human_verified_count} 条未改动）`,
        );
      } else {
        toast.success(
          `勾稽校验全部通过：自动通过 ${report.auto_passed_count} 条，人工锁定 ${report.human_verified_count} 条`,
        );
      }
    } catch (e) {
      toast.error(String(e));
    } finally {
      setChecking(false);
    }
  };

  const handleExportXlsx = async () => {
    if (!company || !isTauri()) return;
    const outPath = await save({
      defaultPath: `${company.code}_${company.name}_财务模型.xlsx`,
      filters: [{ name: "Excel 底稿", extensions: ["xlsx"] }],
    });
    if (!outPath) return;
    try {
      const saved = await apiExportMetricsXlsx(company.id, restated, outPath);
      toast.success(`已导出带公式与最新复核结果的 Excel 底稿：${saved}`);
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleQuickLock = async (m: FinancialMetric) => {
    if (m.value_num === null) {
      openEditDialog(m);
      return;
    }
    try {
      await apiSaveVerifiedMetric({
        metricId: m.id,
        newValue: m.value_num,
        unitScale: m.unit_scale,
        verified: true,
        note: "人工一键确认并锁定",
      });
      toast.success(`已锁定 ${m.metric_label}（${m.fiscal_year}），二次抽取永不覆盖`);
      await loadData();
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleSaveEdit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!editing) return;
    const num = Number.parseFloat(editVal.replace(/,/g, "").trim());
    if (!Number.isFinite(num)) {
      toast.error("请输入有效数字");
      return;
    }
    try {
      await apiSaveVerifiedMetric({
        metricId: editing.id,
        newValue: num,
        unitScale: editUnit.trim() || editing.unit_scale,
        verified: true,
        note: editNote.trim() || "人工核对修改并锁定",
      });
      toast.success("已更新并锁定为 human_verified（重解析永不覆盖）");
      setEditing(null);
      await loadData();
    } catch (err) {
      toast.error(String(err));
    }
  };

  const handleInspectMetricSource = (m: FinancialMetric) => {
    if (!m.source_report_id || !m.source_page) {
      toast.message("该指标暂无关联 PDF 页码坐标");
      return;
    }
    setPreviewMetricId(m.id);
    setPreviewReportId(m.source_report_id);
    setPreviewPage(m.source_page);
    setPreviewBbox(m.source_bbox);
    setPreviewLabel(`${m.metric_label} ${m.fiscal_year} · P${m.source_page}`);
    setShowPdfPanel(true);
  };

  const toggleWarningExpand = (id: string) => {
    setExpandedWarningIds((prev) => ({ ...prev, [id]: !prev[id] }));
  };

  const summary = React.useMemo(() => summarizeMetricStatuses(metrics), [metrics]);
  const visibleMetrics = React.useMemo(
    () => filterMetricsByStatus(metrics, statusFilter),
    [metrics, statusFilter],
  );

  const activeStepIdx = progress ? stageStepIndex(progress.stage) : -1;
  const degradedNotice =
    progress?.l3_degraded_notice ??
    (lastSummary && lastSummary.l3_degraded_notices.length > 0
      ? lastSummary.l3_degraded_notices[0]
      : null);

  if (!company) {
    return (
      <BentoCard padding="lg" className="text-center text-sm text-[var(--fg-muted)]">
        请先在「自选与总览」中选择一家公司查看财务指标台账。
      </BentoCard>
    );
  }

  return (
    <div className="space-y-4">
      {/* Header & Action Bar */}
      <BentoCard padding="md" className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold text-[var(--fg-primary)]">
            {company.name} · 财务指标台账与复核闭环
          </h1>
          <p className="text-xs text-[var(--fg-muted)]">
            L2 三表 AI 抽取 · 自动会计勾稽校验 · L3 视觉单页兜底 · 点击任意数值右侧框选原表 · 人工锁定永不覆盖
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <select
            aria-label="选择抽取范围"
            value={selectedReportId}
            onChange={(e) => setSelectedReportId(e.target.value)}
            className="h-8 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 text-xs text-[var(--fg-primary)]"
          >
            <option value="all">全部年报（{reports.length} 份）</option>
            {reports.map((r) => (
              <option key={r.id} value={r.id}>
                {r.fiscal_year} 年报 · {r.title.slice(0, 14)}
              </option>
            ))}
          </select>

          <button
            type="button"
            disabled={extracting || reports.length === 0}
            onClick={handleStartExtraction}
            className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-[var(--status-safe)] px-3 text-xs font-semibold text-black hover:opacity-90 disabled:opacity-45"
          >
            <Sparkles className="h-3.5 w-3.5" />
            <span>{extracting ? "后台抽取中..." : "AI 深度抽取财报指标"}</span>
          </button>

          <div className="flex rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-0.5 text-xs">
            <button
              type="button"
              onClick={() => setRestated(true)}
              className={cn(
                "rounded-md px-2.5 py-1 transition-colors",
                restated
                  ? "bg-[var(--bg-surface-2)] font-medium text-[var(--fg-primary)]"
                  : "text-[var(--fg-muted)]",
              )}
            >
              最新重述口径
            </button>
            <button
              type="button"
              onClick={() => setRestated(false)}
              className={cn(
                "rounded-md px-2.5 py-1 transition-colors",
                !restated
                  ? "bg-[var(--bg-surface-2)] font-medium text-[var(--fg-primary)]"
                  : "text-[var(--fg-muted)]",
              )}
            >
              当年初报口径
            </button>
          </div>

          <button
            type="button"
            disabled={checking || metrics.length === 0}
            onClick={handleRerunChecks}
            className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--border-strong)] bg-[var(--bg-surface-2)] px-2.5 text-xs text-[var(--fg-primary)] hover:border-[var(--status-asset)] disabled:opacity-45"
          >
            <RefreshCw className="h-3.5 w-3.5" />
            {checking ? "校验中..." : "重新勾稽"}
          </button>

          <button
            type="button"
            onClick={() => setShowPdfPanel((v) => !v)}
            className={cn(
              "inline-flex h-8 items-center gap-1.5 rounded-lg border px-2.5 text-xs",
              showPdfPanel
                ? "border-[var(--status-warn)]/50 bg-[var(--status-warn-soft)] text-[var(--status-warn)]"
                : "border-[var(--border-subtle)] bg-[var(--bg-surface-2)] text-[var(--fg-secondary)]",
            )}
          >
            <Eye className="h-3.5 w-3.5" />
            原表分栏
          </button>

          <button
            type="button"
            onClick={handleExportXlsx}
            className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--status-safe)]/40 bg-[var(--status-safe-soft)] px-3 text-xs font-medium text-[var(--status-safe)]"
          >
            <Download className="h-3.5 w-3.5" />
            导出公式 .xlsx
          </button>
        </div>
      </BentoCard>

      {/* API Key Onboarding Banner when unconfigured */}
      {!hasApiKey && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--status-warn)]/40 bg-[var(--status-warn-soft)] px-4 py-2.5 text-xs text-[var(--status-warn)]">
          <div className="flex items-center gap-2">
            <KeyRound className="h-4 w-4 shrink-0" />
            <span>
              尚未配置外部 LLM API Key，AI 三表深度抽取与 L3 视觉兜底暂不可用（仍可查看 L1 基础指标与人工复核）。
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

      {/* Live Extraction Progress Card (only visible during/after an extraction job; zero idle animation) */}
      {progress && (
        <BentoCard padding="md" className="space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
            <div className="flex items-center gap-2">
              <span
                className={cn(
                  "rounded-full px-2 py-0.5 text-[10px] font-semibold",
                  progress.stage === "failed"
                    ? "bg-[var(--status-danger-soft)] text-[var(--status-danger)]"
                    : progress.stage === "completed"
                      ? "bg-[var(--status-safe-soft)] text-[var(--status-safe)]"
                      : "bg-[var(--status-asset-soft)] text-[var(--status-asset)]",
                )}
              >
                {progress.current_index}/{progress.total_reports}
              </span>
              <span className="font-medium text-[var(--fg-primary)]">{progress.message}</span>
            </div>
            <div className="flex items-center gap-3 font-mono text-[11px] text-[var(--fg-muted)] tabular-nums">
              {progress.located_pages.length > 0 && (
                <span>
                  定位页：{progress.located_pages.map((p) => `P${p}`).join(", ")}
                </span>
              )}
              <span>{progress.progress_pct}%</span>
              {!extracting && (
                <button
                  type="button"
                  aria-label="关闭进度条"
                  onClick={() => {
                    setProgress(null);
                    setLastSummary(null);
                  }}
                  className="text-[var(--fg-muted)] hover:text-[var(--fg-primary)]"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              )}
            </div>
          </div>

          <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--bg-surface-2)]">
            <div
              className={cn(
                "h-full rounded-full transition-[width] duration-200",
                progress.stage === "failed"
                  ? "bg-[var(--status-danger)]"
                  : progress.stage === "completed"
                    ? "bg-[var(--status-safe)]"
                    : "bg-[var(--status-asset)]",
              )}
              style={{ width: `${Math.max(4, Math.min(100, progress.progress_pct))}%` }}
            />
          </div>

          <div className="grid grid-cols-5 gap-2 text-[11px]">
            {EXTRACTION_STEPS.map((step, idx) => {
              const isDone =
                progress.stage === "completed" || idx < activeStepIdx;
              const isCurrent =
                progress.stage !== "completed" && idx === activeStepIdx;
              return (
                <div
                  key={step.id}
                  className={cn(
                    "flex items-center justify-center rounded-md border px-2 py-1",
                    isDone
                      ? "border-[var(--status-safe)]/30 bg-[var(--status-safe-soft)] text-[var(--status-safe)]"
                      : isCurrent
                        ? "border-[var(--status-asset)]/40 bg-[var(--status-asset-soft)] font-medium text-[var(--status-asset)]"
                        : "border-[var(--border-subtle)] bg-[var(--bg-canvas)] text-[var(--fg-muted)]",
                  )}
                >
                  {step.label}
                </div>
              );
            })}
          </div>

          {degradedNotice && (
            <div className="flex items-start gap-2 rounded-lg border border-[var(--status-warn)]/35 bg-[var(--status-warn-soft)] px-3 py-2 text-[11px] text-[var(--status-warn)]">
              <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              <span>{degradedNotice}</span>
            </div>
          )}
        </BentoCard>
      )}

      {/* Status Filter Pills */}
      <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
        <div className="flex flex-wrap items-center gap-1.5">
          {(
            [
              { id: "all", label: `全部 (${summary.total})`, tone: "neutral" },
              { id: "warning_reconcile", label: `待复核异常 (${summary.warning})`, tone: "warn" },
              { id: "human_verified", label: `已核对锁定 (${summary.verified})`, tone: "safe" },
              { id: "auto_passed", label: `自动通过 (${summary.passed})`, tone: "asset" },
            ] as const
          ).map((tab) => {
            const active = statusFilter === tab.id;
            return (
              <button
                key={tab.id}
                type="button"
                onClick={() => setStatusFilter(tab.id)}
                className={cn(
                  "rounded-full border px-3 py-1 transition-colors tabular-nums",
                  active
                    ? tab.tone === "warn"
                      ? "border-[var(--status-warn)]/50 bg-[var(--status-warn-soft)] font-medium text-[var(--status-warn)]"
                      : tab.tone === "safe"
                        ? "border-[var(--status-safe)]/50 bg-[var(--status-safe-soft)] font-medium text-[var(--status-safe)]"
                        : tab.tone === "asset"
                          ? "border-[var(--status-asset)]/50 bg-[var(--status-asset-soft)] font-medium text-[var(--status-asset)]"
                          : "border-[var(--border-strong)] bg-[var(--bg-surface-2)] font-medium text-[var(--fg-primary)]"
                    : "border-[var(--border-subtle)] bg-[var(--bg-surface-1)] text-[var(--fg-muted)] hover:text-[var(--fg-primary)]",
                )}
              >
                {tab.label}
              </button>
            );
          })}
        </div>

        <span className="text-[11px] text-[var(--fg-muted)]">
          当前口径：{restated ? "最新年报追溯重述口径" : "当年初报口径"} · 提示：点击任意指标数值即可右侧框选核对原表
        </span>
      </div>

      {/* Main Split Workspace: Metrics Table + Embedded PdfBboxViewer */}
      <div
        className={cn(
          "grid grid-cols-1 gap-4",
          showPdfPanel ? "md:grid-cols-12" : "grid-cols-1",
        )}
      >
        <div className={cn(showPdfPanel ? "md:col-span-6" : "col-span-1", "min-w-0")}>
          <BentoCard padding="none" className="overflow-hidden">
            <div
              tabIndex={0}
              role="region"
              aria-label="财务指标台账"
              className={cn(
                "overflow-auto",
                showPdfPanel ? "max-h-[calc(100vh-15rem)]" : "max-h-[calc(100vh-16rem)]",
              )}
            >
              <table className="nbt-metrics-table w-full text-left text-xs">
                <thead className="border-b border-[var(--border-subtle)] bg-[var(--bg-surface-2)] text-[11px] text-[var(--fg-muted)]">
                  <tr>
                    <th className="px-4 py-2.5 font-medium">指标 / 口径</th>
                    <th className="px-3 py-2.5 font-medium">财年 / 报告年</th>
                    <th className="px-3 py-2.5 text-right font-medium">数值（点击看原表）</th>
                    <th className="px-3 py-2.5 font-medium">溯源</th>
                    <th className="px-3 py-2.5 font-medium">校验状态</th>
                    <th className="px-3 py-2.5 text-right font-medium">操作</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[var(--border-subtle)]">
                  {visibleMetrics.length === 0 ? (
                    <tr>
                      <td colSpan={6} className="px-4 py-12 text-center text-[var(--fg-muted)]">
                        {metrics.length === 0
                          ? "暂无财务指标。先在「年报研读台」下载/导入年报，再点击上方「AI 深度抽取财报指标」。"
                          : "当前筛选条件下没有匹配的指标记录。"}
                      </td>
                    </tr>
                  ) : (
                    visibleMetrics.map((m) => {
                      const st = normalizeMetricStatus(m);
                      const isWarn = st === "warning_reconcile";
                      const isVerified = st === "human_verified";
                      const restatedRow = isRestatedMetric(m);
                      const isSelected = previewMetricId === m.id && showPdfPanel;
                      const isExpanded = !!expandedWarningIds[m.id];
                      const hasNote = Boolean(m.check_note && m.check_note.trim().length > 0);

                      return (
                        <React.Fragment key={m.id}>
                          <tr
                            className={cn(
                              "transition-colors hover:bg-[var(--bg-surface-2)]/55",
                              isWarn &&
                                "border-l-2 border-l-[var(--status-warn)] bg-[var(--status-warn-soft)]/45",
                              isSelected && "bg-[var(--status-asset-soft)]/40",
                            )}
                          >
                            <td className="px-4 py-2.5">
                              <div className="flex flex-wrap items-center gap-1.5 font-medium text-[var(--fg-primary)]">
                                <span>{m.metric_label}</span>
                                <span className="text-[10px] font-normal text-[var(--fg-muted)]">
                                  {m.unit_scale}
                                </span>
                                {restatedRow && (
                                  <span className="rounded bg-[var(--status-credit-soft)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--status-credit)]">
                                    重述({m.report_year})
                                  </span>
                                )}
                              </div>
                              <div className="mt-0.5 font-mono text-[10px] text-[var(--fg-muted)]">
                                {m.accounting_standard} · {m.currency}
                              </div>
                            </td>

                            <td className="px-3 py-2.5 font-mono tabular-nums text-[var(--fg-secondary)]">
                              {m.fiscal_year} / {m.report_year}
                            </td>

                            <td className="px-3 py-2.5 text-right">
                              <button
                                type="button"
                                onClick={() => handleInspectMetricSource(m)}
                                title={
                                  m.source_page
                                    ? `点击右侧框选 P${m.source_page} 原表`
                                    : "暂无原表页码"
                                }
                                className={cn(
                                  "rounded px-1.5 py-0.5 font-mono font-semibold tabular-nums transition-colors",
                                  m.source_report_id && m.source_page
                                    ? "text-[var(--fg-primary)] underline decoration-[var(--border-strong)] decoration-dotted underline-offset-4 hover:bg-[var(--status-warn-soft)] hover:text-[var(--status-warn)]"
                                    : "text-[var(--fg-primary)]",
                                )}
                              >
                                {formatMoneyUnit(m.value_num, m.unit_scale)}
                              </button>
                            </td>

                            <td className="px-3 py-2.5">
                              {m.source_report_id && m.source_page ? (
                                <div className="flex items-center gap-1">
                                  <button
                                    type="button"
                                    onClick={() => handleInspectMetricSource(m)}
                                    className="inline-flex items-center gap-1 rounded-full border border-[var(--border-strong)] bg-[var(--bg-surface-2)] px-2 py-0.5 text-[10px] text-[var(--status-asset)] hover:border-[var(--status-asset)]"
                                  >
                                    <Bookmark className="h-2.5 w-2.5" />
                                    P{m.source_page}
                                  </button>
                                  <button
                                    type="button"
                                    title="跳转至年报研读台"
                                    onClick={() =>
                                      onJumpToSource(
                                        m.source_report_id!,
                                        m.source_page!,
                                        m.source_bbox,
                                        `${m.metric_label} P${m.source_page}`,
                                      )
                                    }
                                    className="rounded p-0.5 text-[var(--fg-muted)] hover:text-[var(--fg-primary)]"
                                  >
                                    <ExternalLink className="h-3 w-3" />
                                  </button>
                                </div>
                              ) : (
                                <span className="text-[var(--fg-muted)]">--</span>
                              )}
                            </td>

                            <td className="px-3 py-2.5">
                              {isVerified ? (
                                <span
                                  title={m.check_note || "人工复核已锁定"}
                                  className="inline-flex items-center gap-1 rounded-full border border-[var(--status-safe)]/35 bg-[var(--status-safe-soft)] px-2 py-0.5 text-[10px] font-medium text-[var(--status-safe)]"
                                >
                                  <Lock className="h-2.5 w-2.5" /> 已核对锁定
                                </span>
                              ) : isWarn ? (
                                <button
                                  type="button"
                                  title={m.check_note || "会计勾稽异常"}
                                  onClick={() => toggleWarningExpand(m.id)}
                                  className="inline-flex items-center gap-1 rounded-full border border-[var(--status-warn)]/45 bg-[var(--status-warn-soft)] px-2 py-0.5 text-[10px] font-medium text-[var(--status-warn)] hover:opacity-85"
                                >
                                  <AlertTriangle className="h-2.5 w-2.5" />
                                  待复核
                                  {hasNote &&
                                    (isExpanded ? (
                                      <ChevronUp className="h-2.5 w-2.5" />
                                    ) : (
                                      <ChevronDown className="h-2.5 w-2.5" />
                                    ))}
                                </button>
                              ) : (
                                <span
                                  title={m.check_note || "自动勾稽校验通过"}
                                  className="inline-flex items-center gap-1 text-[11px] text-[var(--status-safe)]"
                                >
                                  <CheckCircle2 className="h-3 w-3" /> 自动通过
                                </span>
                              )}
                            </td>

                            <td className="px-3 py-2.5 text-right">
                              <div className="inline-flex items-center gap-1.5">
                                {!isVerified && (
                                  <button
                                    type="button"
                                    title="一键确认无误并锁定为 human_verified"
                                    onClick={() => void handleQuickLock(m)}
                                    className="inline-flex items-center gap-1 rounded-md border border-[var(--status-safe)]/35 bg-[var(--status-safe-soft)] px-2 py-1 text-[10px] font-medium text-[var(--status-safe)] hover:opacity-90"
                                  >
                                    <ShieldCheck className="h-3 w-3" />
                                    锁定
                                  </button>
                                )}
                                <button
                                  type="button"
                                  onClick={() => openEditDialog(m)}
                                  className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2 py-1 text-[10px] text-[var(--fg-primary)] hover:border-[var(--status-asset)]"
                                >
                                  {isVerified ? "修改" : "核对/修改"}
                                </button>
                              </div>
                            </td>
                          </tr>

                          {isWarn && isExpanded && hasNote && (
                            <tr className="border-l-2 border-l-[var(--status-warn)] bg-[var(--status-warn-soft)]/30">
                              <td colSpan={6} className="px-4 py-2 text-[11px] leading-relaxed text-[var(--status-warn)]">
                                <span className="font-semibold">勾稽异常原因：</span>
                                {m.check_note}
                              </td>
                            </tr>
                          )}
                        </React.Fragment>
                      );
                    })
                  )}
                </tbody>
              </table>
            </div>
          </BentoCard>
        </div>

        {/* Side-by-side embedded PdfBboxViewer */}
        {showPdfPanel && (
          <div className="flex min-h-0 flex-col gap-2 md:col-span-6">
            <div className="flex items-center justify-between rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-3 py-2 text-xs">
              <div className="truncate font-medium text-[var(--fg-primary)]">
                {previewLabel ? `原表核对：${previewLabel}` : "原表预览（点击左侧任意指标数值跳页框选）"}
              </div>
              <div className="flex shrink-0 items-center gap-2">
                {previewReportId && (
                  <button
                    type="button"
                    onClick={() =>
                      onJumpToSource(
                        previewReportId,
                        previewPage,
                        previewBbox,
                        previewLabel || `P${previewPage}`,
                      )
                    }
                    className="inline-flex items-center gap-1 rounded-md border border-[var(--border-subtle)] px-2 py-1 text-[11px] text-[var(--status-asset)] hover:border-[var(--status-asset)]"
                  >
                    <ExternalLink className="h-3 w-3" />
                    在研读台打开
                  </button>
                )}
                <button
                  type="button"
                  aria-label="收起原表预览"
                  onClick={() => setShowPdfPanel(false)}
                  className="rounded-md border border-[var(--border-subtle)] p-1 text-[var(--fg-muted)] hover:text-[var(--fg-primary)]"
                >
                  <PanelRightClose className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
            <div className="h-[calc(100vh-17.5rem)] min-h-[380px]">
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

      {/* Native <dialog> modal for editing and locking a metric as human_verified */}
      <dialog
        ref={dialogRef}
        aria-labelledby={dialogTitleId}
        onCancel={() => setEditing(null)}
        onClose={() => setEditing(null)}
        {...({ closedby: "any" } as Record<string, string>)}
        className="nbt-modal w-full max-w-md"
      >
        {editing && (
          <div className="space-y-4 p-5">
            <div className="flex items-start justify-between gap-2">
              <div>
                <h1 id={dialogTitleId} className="text-base font-semibold text-[var(--fg-primary)]">
                  核对并锁定指标：{editing.metric_label}
                </h1>
                <p className="mt-0.5 font-mono text-[11px] text-[var(--fg-muted)]">
                  财年 {editing.fiscal_year} / 报告年 {editing.report_year} · {editing.accounting_standard} · {editing.currency}
                </p>
              </div>
              <button
                type="button"
                aria-label="关闭弹窗"
                onClick={() => setEditing(null)}
                className="rounded-md p-1 text-[var(--fg-muted)] hover:bg-[var(--bg-surface-2)] hover:text-[var(--fg-primary)]"
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            {editing.check_note && (
              <div
                className={cn(
                  "rounded-lg border px-3 py-2 text-[11px] leading-relaxed",
                  normalizeMetricStatus(editing) === "warning_reconcile"
                    ? "border-[var(--status-warn)]/40 bg-[var(--status-warn-soft)] text-[var(--status-warn)]"
                    : "border-[var(--border-subtle)] bg-[var(--bg-canvas)] text-[var(--fg-secondary)]",
                )}
              >
                {editing.check_note}
              </div>
            )}

            <form onSubmit={handleSaveEdit} className="space-y-3 text-xs">
              <div className="grid grid-cols-3 gap-2.5">
                <div className="col-span-2">
                  <label className="text-[var(--fg-muted)]">核对数值</label>
                  <input
                    autoFocus
                    value={editVal}
                    onChange={(e) => setEditVal(e.target.value)}
                    className="mt-1 h-10 w-full rounded-lg border border-[var(--border-strong)] bg-[var(--bg-canvas)] px-3 font-mono text-sm text-[var(--fg-primary)]"
                  />
                </div>
                <div>
                  <label className="text-[var(--fg-muted)]">单位</label>
                  <select
                    value={editUnit}
                    onChange={(e) => setEditUnit(e.target.value)}
                    className="mt-1 h-10 w-full rounded-lg border border-[var(--border-strong)] bg-[var(--bg-canvas)] px-2 text-xs text-[var(--fg-primary)]"
                  >
                    {UNIT_SCALE_OPTIONS.map((u) => (
                      <option key={u} value={u}>
                        {u}
                      </option>
                    ))}
                    {!(UNIT_SCALE_OPTIONS as readonly string[]).includes(editUnit) && (
                      <option value={editUnit}>{editUnit}</option>
                    )}
                  </select>
                </div>
              </div>

              <div>
                <label className="text-[var(--fg-muted)]">复核备注</label>
                <input
                  value={editNote}
                  onChange={(e) => setEditNote(e.target.value)}
                  placeholder="例如：已核对合并资产负债表第45页"
                  className="mt-1 h-9 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-3 text-xs text-[var(--fg-primary)]"
                />
              </div>

              <div className="flex items-center justify-between pt-2">
                {editing.source_report_id && editing.source_page ? (
                  <button
                    type="button"
                    onClick={() => {
                      handleInspectMetricSource(editing);
                      setEditing(null);
                    }}
                    className="inline-flex items-center gap-1 text-[11px] text-[var(--status-asset)] hover:underline"
                  >
                    <Bookmark className="h-3 w-3" />
                    在右侧打开 P{editing.source_page} 原表
                  </button>
                ) : (
                  <span />
                )}

                <div className="flex items-center gap-2">
                  <button
                    type="button"
                    onClick={() => setEditing(null)}
                    className="h-9 rounded-lg border border-[var(--border-subtle)] px-3 text-xs text-[var(--fg-secondary)]"
                  >
                    取消
                  </button>
                  <button
                    type="submit"
                    className="inline-flex h-9 items-center gap-1.5 rounded-lg bg-[var(--status-safe)] px-4 text-xs font-semibold text-black hover:opacity-90"
                  >
                    <Lock className="h-3.5 w-3.5" />
                    保存并锁定 (human_verified)
                  </button>
                </div>
              </div>
            </form>
          </div>
        )}
      </dialog>
    </div>
  );
}
