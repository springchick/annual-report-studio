use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Default for BBox {
    fn default() -> Self {
        Self {
            x: 0.05,
            y: 0.05,
            w: 0.9,
            h: 0.08,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Company {
    pub id: String,
    pub market: String,
    pub code: String,
    pub name: String,
    pub pinyin: String,
    pub org_id: Option<String>,
    pub industry: Option<String>,
    pub currency: String,
    pub accounting_standard: String,
    pub in_watchlist: bool,
    pub latest_price: Option<f64>,
    pub latest_pe_ttm: Option<f64>,
    pub latest_pb_mrq: Option<f64>,
    pub total_market_cap: Option<f64>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchlistItem {
    pub company: Company,
    pub pe_percentile: Option<f64>,
    pub pb_percentile: Option<f64>,
    pub valuation_light: ValuationLight,
    pub static_dividend_yield: Option<f64>,
    pub ttm_dividend_yield: Option<f64>,
    pub unread_events: i64,
    pub report_count: i64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ValuationLight {
    ExtremeUndervalued,
    Undervalued,
    Fair,
    Overvalued,
    ExtremeOvervalued,
    Unknown,
}

impl ValuationLight {
    pub fn from_percentile(pct: Option<f64>) -> Self {
        match pct {
            None => Self::Unknown,
            Some(p) if p < 10.0 => Self::ExtremeUndervalued,
            Some(p) if p < 30.0 => Self::Undervalued,
            Some(p) if p <= 70.0 => Self::Fair,
            Some(p) if p <= 90.0 => Self::Overvalued,
            Some(_) => Self::ExtremeOvervalued,
        }
    }

    pub fn label_zh(&self) -> &'static str {
        match self {
            Self::ExtremeUndervalued => "极度低估",
            Self::Undervalued => "低估",
            Self::Fair => "正常",
            Self::Overvalued => "高估",
            Self::ExtremeOvervalued => "极度高估",
            Self::Unknown => "待拉取",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValuationPoint {
    pub trade_date: String,
    pub close_price: Option<f64>,
    pub pe_ttm: Option<f64>,
    pub pb_mrq: Option<f64>,
    pub total_market_cap: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuantileBands {
    pub p10: f64,
    pub p30: f64,
    pub p50: f64,
    pub p70: f64,
    pub p90: f64,
    pub min: f64,
    pub max: f64,
    pub sample_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricValuationSummary {
    pub current: Option<f64>,
    pub percentile: Option<f64>,
    pub light: ValuationLight,
    pub light_label: String,
    pub bands: Option<QuantileBands>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DividendEvent {
    pub id: String,
    pub company_id: String,
    pub report_date: String,
    pub fiscal_year: i32,
    pub plan_profile: String,
    pub pretax_bonus_per_10: Option<f64>,
    pub per_share_rmb: Option<f64>,
    pub ex_dividend_date: Option<String>,
    pub equity_record_date: Option<String>,
    pub plan_notice_date: Option<String>,
    pub assign_progress: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DividendFormulaBreakdown {
    pub yield_type: String,
    pub yield_pct: Option<f64>,
    pub numerator_dps: f64,
    pub denominator_price: Option<f64>,
    pub formula_text: String,
    pub window_label: String,
    pub fiscal_year: Option<i32>,
    pub included_events: Vec<DividendEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValuationDashboard {
    pub company: Company,
    pub window: String,
    pub period: String,
    pub as_of_date: String,
    pub from_cache: bool,
    pub warning: Option<String>,
    pub pe_summary: MetricValuationSummary,
    pub pb_summary: MetricValuationSummary,
    pub static_dividend: DividendFormulaBreakdown,
    pub ttm_dividend: DividendFormulaBreakdown,
    pub series: Vec<ValuationPoint>,
    pub dividends: Vec<DividendEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MajorEvent {
    pub id: String,
    pub company_id: String,
    pub company_code: Option<String>,
    pub company_name: Option<String>,
    pub announcement_id: String,
    pub event_type: String,
    pub title: String,
    pub adjunct_url: Option<String>,
    pub announced_at: String,
    pub fiscal_year: Option<i32>,
    pub is_read: bool,
}

fn default_report_type() -> String {
    "annual".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CninfoReportCandidate {
    pub announcement_id: String,
    pub title: String,
    pub fiscal_year: i32,
    #[serde(default = "default_report_type")]
    pub report_type: String,
    pub adjunct_url: String,
    pub download_url: String,
    pub announced_at: String,
    pub is_revised: bool,
    pub already_downloaded: bool,
    pub local_report_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportRecord {
    pub id: String,
    pub company_id: String,
    pub market: String,
    pub fiscal_year: i32,
    #[serde(default = "default_report_type")]
    pub report_type: String,
    pub title: String,
    pub announcement_id: Option<String>,
    pub sha256: String,
    pub file_path: String,
    pub page_count: i32,
    pub is_revised: bool,
    pub parse_status: String,
    pub error_message: Option<String>,
    pub indexed_at: Option<String>,
    pub created_at: String,
    pub chunk_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportSection {
    pub id: String,
    pub report_id: String,
    pub section_code: String,
    pub title: String,
    pub level: i32,
    pub start_page: i32,
    pub end_page: i32,
    pub is_core_chapter: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportChunk {
    pub id: i64,
    pub report_id: String,
    pub page_number: i32,
    pub chunk_index: i32,
    pub section_id: Option<String>,
    pub chunk_type: String,
    pub content: String,
    pub bbox: BBox,
    pub token_count: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub chunk_id: i64,
    pub report_id: String,
    pub report_title: String,
    pub fiscal_year: i32,
    pub page_number: i32,
    pub section_title: Option<String>,
    pub chunk_type: String,
    pub content: String,
    pub bbox: BBox,
    pub score: f64,
    pub bm25_rank: Option<usize>,
    pub vec_rank: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Citation {
    pub label: String,
    pub report_id: String,
    pub fiscal_year: i32,
    pub page_number: i32,
    pub bbox: BBox,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FinancialMetric {
    pub id: String,
    pub company_id: String,
    pub metric_key: String,
    pub metric_label: String,
    pub fiscal_year: i32,
    pub report_year: i32,
    pub accounting_standard: String,
    pub currency: String,
    pub unit_scale: String,
    pub value_num: Option<f64>,
    pub value_text: Option<String>,
    pub source_report_id: Option<String>,
    pub source_page: Option<i32>,
    pub source_bbox: Option<BBox>,
    pub check_status: String,
    pub check_note: Option<String>,
    pub human_verified: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Playbook {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub prompt_template: String,
    pub is_builtin: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QaResult {
    pub id: String,
    pub mode: String,
    pub provider_used: String,
    pub answer_md: String,
    pub citations: Vec<Citation>,
    pub hits: Vec<SearchHit>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedEndpoint {
    pub provider: String,
    pub api_key: String,
    pub base_url: String,
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub llm_provider: String, // "none" | "deepseek" | "gemini_api_key" | "openai_compatible"
    pub llm_api_key: String,
    pub llm_base_url: String,
    pub llm_model: String,
    pub llm_fast_model: String,
    #[serde(default)]
    pub vision_enabled: bool,
    #[serde(default)]
    pub vision_provider: String,
    #[serde(default)]
    pub vision_api_key: String,
    #[serde(default)]
    pub vision_base_url: String,
    #[serde(default)]
    pub vision_model: String,
    pub theme: String,      // "dark" | "light"
    pub pdf_filter: String, // "original" | "paper" | "dark"
    #[serde(default)]
    pub updater_endpoint: String,
    #[serde(default)]
    pub onboarding_completed: bool,
    #[serde(default)]
    pub dev_env_fallback_active: bool,
    #[serde(default)]
    pub dev_env_fallback_provider: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            llm_provider: "none".to_string(),
            llm_api_key: String::new(),
            llm_base_url: "https://api.deepseek.com/v1".to_string(),
            llm_model: "deepseek-flash".to_string(),
            llm_fast_model: "deepseek-flash".to_string(),
            vision_enabled: false,
            vision_provider: String::new(),
            vision_api_key: String::new(),
            vision_base_url: String::new(),
            vision_model: String::new(),
            theme: "dark".to_string(),
            pdf_filter: "original".to_string(),
            updater_endpoint: String::new(),
            onboarding_completed: false,
            dev_env_fallback_active: false,
            dev_env_fallback_provider: String::new(),
        }
    }
}

impl AppSettings {
    /// Resolve the paid API endpoint for L2 structured financial statement extraction.
    /// Prefers `llm_fast_model` when configured, falling back to `llm_model`.
    pub fn resolve_extraction_endpoint(&self) -> Option<ResolvedEndpoint> {
        let provider = self.llm_provider.trim().to_string();
        let api_key = self.llm_api_key.trim().to_string();
        if provider.is_empty() || provider == "none" || api_key.is_empty() {
            return None;
        }
        let default_model = match provider.as_str() {
            "deepseek" => "deepseek-flash",
            "gemini_api_key" => "gemini-3.8-flash",
            _ => "gpt-4o-mini",
        };
        let model = if !self.llm_fast_model.trim().is_empty() {
            self.llm_fast_model.trim().to_string()
        } else if !self.llm_model.trim().is_empty() {
            self.llm_model.trim().to_string()
        } else {
            default_model.to_string()
        };
        let base_url = self.llm_base_url.trim().to_string();
        Some(ResolvedEndpoint {
            provider,
            api_key,
            base_url,
            model,
        })
    }

    /// Resolve the paid multimodal Vision API endpoint for L3 single-page PNG fallback.
    pub fn resolve_vision_endpoint(&self) -> Option<ResolvedEndpoint> {
        if !self.vision_enabled {
            return None;
        }
        let model = self.vision_model.trim().to_string();
        if model.is_empty() {
            return None;
        }
        let provider = if !self.vision_provider.trim().is_empty() {
            self.vision_provider.trim().to_string()
        } else {
            self.llm_provider.trim().to_string()
        };
        let api_key = if !self.vision_api_key.trim().is_empty() {
            self.vision_api_key.trim().to_string()
        } else {
            self.llm_api_key.trim().to_string()
        };
        if provider.is_empty() || provider == "none" || api_key.is_empty() {
            return None;
        }
        let base_url = if !self.vision_base_url.trim().is_empty() {
            self.vision_base_url.trim().to_string()
        } else {
            self.llm_base_url.trim().to_string()
        };
        Some(ResolvedEndpoint {
            provider,
            api_key,
            base_url,
            model,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractionProgressEvent {
    pub job_id: String,
    pub company_id: String,
    pub report_id: String,
    pub report_title: String,
    pub fiscal_year: i32,
    pub current_index: usize,
    pub total_reports: usize,
    pub stage: String, // "queued" | "locating_pages" | "l2_extracting" | "reconciling" | "l3_vision" | "completed" | "failed"
    pub progress_pct: u8,
    pub message: String,
    pub located_pages: Vec<i32>,
    pub metrics_saved: usize,
    pub warnings_count: usize,
    pub l3_pages_triggered: Vec<i32>,
    pub l3_degraded_notice: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportExtractionResult {
    pub report_id: String,
    pub fiscal_year: i32,
    pub located_pages: Vec<i32>,
    pub metrics_extracted: usize,
    pub metrics_skipped_locked: usize,
    pub auto_passed_count: usize,
    pub warning_count: usize,
    pub l3_vision_pages: Vec<i32>,
    pub l3_degraded_notice: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractionBatchSummary {
    pub job_id: String,
    pub company_id: String,
    pub total_reports: usize,
    pub succeeded_reports: usize,
    pub total_metrics_saved: usize,
    pub total_warnings: usize,
    pub l3_degraded_notices: Vec<String>,
    pub results: Vec<ReportExtractionResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractionJobAccepted {
    pub job_id: String,
    pub company_id: String,
    pub report_ids: Vec<String>,
    pub total_reports: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReconciliationIssue {
    pub metric_id: String,
    pub metric_key: String,
    pub metric_label: String,
    pub fiscal_year: i32,
    pub report_year: i32,
    pub source_page: Option<i32>,
    pub rule: String,
    pub severity: String, // "severe" | "warning"
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReconciliationReport {
    pub checked_count: usize,
    pub auto_passed_count: usize,
    pub warning_count: usize,
    pub human_verified_count: usize,
    pub severe_failed_pages: Vec<i32>,
    pub issues: Vec<ReconciliationIssue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmbedderStatus {
    pub available: bool,
    pub model_id: String,
    pub model_path: Option<String>,
    pub tokenizer_path: Option<String>,
    pub pdfium_path: Option<String>,
    pub pdfium_available: bool,
    pub dim: usize,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketRefreshResult {
    pub company: Company,
    pub valuation_rows_saved: usize,
    pub dividend_rows_saved: usize,
    pub new_events_saved: usize,
    pub from_cache: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FinpackSummary {
    pub company_code: String,
    pub company_name: String,
    pub report_count: usize,
    pub chunk_count: usize,
    pub embedding_count: usize,
    pub metric_count: usize,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConnectivityResult {
    pub ok: bool,
    pub provider: String,
    pub model: String,
    pub elapsed_ms: u64,
    pub reply_preview: String,
    pub key_source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportBatchProgressEvent {
    pub job_id: String,
    pub company_id: String,
    pub company_name: String,
    pub current_index: usize,
    pub total: usize,
    pub announcement_id: String,
    pub title: String,
    pub fiscal_year: i32,
    pub report_type: String,
    pub stage: String, // "downloading" | "indexing" | "skipped" | "done" | "failed" | "cancelled"
    pub message: String,
    pub local_report_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportBatchSummary {
    pub job_id: String,
    pub company_id: String,
    pub company_name: String,
    pub total: usize,
    pub downloaded: usize,
    pub skipped: usize,
    pub failed: usize,
    pub cancelled: bool,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportEmbeddingProgressEvent {
    pub report_id: String,
    pub company_id: String,
    pub title: String,
    pub done_chunks: usize,
    pub total_chunks: usize,
    pub stage: String, // "embedding" | "done" | "failed"
    pub provider: String,
    pub message: String,
}

// ============================================================================
// Phase 2 Shared Models: Matrix Workbench
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatrixColumn {
    pub col_key: String,
    pub label: String,
    pub question: String,
    #[serde(default)]
    pub scope_hint: Option<String>, // "auto" | "narrative" | "all" | "core_chapters" | "financial_report"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatrixRowDescriptor {
    pub row_key: String,
    pub report_id: String,
    pub company_id: String,
    pub company_code: String,
    pub company_name: String,
    pub fiscal_year: i32,
    #[serde(default = "default_report_type")]
    pub report_type: String,
    pub report_title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatrixTemplate {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub columns: Vec<MatrixColumn>,
    pub is_builtin: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatrixCell {
    pub id: String,
    pub run_id: String,
    pub row_key: String,
    pub col_key: String,
    pub report_id: String,
    pub company_id: String,
    pub fiscal_year: i32,
    pub scope_used: String,
    pub status: String, // "pending" | "running" | "done" | "failed" | "empty"
    pub answer_summary: String,
    pub answer_detail: String,
    pub source_report_id: Option<String>,
    pub source_page: Option<i32>,
    pub source_bbox: Option<BBox>,
    pub source_snippet: Option<String>,
    #[serde(default)]
    pub citations: Vec<Citation>,
    pub provider_used: Option<String>,
    pub error_message: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatrixRun {
    pub id: String,
    pub title: String,
    pub row_mode: String, // "single_company_years" | "multi_company_year"
    pub template_id: Option<String>,
    pub company_id: Option<String>,
    pub fiscal_year: Option<i32>,
    pub columns: Vec<MatrixColumn>,
    pub rows: Vec<MatrixRowDescriptor>,
    pub status: String, // "running" | "completed" | "failed" | "cancelled"
    pub total_cells: usize,
    pub completed_cells: usize,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatrixRunDetail {
    pub run: MatrixRun,
    pub cells: Vec<MatrixCell>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatrixStartRequest {
    pub title: Option<String>,
    pub row_mode: String,
    pub template_id: Option<String>,
    pub company_id: Option<String>,
    pub fiscal_year: Option<i32>,
    pub report_ids: Vec<String>,
    pub columns: Vec<MatrixColumn>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatrixCellProgressEvent {
    pub run_id: String,
    pub cell: MatrixCell,
    pub completed_cells: usize,
    pub total_cells: usize,
    pub run_status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatrixRunFinishedEvent {
    pub run_id: String,
    pub status: String,
    pub completed_cells: usize,
    pub total_cells: usize,
    pub failed_cells: usize,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatrixReportOption {
    pub report_id: String,
    pub company_id: String,
    pub company_code: String,
    pub company_name: String,
    pub fiscal_year: i32,
    #[serde(default = "default_report_type")]
    pub report_type: String,
    pub title: String,
    pub page_count: i32,
    pub chunk_count: i64,
}

// ============================================================================
// Phase 2 Shared Models: Narrative Red/Green Diff & Promise Audits
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffToken {
    pub op: String, // "equal" | "insert" | "delete"
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParagraphDiffItem {
    pub id: String,
    pub change_type: String, // "unchanged" | "added" | "removed" | "modified"
    pub similarity: f64,
    pub base_text: Option<String>,
    pub target_text: Option<String>,
    pub base_page: Option<i32>,
    pub base_bbox: Option<BBox>,
    pub target_page: Option<i32>,
    pub target_bbox: Option<BBox>,
    #[serde(default)]
    pub inline_tokens: Vec<DiffToken>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SectionDiffGroup {
    pub section_key: String,
    pub section_title: String,
    pub base_section_title: Option<String>,
    pub target_section_title: Option<String>,
    pub base_pages: Option<(i32, i32)>,
    pub target_pages: Option<(i32, i32)>,
    pub is_narrative: bool,
    pub added_count: usize,
    pub removed_count: usize,
    pub modified_count: usize,
    pub unchanged_count: usize,
    pub paragraphs: Vec<ParagraphDiffItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportDiffResult {
    pub company_id: String,
    pub base_report_id: String,
    pub target_report_id: String,
    pub base_fiscal_year: i32,
    pub target_fiscal_year: i32,
    pub base_title: String,
    pub target_title: String,
    pub total_added: usize,
    pub total_removed: usize,
    pub total_modified: usize,
    pub total_unchanged: usize,
    pub sections: Vec<SectionDiffGroup>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromiseMetricSnapshot {
    pub metric_key: String,
    pub metric_label: String,
    pub base_value: Option<f64>,
    pub target_value: Option<f64>,
    pub unit_scale: String,
    pub yoy_pct: Option<f64>,
    pub human_verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromiseAuditRecord {
    pub id: String,
    pub company_id: String,
    pub base_report_id: String,
    pub target_report_id: String,
    pub base_fiscal_year: i32,
    pub target_fiscal_year: i32,
    pub category: String, // "revenue" | "production" | "capex" | "new_business" | "dividend" | "other"
    pub promise_title: String,
    pub promise_text: String,
    pub target_metric_hint: Option<String>,
    pub actual_result_text: String,
    #[serde(default)]
    pub metric_snapshots: Vec<PromiseMetricSnapshot>,
    pub status: String, // "fulfilled" | "partial" | "unfulfilled" | "scope_changed"
    pub verdict_reason: String,
    pub base_source_page: Option<i32>,
    pub base_source_bbox: Option<BBox>,
    pub base_source_snippet: Option<String>,
    pub target_source_page: Option<i32>,
    pub target_source_bbox: Option<BBox>,
    pub target_source_snippet: Option<String>,
    pub provider_used: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromiseAuditRunResult {
    pub company_id: String,
    pub base_report_id: String,
    pub target_report_id: String,
    pub base_fiscal_year: i32,
    pub target_fiscal_year: i32,
    pub provider_used: String,
    pub items: Vec<PromiseAuditRecord>,
    pub warning: Option<String>,
}

// ============================================================================
// Phase 2.5 Shared Models: Built-in Read-Only Investment Research Agent
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentToolCallTrace {
    pub call_id: String,
    pub tool_name: String,
    pub arguments_json: String,
    pub status: String, // "running" | "ok" | "error"
    pub elapsed_ms: u64,
    pub result_summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSession {
    pub id: String,
    pub title: String,
    pub scope_mode: String, // "company" | "global"
    pub company_id: Option<String>,
    pub company_name: Option<String>,
    pub status: String, // "idle" | "running" | "completed" | "cancelled" | "failed"
    pub message_count: usize,
    #[serde(default)]
    pub has_compacted_summary: bool,
    #[serde(default)]
    pub total_prompt_tokens: u64,
    #[serde(default)]
    pub total_cached_tokens: u64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentMessage {
    pub id: String,
    pub session_id: String,
    pub role: String, // "user" | "assistant"
    pub content_md: String,
    pub skill_slug: Option<String>,
    #[serde(default)]
    pub tool_calls: Vec<AgentToolCallTrace>,
    #[serde(default)]
    pub citations: Vec<Citation>,
    pub provider_used: Option<String>,
    pub status: String, // "running" | "done" | "cancelled" | "failed"
    pub error_message: Option<String>,
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub cached_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSendRequest {
    pub session_id: Option<String>,
    pub scope_mode: String, // "company" | "global"
    pub company_id: Option<String>,
    pub report_id: Option<String>,
    pub message: String,
    pub skill_slug: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSendAccepted {
    pub session: AgentSession,
    pub user_message: AgentMessage,
    pub assistant_message: AgentMessage,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentStepEvent {
    pub session_id: String,
    pub message_id: String,
    pub stage: String, // "thinking" | "tool_call" | "tool_result" | "done" | "cancelled" | "failed"
    pub step_index: usize,
    pub label: String,
    pub tool_trace: Option<AgentToolCallTrace>,
    pub assistant_message: Option<AgentMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentRunFinishedEvent {
    pub session_id: String,
    pub session_title: String,
    pub message_id: String,
    pub status: String, // "done" | "cancelled" | "failed"
    pub citation_count: usize,
    pub tool_count: usize,
    pub provider_used: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSkillDoc {
    pub title: String,
    pub version: String,
    pub mode: String, // "read_only"
    pub allowed_tools: Vec<String>,
    pub forbidden_actions: Vec<String>,
    pub markdown: String,
}

// ============================================================================
// Phase 2.6 Shared Models: API Balance & Token/Cost Usage Ledger
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiBalanceItem {
    pub currency: String,
    pub total_balance: f64,
    pub granted_balance: f64,
    pub topped_up_balance: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiBalanceSnapshot {
    pub supported: bool,
    pub provider: String,
    pub source_label: String,
    pub is_available: Option<bool>,
    pub currency: String,
    pub total_balance: Option<f64>,
    pub granted_balance: Option<f64>,
    pub topped_up_balance: Option<f64>,
    pub total_quota: Option<f64>,
    pub used_quota: Option<f64>,
    #[serde(default)]
    pub balances: Vec<ApiBalanceItem>,
    pub fetched_at: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ApiUsageBucket {
    pub call_count: u64,
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
    pub cache_miss_tokens: u64,
    pub completion_tokens: u64,
    pub estimated_cost_cny: f64,
    pub cache_saved_cny: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiUsageModuleBreakdown {
    pub module: String,
    pub label: String,
    pub call_count: u64,
    pub total_tokens: u64,
    pub cached_tokens: u64,
    pub estimated_cost_cny: f64,
    pub cache_saved_cny: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiUsageLogItem {
    pub id: String,
    pub module: String,
    pub module_label: String,
    pub provider: String,
    pub model: String,
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
    pub cache_miss_tokens: u64,
    pub completion_tokens: u64,
    pub is_off_peak: bool,
    pub estimated_cost_cny: f64,
    pub cache_saved_cny: f64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiUsageDashboard {
    pub today: ApiUsageBucket,
    pub month: ApiUsageBucket,
    pub all_time: ApiUsageBucket,
    pub by_module: Vec<ApiUsageModuleBreakdown>,
    pub recent_logs: Vec<ApiUsageLogItem>,
    pub is_currently_off_peak: bool,
    pub pricing_tier_label: String,
    pub pricing_note: String,
}
