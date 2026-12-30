export interface BBox {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface Company {
  id: string;
  market: string;
  code: string;
  name: string;
  pinyin: string;
  org_id: string | null;
  industry: string | null;
  currency: string;
  accounting_standard: string;
  in_watchlist: boolean;
  latest_price: number | null;
  latest_pe_ttm: number | null;
  latest_pb_mrq: number | null;
  total_market_cap: number | null;
  updated_at: string;
}

export type ValuationLight =
  | "extreme_undervalued"
  | "undervalued"
  | "fair"
  | "overvalued"
  | "extreme_overvalued"
  | "unknown";

export interface WatchlistItem {
  company: Company;
  pe_percentile: number | null;
  pb_percentile: number | null;
  valuation_light: ValuationLight;
  static_dividend_yield: number | null;
  ttm_dividend_yield: number | null;
  unread_events: number;
  report_count: number;
}

export interface ValuationPoint {
  trade_date: string;
  close_price: number | null;
  pe_ttm: number | null;
  pb_mrq: number | null;
  total_market_cap: number | null;
}

export interface QuantileBands {
  p10: number;
  p30: number;
  p50: number;
  p70: number;
  p90: number;
  min: number;
  max: number;
  sample_count: number;
}

export interface MetricValuationSummary {
  current: number | null;
  percentile: number | null;
  light: ValuationLight;
  light_label: string;
  bands: QuantileBands | null;
}

export interface DividendEvent {
  id: string;
  company_id: string;
  report_date: string;
  fiscal_year: number;
  plan_profile: string;
  pretax_bonus_per_10: number | null;
  per_share_rmb: number | null;
  ex_dividend_date: string | null;
  equity_record_date: string | null;
  plan_notice_date: string | null;
  assign_progress: string;
}

export interface DividendFormulaBreakdown {
  yield_type: string;
  yield_pct: number | null;
  numerator_dps: number;
  denominator_price: number | null;
  formula_text: string;
  window_label: string;
  fiscal_year: number | null;
  included_events: DividendEvent[];
}

export interface ValuationDashboard {
  company: Company;
  window: string;
  period: string;
  as_of_date: string;
  from_cache: boolean;
  warning: string | null;
  pe_summary: MetricValuationSummary;
  pb_summary: MetricValuationSummary;
  static_dividend: DividendFormulaBreakdown;
  ttm_dividend: DividendFormulaBreakdown;
  series: ValuationPoint[];
  dividends: DividendEvent[];
}

export interface MajorEvent {
  id: string;
  company_id: string;
  company_code: string | null;
  company_name: string | null;
  announcement_id: string;
  event_type: string;
  title: string;
  adjunct_url: string | null;
  announced_at: string;
  fiscal_year: number | null;
  is_read: boolean;
}

export type ReportType = "annual" | "semi_annual" | "q1" | "q3";

export interface CninfoReportCandidate {
  announcement_id: string;
  title: string;
  fiscal_year: number;
  report_type: ReportType;
  adjunct_url: string;
  download_url: string;
  announced_at: string;
  is_revised: boolean;
  already_downloaded: boolean;
  local_report_id: string | null;
}

export interface ReportRecord {
  id: string;
  company_id: string;
  market: string;
  fiscal_year: number;
  report_type: ReportType;
  title: string;
  announcement_id: string | null;
  sha256: string;
  file_path: string;
  page_count: number;
  is_revised: boolean;
  parse_status: string;
  error_message: string | null;
  indexed_at: string | null;
  created_at: string;
  chunk_count: number;
}

export interface ReportSection {
  id: string;
  report_id: string;
  section_code: string;
  title: string;
  level: number;
  start_page: number;
  end_page: number;
  is_core_chapter: boolean;
}

export interface SearchHit {
  chunk_id: number;
  report_id: string;
  report_title: string;
  fiscal_year: number;
  page_number: number;
  section_title: string | null;
  chunk_type: string;
  content: string;
  bbox: BBox;
  score: number;
  bm25_rank: number | null;
  vec_rank: number | null;
}

export interface Citation {
  label: string;
  report_id: string;
  fiscal_year: number;
  page_number: number;
  bbox: BBox;
  snippet: string;
}

export interface FinancialMetric {
  id: string;
  company_id: string;
  metric_key: string;
  metric_label: string;
  fiscal_year: number;
  report_year: number;
  accounting_standard: string;
  currency: string;
  unit_scale: string;
  value_num: number | null;
  value_text: string | null;
  source_report_id: string | null;
  source_page: number | null;
  source_bbox: BBox | null;
  check_status: string;
  check_note: string | null;
  human_verified: boolean;
  updated_at: string;
}

export interface Playbook {
  id: string;
  slug: string;
  name: string;
  category: string;
  description: string;
  prompt_template: string;
  is_builtin: boolean;
  updated_at: string;
}

export interface QaResult {
  id: string;
  mode: string;
  provider_used: string;
  answer_md: string;
  citations: Citation[];
  hits: SearchHit[];
  created_at: string;
}

export interface AppSettings {
  llm_provider: "none" | "deepseek" | "gemini_api_key" | "openai_compatible";
  llm_api_key: string;
  llm_base_url: string;
  llm_model: string;
  llm_fast_model: string;
  vision_enabled: boolean;
  vision_provider: string;
  vision_api_key: string;
  vision_base_url: string;
  vision_model: string;
  theme: "dark" | "light";
  pdf_filter: "original" | "paper" | "dark";
  updater_endpoint: string;
  onboarding_completed: boolean;
  dev_env_fallback_active: boolean;
  dev_env_fallback_provider: string;
}

export interface LlmConnectivityResult {
  ok: boolean;
  provider: string;
  model: string;
  elapsed_ms: number;
  reply_preview: string;
  key_source: string;
}

export interface ReportBatchProgressEvent {
  job_id: string;
  company_id: string;
  company_name: string;
  current_index: number;
  total: number;
  announcement_id: string;
  title: string;
  fiscal_year: number;
  report_type: string;
  stage: "downloading" | "indexing" | "skipped" | "done" | "failed" | "cancelled";
  message: string;
  local_report_id: string | null;
}

export interface ReportBatchSummary {
  job_id: string;
  company_id: string;
  company_name: string;
  total: number;
  downloaded: number;
  skipped: number;
  failed: number;
  cancelled: boolean;
  errors: string[];
}

export interface AppUpdateCheckResult {
  available: boolean;
  current_version: string;
  version: string;
  notes: string;
  pub_date: string | null;
  endpoint: string;
}

export interface AppUpdateProgressEvent {
  stage: "downloading" | "installing";
  downloaded?: number;
  total?: number | null;
  percent?: number | null;
}

export type ExtractionStage =
  | "queued"
  | "locating_pages"
  | "l2_extracting"
  | "reconciling"
  | "l3_vision"
  | "completed"
  | "failed";

export interface ExtractionProgressEvent {
  job_id: string;
  company_id: string;
  report_id: string;
  report_title: string;
  fiscal_year: number;
  current_index: number;
  total_reports: number;
  stage: ExtractionStage;
  progress_pct: number;
  message: string;
  located_pages: number[];
  metrics_saved: number;
  warnings_count: number;
  l3_pages_triggered: number[];
  l3_degraded_notice: string | null;
}

export interface ReportExtractionResult {
  report_id: string;
  fiscal_year: number;
  located_pages: number[];
  metrics_extracted: number;
  metrics_skipped_locked: number;
  auto_passed_count: number;
  warning_count: number;
  l3_vision_pages: number[];
  l3_degraded_notice: string | null;
  error: string | null;
}

export interface ExtractionBatchSummary {
  job_id: string;
  company_id: string;
  total_reports: number;
  succeeded_reports: number;
  total_metrics_saved: number;
  total_warnings: number;
  l3_degraded_notices: string[];
  results: ReportExtractionResult[];
}

export interface ExtractionJobAccepted {
  job_id: string;
  company_id: string;
  report_ids: string[];
  total_reports: number;
}

export interface ReconciliationIssue {
  metric_id: string;
  metric_key: string;
  metric_label: string;
  fiscal_year: number;
  report_year: number;
  source_page: number | null;
  rule: string;
  severity: "severe" | "warning";
  message: string;
}

export interface ReconciliationReport {
  checked_count: number;
  auto_passed_count: number;
  warning_count: number;
  human_verified_count: number;
  severe_failed_pages: number[];
  issues: ReconciliationIssue[];
}

export interface EmbedderStatus {
  available: boolean;
  model_id: string;
  model_path: string | null;
  tokenizer_path: string | null;
  pdfium_path: string | null;
  pdfium_available: boolean;
  dim: number;
  message: string;
}

export interface MarketRefreshResult {
  company: Company;
  valuation_rows_saved: number;
  dividend_rows_saved: number;
  new_events_saved: number;
  from_cache: boolean;
  warnings: string[];
}

export interface FinpackSummary {
  company_code: string;
  company_name: string;
  report_count: number;
  chunk_count: number;
  embedding_count: number;
  metric_count: number;
  path: string;
}

export type SearchScope = "narrative" | "core_chapters" | "financial_report" | "all";

export interface ReportEmbeddingProgressEvent {
  report_id: string;
  company_id: string;
  title: string;
  done_chunks: number;
  total_chunks: number;
  stage: "embedding" | "done" | "failed";
  provider: string;
  message: string;
}

// ============================================================================
// Phase 2 Shared Types: Hebbia-style Matrix Research Workbench
// ============================================================================

export type MatrixScopeHint = "auto" | "narrative" | "all" | "core_chapters" | "financial_report";

export interface MatrixColumn {
  col_key: string;
  label: string;
  question: string;
  scope_hint?: MatrixScopeHint | null;
}

export interface MatrixRowDescriptor {
  row_key: string;
  report_id: string;
  company_id: string;
  company_code: string;
  company_name: string;
  fiscal_year: number;
  report_type: ReportType | string;
  report_title: string;
}

export interface MatrixTemplate {
  id: string;
  slug: string;
  name: string;
  description: string;
  columns: MatrixColumn[];
  is_builtin: boolean;
  updated_at: string;
}

export type MatrixCellStatus = "pending" | "running" | "done" | "failed" | "empty";

export interface MatrixCell {
  id: string;
  run_id: string;
  row_key: string;
  col_key: string;
  report_id: string;
  company_id: string;
  fiscal_year: number;
  scope_used: string;
  status: MatrixCellStatus;
  answer_summary: string;
  answer_detail: string;
  source_report_id: string | null;
  source_page: number | null;
  source_bbox: BBox | null;
  source_snippet: string | null;
  citations: Citation[];
  provider_used: string | null;
  error_message: string | null;
  updated_at: string;
}

export type MatrixRowMode = "single_company_years" | "multi_company_year";

export interface MatrixRun {
  id: string;
  title: string;
  row_mode: MatrixRowMode | string;
  template_id: string | null;
  company_id: string | null;
  fiscal_year: number | null;
  columns: MatrixColumn[];
  rows: MatrixRowDescriptor[];
  status: "running" | "completed" | "failed" | "cancelled" | string;
  total_cells: number;
  completed_cells: number;
  created_at: string;
  updated_at: string;
}

export interface MatrixRunDetail {
  run: MatrixRun;
  cells: MatrixCell[];
}

export interface MatrixStartRequest {
  title?: string | null;
  row_mode: MatrixRowMode;
  template_id?: string | null;
  company_id?: string | null;
  fiscal_year?: number | null;
  report_ids: string[];
  columns: MatrixColumn[];
}

export interface MatrixCellProgressEvent {
  run_id: string;
  cell: MatrixCell;
  completed_cells: number;
  total_cells: number;
  run_status: string;
}

export interface MatrixRunFinishedEvent {
  run_id: string;
  status: string;
  completed_cells: number;
  total_cells: number;
  failed_cells: number;
  message: string;
}

export interface MatrixReportOption {
  report_id: string;
  company_id: string;
  company_code: string;
  company_name: string;
  fiscal_year: number;
  report_type: ReportType | string;
  title: string;
  page_count: number;
  chunk_count: number;
}

// ============================================================================
// Phase 2 Shared Types: Narrative Red/Green Diff & Management Promise Audits
// ============================================================================

export interface DiffToken {
  op: "equal" | "insert" | "delete" | string;
  text: string;
}

export type ParagraphChangeType = "unchanged" | "added" | "removed" | "modified";

export interface ParagraphDiffItem {
  id: string;
  change_type: ParagraphChangeType;
  similarity: number;
  base_text: string | null;
  target_text: string | null;
  base_page: number | null;
  base_bbox: BBox | null;
  target_page: number | null;
  target_bbox: BBox | null;
  inline_tokens: DiffToken[];
}

export interface SectionDiffGroup {
  section_key: string;
  section_title: string;
  base_section_title: string | null;
  target_section_title: string | null;
  base_pages: [number, number] | null;
  target_pages: [number, number] | null;
  is_narrative: boolean;
  added_count: number;
  removed_count: number;
  modified_count: number;
  unchanged_count: number;
  paragraphs: ParagraphDiffItem[];
}

export interface ReportDiffResult {
  company_id: string;
  base_report_id: string;
  target_report_id: string;
  base_fiscal_year: number;
  target_fiscal_year: number;
  base_title: string;
  target_title: string;
  total_added: number;
  total_removed: number;
  total_modified: number;
  total_unchanged: number;
  sections: SectionDiffGroup[];
}

export interface PromiseMetricSnapshot {
  metric_key: string;
  metric_label: string;
  base_value: number | null;
  target_value: number | null;
  unit_scale: string;
  yoy_pct: number | null;
  human_verified: boolean;
}

export type PromiseAuditStatus = "fulfilled" | "partial" | "unfulfilled" | "scope_changed";
export type PromiseCategory =
  | "revenue"
  | "production"
  | "capex"
  | "new_business"
  | "dividend"
  | "other";

export interface PromiseAuditRecord {
  id: string;
  company_id: string;
  base_report_id: string;
  target_report_id: string;
  base_fiscal_year: number;
  target_fiscal_year: number;
  category: PromiseCategory | string;
  promise_title: string;
  promise_text: string;
  target_metric_hint: string | null;
  actual_result_text: string;
  metric_snapshots: PromiseMetricSnapshot[];
  status: PromiseAuditStatus | string;
  verdict_reason: string;
  base_source_page: number | null;
  base_source_bbox: BBox | null;
  base_source_snippet: string | null;
  target_source_page: number | null;
  target_source_bbox: BBox | null;
  target_source_snippet: string | null;
  provider_used: string | null;
  created_at: string;
  updated_at: string;
}

export interface PromiseAuditRunResult {
  company_id: string;
  base_report_id: string;
  target_report_id: string;
  base_fiscal_year: number;
  target_fiscal_year: number;
  provider_used: string;
  items: PromiseAuditRecord[];
  warning: string | null;
}

// ============================================================================
// Phase 2.5 Shared Types: Built-in Read-Only Investment Research Agent
// ============================================================================

export interface AgentToolCallTrace {
  call_id: string;
  tool_name: string;
  arguments_json: string;
  status: "running" | "ok" | "error" | string;
  elapsed_ms: number;
  result_summary: string;
}

export type AgentScopeMode = "company" | "global";

export interface AgentSession {
  id: string;
  title: string;
  scope_mode: AgentScopeMode | string;
  company_id: string | null;
  company_name: string | null;
  status: "idle" | "running" | "completed" | "cancelled" | "failed" | string;
  message_count: number;
  has_compacted_summary: boolean;
  total_prompt_tokens: number;
  total_cached_tokens: number;
  created_at: string;
  updated_at: string;
}

export interface AgentMessage {
  id: string;
  session_id: string;
  role: "user" | "assistant" | string;
  content_md: string;
  skill_slug: string | null;
  tool_calls: AgentToolCallTrace[];
  citations: Citation[];
  provider_used: string | null;
  status: "running" | "done" | "cancelled" | "failed" | string;
  error_message: string | null;
  prompt_tokens: number;
  cached_tokens: number;
  completion_tokens: number;
  created_at: string;
  updated_at: string;
}

export interface AgentSendRequest {
  session_id?: string | null;
  scope_mode: AgentScopeMode;
  company_id?: string | null;
  report_id?: string | null;
  message: string;
  skill_slug?: string | null;
}

export interface AgentSendAccepted {
  session: AgentSession;
  user_message: AgentMessage;
  assistant_message: AgentMessage;
}

export interface AgentStepEvent {
  session_id: string;
  message_id: string;
  stage: "thinking" | "tool_call" | "tool_result" | "done" | "cancelled" | "failed" | string;
  step_index: number;
  label: string;
  tool_trace: AgentToolCallTrace | null;
  assistant_message: AgentMessage | null;
}

export interface AgentRunFinishedEvent {
  session_id: string;
  session_title: string;
  message_id: string;
  status: "done" | "cancelled" | "failed" | string;
  citation_count: number;
  tool_count: number;
  provider_used: string;
  summary: string;
}

export interface AgentSkillDoc {
  title: string;
  version: string;
  mode: string;
  allowed_tools: string[];
  forbidden_actions: string[];
  markdown: string;
}

// ============================================================================
// Phase 2.6 Shared Types: API Balance & Local Token/Cost Ledger
// ============================================================================

export interface ApiBalanceItem {
  currency: string;
  total_balance: number;
  granted_balance: number;
  topped_up_balance: number;
}

export interface ApiBalanceSnapshot {
  supported: boolean;
  provider: string;
  source_label: string;
  is_available: boolean | null;
  currency: string;
  total_balance: number | null;
  granted_balance: number | null;
  topped_up_balance: number | null;
  total_quota: number | null;
  used_quota: number | null;
  balances: ApiBalanceItem[];
  fetched_at: string;
  note: string | null;
}

export interface ApiUsageBucket {
  call_count: number;
  prompt_tokens: number;
  cached_tokens: number;
  cache_miss_tokens: number;
  completion_tokens: number;
  estimated_cost_cny: number;
  cache_saved_cny: number;
}

export interface ApiUsageModuleBreakdown {
  module: string;
  label: string;
  call_count: number;
  total_tokens: number;
  cached_tokens: number;
  estimated_cost_cny: number;
  cache_saved_cny: number;
}

export interface ApiUsageLogItem {
  id: string;
  module: string;
  module_label: string;
  provider: string;
  model: string;
  prompt_tokens: number;
  cached_tokens: number;
  cache_miss_tokens: number;
  completion_tokens: number;
  is_off_peak: boolean;
  estimated_cost_cny: number;
  cache_saved_cny: number;
  created_at: string;
}

export interface ApiUsageDashboard {
  today: ApiUsageBucket;
  month: ApiUsageBucket;
  all_time: ApiUsageBucket;
  by_module: ApiUsageModuleBreakdown[];
  recent_logs: ApiUsageLogItem[];
  is_currently_off_peak: boolean;
  pricing_tier_label: string;
  pricing_note: string;
}
