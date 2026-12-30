import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  AgentMessage,
  AgentRunFinishedEvent,
  AgentSendAccepted,
  AgentSendRequest,
  AgentSession,
  AgentSkillDoc,
  AgentStepEvent,
  ApiBalanceSnapshot,
  ApiUsageDashboard,
  AppSettings,
  AppUpdateCheckResult,
  AppUpdateProgressEvent,
  CninfoReportCandidate,
  Company,
  EmbedderStatus,
  ExtractionBatchSummary,
  ExtractionJobAccepted,
  ExtractionProgressEvent,
  FinancialMetric,
  FinpackSummary,
  LlmConnectivityResult,
  MajorEvent,
  MarketRefreshResult,
  MatrixCell,
  MatrixCellProgressEvent,
  MatrixReportOption,
  MatrixRun,
  MatrixRunDetail,
  MatrixRunFinishedEvent,
  MatrixStartRequest,
  MatrixTemplate,
  Playbook,
  PromiseAuditRecord,
  PromiseAuditRunResult,
  QaResult,
  ReconciliationReport,
  ReportBatchProgressEvent,
  ReportBatchSummary,
  ReportDiffResult,
  ReportRecord,
  ReportSection,
  SearchHit,
  ValuationDashboard,
  WatchlistItem,
} from "./types";

export const isTauri = () =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export async function apiSearchStocks(query: string, syncOnline = false): Promise<Company[]> {
  if (!isTauri()) return [];
  return invoke("search_stocks", { query, syncOnline });
}

export async function apiListWatchlist(): Promise<WatchlistItem[]> {
  if (!isTauri()) return [];
  return invoke("list_watchlist");
}

export async function apiAddToWatchlist(
  code: string,
  name?: string,
  orgId?: string | null,
): Promise<Company> {
  return invoke("add_to_watchlist", { code, name, orgId });
}

export async function apiRemoveFromWatchlist(companyId: string): Promise<void> {
  return invoke("remove_from_watchlist", { companyId });
}

export async function apiRefreshMarketData(companyId: string): Promise<MarketRefreshResult> {
  return invoke("refresh_company_market_data", { companyId });
}

export async function apiGetValuationDashboard(
  companyId: string,
  window: string,
  period: string,
): Promise<ValuationDashboard> {
  return invoke("get_valuation_dashboard", { companyId, window, period });
}

export async function apiListMajorEvents(companyId?: string | null): Promise<MajorEvent[]> {
  if (!isTauri()) return [];
  return invoke("list_major_events", { companyId: companyId ?? null });
}

export async function apiMarkEventRead(eventId: string): Promise<void> {
  return invoke("mark_event_read", { eventId });
}

export async function apiMarkAllEventsRead(companyId?: string | null): Promise<number> {
  return invoke("mark_all_events_read", { companyId: companyId ?? null });
}

export async function apiFetchCninfoReports(
  companyId: string,
  reportTypes?: string[],
): Promise<CninfoReportCandidate[]> {
  return invoke("fetch_cninfo_reports", {
    companyId,
    reportTypes: reportTypes && reportTypes.length > 0 ? reportTypes : null,
  });
}

export async function apiDownloadAndIndexReport(
  companyId: string,
  candidate: CninfoReportCandidate,
): Promise<ReportRecord> {
  return invoke("download_and_index_report", { companyId, candidate });
}

export async function apiStartBatchReportDownload(
  companyId: string,
  candidates: CninfoReportCandidate[],
): Promise<{ job_id: string; total: number }> {
  return invoke("start_batch_report_download", { companyId, candidates });
}

export async function apiCancelBatchReportDownload(): Promise<void> {
  return invoke("cancel_batch_report_download");
}

export async function onReportBatchProgress(
  handler: (event: ReportBatchProgressEvent) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  return listen<ReportBatchProgressEvent>("report-batch-progress", (e) => {
    handler(e.payload);
  });
}

export async function onReportBatchFinished(
  handler: (summary: ReportBatchSummary) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  return listen<ReportBatchSummary>("report-batch-finished", (e) => {
    handler(e.payload);
  });
}

export async function apiImportLocalPdf(
  companyId: string,
  sourcePath: string,
  fiscalYear: number,
  title?: string,
): Promise<ReportRecord> {
  return invoke("import_local_pdf", { companyId, sourcePath, fiscalYear, title });
}

export async function apiListCompanyReports(companyId: string): Promise<ReportRecord[]> {
  if (!isTauri()) return [];
  return invoke("list_company_reports", { companyId });
}

export async function apiGetReportSections(reportId: string): Promise<ReportSection[]> {
  return invoke("get_report_sections", { reportId });
}

export async function apiReadReportPdfBytes(reportId: string): Promise<Uint8Array> {
  const res = await invoke<ArrayBuffer | number[]>("read_report_pdf_bytes", { reportId });
  if (res instanceof ArrayBuffer) {
    return new Uint8Array(res);
  }
  return new Uint8Array(res);
}

export async function apiHybridSearchReports(params: {
  query: string;
  companyId?: string | null;
  reportId?: string | null;
  coreChaptersOnly?: boolean;
  scope?: import("./types").SearchScope;
  topK?: number;
}): Promise<SearchHit[]> {
  return invoke("hybrid_search_reports", params);
}

export async function apiRunPlaybookOrQa(params: {
  companyId?: string | null;
  reportId?: string | null;
  question: string;
  playbookSlug?: string | null;
  coreChaptersOnly?: boolean;
  scope?: import("./types").SearchScope;
}): Promise<QaResult> {
  return invoke("run_playbook_or_qa", params);
}

export async function apiListPlaybooks(): Promise<Playbook[]> {
  if (!isTauri()) return [];
  return invoke("list_playbooks");
}

export async function apiGetEmbedderStatus(): Promise<EmbedderStatus> {
  if (!isTauri()) {
    return {
      available: false,
      model_id: "multilingual-e5-small-int8",
      model_path: null,
      tokenizer_path: null,
      pdfium_path: null,
      pdfium_available: false,
      dim: 384,
      message: "浏览器预览模式（请运行桌面客户端）",
    };
  }
  return invoke("get_embedder_status");
}

export async function apiTestLocalEmbedding(sampleText: string): Promise<{
  dim: number;
  elapsed_ms: number;
  provider?: string;
  preview: number[];
}> {
  return invoke("test_local_embedding", { sampleText });
}

export async function apiGetFinancialMetrics(
  companyId: string,
  restated: boolean,
): Promise<FinancialMetric[]> {
  if (!isTauri()) return [];
  return invoke("get_financial_metrics", { companyId, restated });
}

export async function apiSaveVerifiedMetric(params: {
  metricId: string;
  newValue: number;
  unitScale?: string;
  verified: boolean;
  note?: string;
}): Promise<FinancialMetric> {
  return invoke("save_verified_metric", params);
}

export async function apiEnqueueMetricsExtraction(
  companyId: string,
  reportId?: string | null,
): Promise<ExtractionJobAccepted> {
  return invoke("enqueue_metrics_extraction", {
    companyId,
    reportId: reportId ?? null,
  });
}

export async function apiRerunAccountingChecks(
  companyId: string,
): Promise<ReconciliationReport> {
  return invoke("rerun_accounting_checks", { companyId });
}

export async function onMetricsExtractionProgress(
  handler: (event: ExtractionProgressEvent) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  return listen<ExtractionProgressEvent>("metrics-extraction-progress", (e) => {
    handler(e.payload);
  });
}

export async function onMetricsExtractionFinished(
  handler: (summary: ExtractionBatchSummary) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  return listen<ExtractionBatchSummary>("metrics-extraction-finished", (e) => {
    handler(e.payload);
  });
}

export async function apiExportMetricsXlsx(
  companyId: string,
  restated: boolean,
  outPath: string,
): Promise<string> {
  return invoke("export_metrics_xlsx", { companyId, restated, outPath });
}

export async function apiExportCompanyFinpack(
  companyId: string,
  outPath: string,
): Promise<FinpackSummary> {
  return invoke("export_company_finpack", { companyId, outPath });
}

export async function apiImportCompanyFinpack(finpackPath: string): Promise<FinpackSummary> {
  return invoke("import_company_finpack", { finpackPath });
}

export async function apiTestLlmConnection(
  settings: AppSettings,
): Promise<LlmConnectivityResult> {
  return invoke("test_llm_connection", { settings });
}

export async function apiGetApiUsageDashboard(): Promise<ApiUsageDashboard> {
  if (!isTauri()) {
    const empty = {
      call_count: 0,
      prompt_tokens: 0,
      cached_tokens: 0,
      cache_miss_tokens: 0,
      completion_tokens: 0,
      estimated_cost_cny: 0,
      cache_saved_cny: 0,
    };
    return {
      today: empty,
      month: empty,
      all_time: empty,
      by_module: [],
      recent_logs: [],
      is_currently_off_peak: true,
      pricing_tier_label: "空闲时段（DeepSeek 5折优惠）",
      pricing_note: "",
    };
  }
  return invoke("get_api_usage_dashboard");
}

export async function apiFetchApiBalance(
  settingsOverride?: AppSettings | null,
): Promise<ApiBalanceSnapshot> {
  return invoke("fetch_api_balance", {
    settingsOverride: settingsOverride ?? null,
  });
}

export async function apiClearApiUsageLogs(): Promise<void> {
  return invoke("clear_api_usage_logs");
}

export async function apiGetAppSettings(): Promise<AppSettings> {
  if (!isTauri()) {
    return {
      llm_provider: "none",
      llm_api_key: "",
      llm_base_url: "https://api.deepseek.com/v1",
      llm_model: "deepseek-flash",
      llm_fast_model: "deepseek-flash",
      vision_enabled: false,
      vision_provider: "",
      vision_api_key: "",
      vision_base_url: "",
      vision_model: "",
      theme: "dark",
      pdf_filter: "original",
      updater_endpoint: "",
      onboarding_completed: false,
      dev_env_fallback_active: false,
      dev_env_fallback_provider: "",
    };
  }
  return invoke("get_app_settings");
}

export async function apiSaveAppSettings(settings: AppSettings): Promise<AppSettings> {
  return invoke("save_app_settings", { settings });
}

export async function apiGetMcpConfigSnippet(): Promise<string> {
  if (!isTauri()) return "{}";
  return invoke("get_mcp_config_snippet");
}

export async function apiCheckAppUpdate(
  endpointOverride?: string | null,
): Promise<AppUpdateCheckResult> {
  return invoke("check_app_update", {
    endpointOverride: endpointOverride?.trim() || null,
  });
}

export async function apiInstallAppUpdate(): Promise<void> {
  return invoke("install_app_update");
}

export async function onAppUpdateProgress(
  handler: (event: AppUpdateProgressEvent) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  return listen<AppUpdateProgressEvent>("app-update-progress", (e) => {
    handler(e.payload);
  });
}

export async function onReportEmbeddingProgress(
  handler: (event: import("./types").ReportEmbeddingProgressEvent) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  return listen<import("./types").ReportEmbeddingProgressEvent>("report-embed-progress", (e) => {
    handler(e.payload);
  });
}

// ============================================================================
// Phase 2 IPC Wrappers: Matrix Workbench
// ============================================================================

export async function apiListMatrixTemplates(): Promise<MatrixTemplate[]> {
  if (!isTauri()) return [];
  return invoke("list_matrix_templates");
}

export async function apiSaveMatrixTemplate(template: MatrixTemplate): Promise<MatrixTemplate> {
  return invoke("save_matrix_template", { template });
}

export async function apiDeleteMatrixTemplate(templateId: string): Promise<void> {
  return invoke("delete_matrix_template", { templateId });
}

export async function apiListMatrixReportOptions(): Promise<MatrixReportOption[]> {
  if (!isTauri()) return [];
  return invoke("list_matrix_report_options");
}

export async function apiListMatrixRuns(limit = 20): Promise<MatrixRun[]> {
  if (!isTauri()) return [];
  return invoke("list_matrix_runs", { limit });
}

export async function apiGetMatrixRunDetail(runId: string): Promise<MatrixRunDetail | null> {
  if (!isTauri()) return null;
  return invoke("get_matrix_run_detail", { runId });
}

export async function apiDeleteMatrixRun(runId: string): Promise<void> {
  return invoke("delete_matrix_run", { runId });
}

export async function apiStartMatrixRun(request: MatrixStartRequest): Promise<MatrixRunDetail> {
  return invoke("start_matrix_run", { request });
}

export async function apiRetryMatrixCell(
  runId: string,
  rowKey: string,
  colKey: string,
): Promise<MatrixCell> {
  return invoke("retry_matrix_cell", { runId, rowKey, colKey });
}

export async function apiExportMatrixXlsx(runId: string, outPath: string): Promise<string> {
  return invoke("export_matrix_xlsx", { runId, outPath });
}

export async function onMatrixCellProgress(
  handler: (event: MatrixCellProgressEvent) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  return listen<MatrixCellProgressEvent>("matrix-cell-progress", (e) => {
    handler(e.payload);
  });
}

export async function onMatrixRunFinished(
  handler: (event: MatrixRunFinishedEvent) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  return listen<MatrixRunFinishedEvent>("matrix-run-finished", (e) => {
    handler(e.payload);
  });
}

// ============================================================================
// Phase 2 IPC Wrappers: Narrative Red/Green Diff & Management Promise Audits
// ============================================================================

export async function apiComputeReportSectionDiff(
  baseReportId: string,
  targetReportId: string,
  narrativeOnly = true,
): Promise<ReportDiffResult> {
  return invoke("compute_report_section_diff", {
    baseReportId,
    targetReportId,
    narrativeOnly,
  });
}

export async function apiListPromiseAudits(
  companyId: string,
  baseReportId?: string | null,
  targetReportId?: string | null,
): Promise<PromiseAuditRecord[]> {
  if (!isTauri()) return [];
  return invoke("list_promise_audits", {
    companyId,
    baseReportId: baseReportId ?? null,
    targetReportId: targetReportId ?? null,
  });
}

export async function apiRunPromiseAudit(
  companyId: string,
  baseReportId: string,
  targetReportId: string,
): Promise<PromiseAuditRunResult> {
  return invoke("run_promise_audit", {
    companyId,
    baseReportId,
    targetReportId,
  });
}

export async function apiDeletePromiseAudit(auditId: string): Promise<void> {
  return invoke("delete_promise_audit", { auditId });
}

// ============================================================================
// Phase 2.5 IPC Wrappers: Built-in Read-Only Investment Research Agent
// ============================================================================

export async function apiGetAgentSkillDoc(): Promise<AgentSkillDoc> {
  if (!isTauri()) {
    return {
      title: "年报通 · 内置纯只读投研智能体守则",
      version: "0.3.0",
      mode: "read_only",
      allowed_tools: [
        "list_companies",
        "get_report_outline",
        "get_valuation_and_dividends",
        "search_annual_reports",
        "query_financial_metrics",
        "read_report_page",
        "query_matrix_runs",
        "query_promise_audits",
      ],
      forbidden_actions: [
        "禁止修改任何软件设置与 API Key",
        "禁止增删自选股、下载/删除文件或执行 Shell 命令",
        "禁止覆盖任何 human_verified 财务指标",
      ],
      markdown: "请在桌面端查看完整 AGENT_SKILL.md。",
    };
  }
  return invoke("get_agent_skill_doc");
}

export async function apiListAgentSessions(limit = 30): Promise<AgentSession[]> {
  if (!isTauri()) return [];
  return invoke("list_agent_sessions", { limit });
}

export async function apiCreateAgentSession(
  scopeMode: "company" | "global",
  companyId?: string | null,
  title?: string | null,
): Promise<AgentSession> {
  return invoke("create_agent_session", {
    title: title ?? null,
    scopeMode,
    companyId: companyId ?? null,
  });
}

export async function apiDeleteAgentSession(sessionId: string): Promise<void> {
  return invoke("delete_agent_session", { sessionId });
}

export async function apiGetAgentSessionMessages(sessionId: string): Promise<AgentMessage[]> {
  if (!isTauri()) return [];
  return invoke("get_agent_session_messages", { sessionId });
}

export async function apiSendAgentMessage(
  request: AgentSendRequest,
): Promise<AgentSendAccepted> {
  return invoke("send_agent_message", { request });
}

export async function apiStopAgentRun(sessionId: string): Promise<boolean> {
  if (!isTauri()) return false;
  return invoke("stop_agent_run", { sessionId });
}

export async function apiRenameAgentSession(
  sessionId: string,
  newTitle: string,
): Promise<AgentSession> {
  return invoke("rename_agent_session", { sessionId, newTitle });
}

export async function apiCompactAgentSession(sessionId: string): Promise<AgentSession> {
  return invoke("compact_agent_session", { sessionId });
}

export async function apiExportAgentSessionMarkdown(
  sessionId: string,
  outPath: string,
): Promise<string> {
  return invoke("export_agent_session_markdown", { sessionId, outPath });
}

export async function onAgentStepEvent(
  handler: (event: AgentStepEvent) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  return listen<AgentStepEvent>("agent-step-event", (e) => {
    handler(e.payload);
  });
}

export async function onAgentRunFinished(
  handler: (event: AgentRunFinishedEvent) => void,
): Promise<() => void> {
  if (!isTauri()) return () => {};
  return listen<AgentRunFinishedEvent>("agent-run-finished", (e) => {
    handler(e.payload);
  });
}
