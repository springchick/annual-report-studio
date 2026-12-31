use chrono::Utc;
use nbt_core::check_native_status;
use nbt_core::db::{
    apply_dev_env_fallback, detect_dev_env_fallback, get_company_by_id, infer_a_market,
    list_companies, list_playbooks as db_list_playbooks, load_app_settings,
    load_effective_app_settings, make_company_id, open_database,
    save_app_settings as db_save_settings, upsert_company,
};
use nbt_core::export::finpack::{export_finpack, import_finpack};
use nbt_core::export::xlsx::export_company_xlsx;
use nbt_core::llm::usage::{
    clear_api_usage_logs as db_clear_api_usage_logs, fetch_remote_api_balance,
    query_api_usage_dashboard as db_query_api_usage_dashboard, with_usage_module,
};
use nbt_core::llm::{
    format_metrics_context_summary, global_breaker, resolve_playbook_search_query,
    run_qa_with_citations_and_metrics, test_llm_connectivity, RetryPolicy,
};
use nbt_core::market::cninfo::{
    download_pdf_to_dir, fetch_cninfo_stock_list_online, fetch_major_events_for_company,
    fetch_periodic_reports_online_with_org, list_major_events as db_list_events,
    save_cninfo_stock_list, save_major_events, search_stocks_local,
};
use nbt_core::market::eastmoney::{
    fetch_dividend_history, fetch_realtime_quote, fetch_valuation_history, save_dividend_history,
    save_valuation_history,
};
use nbt_core::market::valuation::{
    build_valuation_dashboard, compute_metric_summary, compute_static_dividend_yield,
    compute_ttm_dividend_yield, filter_window, load_dividend_events, load_valuation_points,
};
use nbt_core::metrics::extractor::run_report_extraction_for_db_path;
use nbt_core::metrics::{manual_verify_metric, query_metrics, run_accounting_checks_detailed};
use nbt_core::models::{
    AppSettings, CninfoReportCandidate, Company, EmbedderStatus, ExtractionBatchSummary,
    ExtractionJobAccepted, ExtractionProgressEvent, FinancialMetric, FinpackSummary,
    LlmConnectivityResult, MajorEvent, MarketRefreshResult, Playbook, QaResult,
    ReconciliationReport, ReportBatchProgressEvent, ReportBatchSummary,
    ReportEmbeddingProgressEvent, ReportExtractionResult, ReportRecord, ReportSection, SearchHit,
    ValuationDashboard, ValuationLight, WatchlistItem,
};
use nbt_core::rag::embedder::LocalEmbedder;
use nbt_core::rag::fts::SearchScope;
use nbt_core::rag::hybrid::{
    embed_report_chunks, get_report_record, hybrid_search_scoped, index_report_stage1_fast,
    list_company_reports as db_list_reports, list_report_sections as db_list_sections,
    load_core_chapter_hits,
};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_updater::UpdaterExt;
use tokio::sync::mpsc::UnboundedSender;

#[derive(Debug, Clone)]
pub struct ExtractionQueueJob {
    pub job_id: String,
    pub company_id: String,
    pub report_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct EmbeddingQueueJob {
    pub report_id: String,
    pub company_id: String,
    pub title: String,
}

pub struct AppState {
    pub db_path: PathBuf,
    pub pdfs_dir: PathBuf,
    pub embedder: Arc<Mutex<Option<Arc<LocalEmbedder>>>>,
    pub extraction_tx: UnboundedSender<ExtractionQueueJob>,
    pub embedding_tx: UnboundedSender<EmbeddingQueueJob>,
    pub batch_cancel: Arc<AtomicBool>,
    pub batch_running: Arc<AtomicBool>,
    pub pending_update: tokio::sync::Mutex<Option<tauri_plugin_updater::Update>>,
    pub agent_cancel_map: Arc<Mutex<std::collections::HashMap<String, Arc<AtomicBool>>>>,
}

fn load_or_init_embedder(
    slot: &Arc<Mutex<Option<Arc<LocalEmbedder>>>>,
) -> Option<Arc<LocalEmbedder>> {
    let mut guard = slot.lock().ok()?;
    if guard.is_none() {
        if let Ok(emb) = LocalEmbedder::load_default() {
            *guard = Some(Arc::new(emb));
        }
    }
    guard.clone()
}

pub async fn run_embedding_queue_worker(
    app: AppHandle,
    db_path: PathBuf,
    embedder_slot: Arc<Mutex<Option<Arc<LocalEmbedder>>>>,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<EmbeddingQueueJob>,
) {
    while let Some(job) = rx.recv().await {
        let slot_clone = embedder_slot.clone();
        let db_clone = db_path.clone();
        let app_clone = app.clone();
        let job_clone = job.clone();

        let _ = tokio::task::spawn_blocking(move || {
            let Some(emb) = load_or_init_embedder(&slot_clone) else {
                return;
            };
            let provider = emb.execution_provider.clone();
            let Ok(conn) = open_database(&db_clone) else {
                return;
            };

            let app_prog = app_clone.clone();
            let rid_prog = job_clone.report_id.clone();
            let cid_prog = job_clone.company_id.clone();
            let title_prog = job_clone.title.clone();
            let provider_prog = provider.clone();
            let last_emit = Mutex::new(std::time::Instant::now() - std::time::Duration::from_secs(2));

            let res = embed_report_chunks(&conn, &emb, &job_clone.report_id, move |done, total| {
                let mut guard = last_emit.lock().unwrap_or_else(|e| e.into_inner());
                if done >= total || guard.elapsed() >= std::time::Duration::from_millis(450) {
                    *guard = std::time::Instant::now();
                    let _ = app_prog.emit(
                        "report-embed-progress",
                        &ReportEmbeddingProgressEvent {
                            report_id: rid_prog.clone(),
                            company_id: cid_prog.clone(),
                            title: title_prog.clone(),
                            done_chunks: done,
                            total_chunks: total,
                            stage: "embedding".to_string(),
                            provider: provider_prog.clone(),
                            message: format!(
                                "后台语义向量化：{}（{}/{}）",
                                title_prog, done, total
                            ),
                        },
                    );
                }
            });

            match res {
                Ok(embedded_count) if embedded_count > 0 => {
                    let _ = app_clone.emit(
                        "report-embed-progress",
                        &ReportEmbeddingProgressEvent {
                            report_id: job_clone.report_id,
                            company_id: job_clone.company_id,
                            title: job_clone.title.clone(),
                            done_chunks: embedded_count,
                            total_chunks: embedded_count,
                            stage: "done".to_string(),
                            provider: provider.clone(),
                            message: format!(
                                "语义向量已就绪：{}（{} 切片 · {}）",
                                job_clone.title, embedded_count, provider
                            ),
                        },
                    );
                }
                Ok(_) => {}
                Err(err) => {
                    let _ = app_clone.emit(
                        "report-embed-progress",
                        &ReportEmbeddingProgressEvent {
                            report_id: job_clone.report_id,
                            company_id: job_clone.company_id,
                            title: job_clone.title.clone(),
                            done_chunks: 0,
                            total_chunks: 0,
                            stage: "failed".to_string(),
                            provider,
                            message: format!("后台向量化失败（FTS5 全文检索仍可用）：{}", err),
                        },
                    );
                }
            }
        })
        .await;
    }
}

pub async fn run_extraction_queue_worker(
    app: AppHandle,
    db_path: PathBuf,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<ExtractionQueueJob>,
) {
    while let Some(job) = rx.recv().await {
        let total = job.report_ids.len();
        let mut results: Vec<ReportExtractionResult> = Vec::with_capacity(total);
        let mut succeeded = 0usize;
        let mut total_metrics_saved = 0usize;
        let mut total_warnings = 0usize;
        let mut degraded_notices: Vec<String> = Vec::new();

        for (idx, rid) in job.report_ids.iter().enumerate() {
            let app_cb = app.clone();
            let res = with_usage_module(
                "metrics_l2",
                run_report_extraction_for_db_path(
                    &db_path,
                    rid,
                    RetryPolicy::default(),
                    global_breaker(),
                    &job.job_id,
                    idx + 1,
                    total,
                    move |ev| {
                        let _ = app_cb.emit("metrics-extraction-progress", &ev);
                    },
                ),
            )
            .await;

            match res {
                Ok(r) => {
                    succeeded += 1;
                    total_metrics_saved += r.metrics_extracted;
                    total_warnings = r.warning_count;
                    if let Some(ref notice) = r.l3_degraded_notice {
                        if !degraded_notices.contains(notice) {
                            degraded_notices.push(notice.clone());
                        }
                    }
                    results.push(r);
                }
                Err(err) => {
                    let err_msg = err.to_string();
                    let ev = ExtractionProgressEvent {
                        job_id: job.job_id.clone(),
                        company_id: job.company_id.clone(),
                        report_id: rid.clone(),
                        report_title: rid.clone(),
                        fiscal_year: 0,
                        current_index: idx + 1,
                        total_reports: total,
                        stage: "failed".to_string(),
                        progress_pct: 100,
                        message: format!("抽取失败：{}", err_msg),
                        located_pages: Vec::new(),
                        metrics_saved: 0,
                        warnings_count: total_warnings,
                        l3_pages_triggered: Vec::new(),
                        l3_degraded_notice: None,
                    };
                    let _ = app.emit("metrics-extraction-progress", &ev);
                    results.push(ReportExtractionResult {
                        report_id: rid.clone(),
                        fiscal_year: 0,
                        located_pages: Vec::new(),
                        metrics_extracted: 0,
                        metrics_skipped_locked: 0,
                        auto_passed_count: 0,
                        warning_count: 0,
                        l3_vision_pages: Vec::new(),
                        l3_degraded_notice: None,
                        error: Some(err_msg),
                    });
                }
            }
        }

        let summary = ExtractionBatchSummary {
            job_id: job.job_id,
            company_id: job.company_id,
            total_reports: total,
            succeeded_reports: succeeded,
            total_metrics_saved,
            total_warnings,
            l3_degraded_notices: degraded_notices,
            results,
        };
        let _ = app.emit("metrics-extraction-finished", &summary);
    }
}

impl AppState {
    pub fn open_conn(&self) -> Result<rusqlite::Connection, String> {
        open_database(&self.db_path).map_err(|e| e.to_string())
    }

    pub fn get_or_load_embedder(&self) -> Option<Arc<LocalEmbedder>> {
        load_or_init_embedder(&self.embedder)
    }
}

#[tauri::command]
pub async fn search_stocks(
    state: State<'_, AppState>,
    query: String,
    sync_online: Option<bool>,
) -> Result<Vec<Company>, String> {
    if sync_online.unwrap_or(false) {
        if let Ok(items) = fetch_cninfo_stock_list_online().await {
            let conn = state.open_conn()?;
            let _ = save_cninfo_stock_list(&conn, &items);
        }
    }
    let conn = state.open_conn()?;
    search_stocks_local(&conn, &query, 30).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_watchlist(state: State<'_, AppState>) -> Result<Vec<WatchlistItem>, String> {
    let conn = state.open_conn()?;
    let companies = list_companies(&conn, true).map_err(|e| e.to_string())?;
    let today = Utc::now().date_naive();
    let mut items = Vec::with_capacity(companies.len());

    for company in companies {
        let points = load_valuation_points(&conn, &company.id).unwrap_or_default();
        let dividends = load_dividend_events(&conn, &company.id).unwrap_or_default();
        let as_of = points
            .last()
            .and_then(|p| chrono::NaiveDate::parse_from_str(&p.trade_date, "%Y-%m-%d").ok())
            .unwrap_or(today);
        let win = filter_window(&points, "5y", as_of);
        let pe_vals: Vec<f64> = win.iter().filter_map(|p| p.pe_ttm).collect();
        let pb_vals: Vec<f64> = win.iter().filter_map(|p| p.pb_mrq).collect();
        let cur_price = company
            .latest_price
            .or_else(|| points.last().and_then(|p| p.close_price));
        let cur_pe = company
            .latest_pe_ttm
            .or_else(|| points.last().and_then(|p| p.pe_ttm));
        let cur_pb = company
            .latest_pb_mrq
            .or_else(|| points.last().and_then(|p| p.pb_mrq));
        let pe_sum = compute_metric_summary(&pe_vals, cur_pe);
        let pb_sum = compute_metric_summary(&pb_vals, cur_pb);
        let static_div = compute_static_dividend_yield(&dividends, cur_price);
        let ttm_div = compute_ttm_dividend_yield(&dividends, cur_price, as_of);

        let unread_events: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM major_events WHERE company_id = ?1 AND is_read = 0",
                rusqlite::params![company.id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let report_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM reports WHERE company_id = ?1",
                rusqlite::params![company.id],
                |r| r.get(0),
            )
            .unwrap_or(0);

        let light = if pe_sum.light != ValuationLight::Unknown {
            pe_sum.light
        } else {
            pb_sum.light
        };

        items.push(WatchlistItem {
            company,
            pe_percentile: pe_sum.percentile,
            pb_percentile: pb_sum.percentile,
            valuation_light: light,
            static_dividend_yield: static_div.yield_pct,
            ttm_dividend_yield: ttm_div.yield_pct,
            unread_events,
            report_count,
        });
    }
    Ok(items)
}

#[tauri::command]
pub async fn add_to_watchlist(
    state: State<'_, AppState>,
    code: String,
    name: Option<String>,
    org_id: Option<String>,
) -> Result<Company, String> {
    let clean_code = code.trim().to_uppercase();
    let market = infer_a_market(&clean_code);
    let id = make_company_id(market, &clean_code);
    let now = Utc::now().to_rfc3339();
    {
        let conn = state.open_conn()?;
        let existing = get_company_by_id(&conn, &id).map_err(|e| e.to_string())?;
        let comp = Company {
            id: id.clone(),
            market: market.to_string(),
            code: clean_code.clone(),
            name: name
                .or_else(|| existing.as_ref().map(|e| e.name.clone()))
                .unwrap_or_else(|| clean_code.clone()),
            pinyin: existing
                .as_ref()
                .map(|e| e.pinyin.clone())
                .unwrap_or_default(),
            org_id: org_id.or_else(|| existing.as_ref().and_then(|e| e.org_id.clone())),
            industry: existing.and_then(|e| e.industry),
            currency: if market == "HK" {
                "HKD".to_string()
            } else if market == "US" {
                "USD".to_string()
            } else {
                "CNY".to_string()
            },
            accounting_standard: if market == "HK" {
                "HKFRS".to_string()
            } else if market == "US" {
                "US_GAAP".to_string()
            } else {
                "CAS".to_string()
            },
            in_watchlist: true,
            latest_price: None,
            latest_pe_ttm: None,
            latest_pb_mrq: None,
            total_market_cap: None,
            updated_at: now,
        };
        upsert_company(&conn, &comp).map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE companies SET in_watchlist = 1 WHERE id = ?1",
            rusqlite::params![id],
        )
        .map_err(|e| e.to_string())?;
    }

    if market.starts_with("A_") {
        let _ = refresh_company_market_data_inner(&state, &id).await;
    }

    let conn = state.open_conn()?;
    get_company_by_id(&conn, &id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "添加自选失败".to_string())
}

#[tauri::command]
pub fn remove_from_watchlist(state: State<'_, AppState>, company_id: String) -> Result<(), String> {
    let conn = state.open_conn()?;
    conn.execute(
        "UPDATE companies SET in_watchlist = 0 WHERE id = ?1",
        rusqlite::params![company_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

async fn refresh_company_market_data_inner(
    state: &AppState,
    company_id: &str,
) -> Result<MarketRefreshResult, String> {
    let mut company = {
        let conn = state.open_conn()?;
        get_company_by_id(&conn, company_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("公司不存在: {}", company_id))?
    };

    let mut warnings = Vec::new();
    let mut any_live = false;
    let mut val_saved = 0usize;
    let mut div_saved = 0usize;
    let mut ev_saved = 0usize;

    match fetch_realtime_quote(&company.code).await {
        Ok(q) => {
            any_live = true;
            if let Some(n) = q.name {
                company.name = n;
            }
            if q.price.is_some() {
                company.latest_price = q.price;
            }
            if q.pe_ttm.is_some() {
                company.latest_pe_ttm = q.pe_ttm;
            }
            if q.pb_mrq.is_some() {
                company.latest_pb_mrq = q.pb_mrq;
            }
            if q.total_market_cap.is_some() {
                company.total_market_cap = q.total_market_cap;
            }
            company.updated_at = Utc::now().to_rfc3339();
            let conn = state.open_conn()?;
            let _ = upsert_company(&conn, &company);
        }
        Err(e) => warnings.push(format!("实时行情拉取失败，使用本地缓存: {}", e)),
    }

    match fetch_valuation_history(&company.code, 5).await {
        Ok(rows) if !rows.is_empty() => {
            any_live = true;
            let conn = state.open_conn()?;
            val_saved = save_valuation_history(&conn, &company.id, &rows).unwrap_or(0);
        }
        Ok(_) => {}
        Err(e) => warnings.push(format!("历史估值拉取失败: {}", e)),
    }

    match fetch_dividend_history(&company.id, &company.code).await {
        Ok(rows) if !rows.is_empty() => {
            any_live = true;
            let conn = state.open_conn()?;
            div_saved = save_dividend_history(&conn, &company.id, &rows).unwrap_or(0);
        }
        Ok(_) => {}
        Err(e) => warnings.push(format!("分红数据拉取失败: {}", e)),
    }

    match fetch_major_events_for_company(&company.id, &company.code, company.org_id.as_deref()).await {
        Ok(events) if !events.is_empty() => {
            any_live = true;
            let conn = state.open_conn()?;
            ev_saved = save_major_events(&conn, &events).unwrap_or(0);
        }
        Ok(_) => {}
        Err(e) => warnings.push(format!("巨潮事件提醒拉取失败: {}", e)),
    }

    let conn = state.open_conn()?;
    let fresh_comp = get_company_by_id(&conn, &company.id)
        .map_err(|e| e.to_string())?
        .unwrap_or(company);

    Ok(MarketRefreshResult {
        company: fresh_comp,
        valuation_rows_saved: val_saved,
        dividend_rows_saved: div_saved,
        new_events_saved: ev_saved,
        from_cache: !any_live,
        warnings,
    })
}

#[tauri::command]
pub async fn refresh_company_market_data(
    state: State<'_, AppState>,
    company_id: String,
) -> Result<MarketRefreshResult, String> {
    refresh_company_market_data_inner(&state, &company_id).await
}

#[tauri::command]
pub fn get_valuation_dashboard(
    state: State<'_, AppState>,
    company_id: String,
    window: String,
    period: String,
) -> Result<ValuationDashboard, String> {
    let conn = state.open_conn()?;
    build_valuation_dashboard(&conn, &company_id, &window, &period, false, None)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_major_events(
    state: State<'_, AppState>,
    company_id: Option<String>,
) -> Result<Vec<MajorEvent>, String> {
    let conn = state.open_conn()?;
    db_list_events(&conn, company_id.as_deref(), 50).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn mark_event_read(state: State<'_, AppState>, event_id: String) -> Result<(), String> {
    let conn = state.open_conn()?;
    conn.execute(
        "UPDATE major_events SET is_read = 1 WHERE id = ?1",
        rusqlite::params![event_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn mark_all_events_read(
    state: State<'_, AppState>,
    company_id: Option<String>,
) -> Result<usize, String> {
    let conn = state.open_conn()?;
    let changed = if let Some(cid) = company_id.filter(|s| !s.trim().is_empty()) {
        conn.execute(
            "UPDATE major_events SET is_read = 1 WHERE is_read = 0 AND company_id = ?1",
            rusqlite::params![cid],
        )
        .map_err(|e| e.to_string())?
    } else {
        conn.execute("UPDATE major_events SET is_read = 1 WHERE is_read = 0", [])
            .map_err(|e| e.to_string())?
    };
    Ok(changed)
}

#[tauri::command]
pub async fn fetch_cninfo_reports(
    state: State<'_, AppState>,
    company_id: String,
    report_types: Option<Vec<String>>,
) -> Result<Vec<CninfoReportCandidate>, String> {
    let comp = {
        let conn = state.open_conn()?;
        get_company_by_id(&conn, &company_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("公司不存在: {}", company_id))?
    };
    let types = report_types
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| vec!["annual".to_string()]);
    let (candidates, verified_org) =
        fetch_periodic_reports_online_with_org(&comp.code, comp.org_id.as_deref(), &types)
            .await
            .map_err(|e| e.to_string())?;
    let conn = state.open_conn()?;
    if comp.org_id.as_deref() != Some(verified_org.as_str()) {
        let _ = conn.execute(
            "UPDATE companies SET org_id = ?1 WHERE id = ?2",
            rusqlite::params![verified_org, comp.id],
        );
    }
    let mut out = candidates;
    for c in &mut out {
        if let Ok(Some(rid)) = conn
            .query_row(
                "SELECT id FROM reports WHERE announcement_id = ?1 LIMIT 1",
                rusqlite::params![c.announcement_id],
                |r| r.get::<_, String>(0),
            )
            .map(Some)
            .or_else(|e| {
                if matches!(e, rusqlite::Error::QueryReturnedNoRows) {
                    Ok(None)
                } else {
                    Err(e)
                }
            })
        {
            c.already_downloaded = true;
            c.local_report_id = Some(rid);
        }
    }
    Ok(out)
}

fn register_downloaded_report_and_stage1(
    db_path: &PathBuf,
    company: &Company,
    candidate: &CninfoReportCandidate,
    file_path: String,
    sha256: String,
) -> Result<ReportRecord, String> {
    let report_type = if candidate.report_type.trim().is_empty() {
        "annual".to_string()
    } else {
        candidate.report_type.trim().to_string()
    };

    let conn = open_database(db_path).map_err(|e| e.to_string())?;
    let report_id = if let Ok(existing_id) = conn.query_row(
        "SELECT id FROM reports WHERE sha256 = ?1 LIMIT 1",
        rusqlite::params![sha256],
        |r| r.get::<_, String>(0),
    ) {
        existing_id
    } else {
        let rid = format!(
            "rep-{}-{}-{}-{}",
            company.code,
            candidate.fiscal_year,
            report_type,
            &sha256[..8]
        );
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO reports (
                id, company_id, market, fiscal_year, report_type, title, announcement_id,
                sha256, file_path, page_count, is_revised, parse_status, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, ?10, 'pending', ?11)",
            rusqlite::params![
                rid,
                company.id,
                company.market,
                candidate.fiscal_year,
                report_type,
                candidate.title,
                candidate.announcement_id,
                sha256,
                file_path,
                if candidate.is_revised { 1 } else { 0 },
                now,
            ],
        )
        .map_err(|e| e.to_string())?;
        rid
    };

    index_report_stage1_fast(&conn, &report_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn download_and_index_report(
    state: State<'_, AppState>,
    company_id: String,
    candidate: CninfoReportCandidate,
) -> Result<ReportRecord, String> {
    let comp = {
        let conn = state.open_conn()?;
        get_company_by_id(&conn, &company_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("公司不存在: {}", company_id))?
    };

    let (file_path, sha256) = download_pdf_to_dir(
        &candidate.download_url,
        &comp.code,
        candidate.fiscal_year,
        &state.pdfs_dir,
    )
    .await
    .map_err(|e| e.to_string())?;

    let db_path = state.db_path.clone();
    let comp_clone = comp.clone();
    let cand_clone = candidate.clone();
    let rec = tokio::task::spawn_blocking(move || {
        register_downloaded_report_and_stage1(&db_path, &comp_clone, &cand_clone, file_path, sha256)
    })
    .await
    .map_err(|e| e.to_string())??;

    // Enqueue Stage-2 background ONNX semantic embedding (non-blocking)
    let _ = state.embedding_tx.send(EmbeddingQueueJob {
        report_id: rec.id.clone(),
        company_id: comp.id,
        title: rec.title.clone(),
    });

    Ok(rec)
}

#[tauri::command]
pub async fn start_batch_report_download(
    app: AppHandle,
    state: State<'_, AppState>,
    company_id: String,
    candidates: Vec<CninfoReportCandidate>,
) -> Result<serde_json::Value, String> {
    if candidates.is_empty() {
        return Err("请至少勾选 1 份待入库的定期报告".to_string());
    }
    if state
        .batch_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("已有批量下载建库任务正在运行，请等待完成或先点击取消".to_string());
    }
    state.batch_cancel.store(false, Ordering::SeqCst);

    let comp = match state
        .open_conn()
        .and_then(|conn| get_company_by_id(&conn, &company_id).map_err(|e| e.to_string()))
    {
        Ok(Some(c)) => c,
        Ok(None) => {
            state.batch_running.store(false, Ordering::SeqCst);
            return Err(format!("公司不存在: {}", company_id));
        }
        Err(e) => {
            state.batch_running.store(false, Ordering::SeqCst);
            return Err(e);
        }
    };

    let job_id = format!("batch-{}", uuid::Uuid::new_v4());
    let total = candidates.len();
    let db_path = state.db_path.clone();
    let pdfs_dir = state.pdfs_dir.clone();
    let embedding_tx = state.embedding_tx.clone();
    let cancel_flag = state.batch_cancel.clone();
    let running_flag = state.batch_running.clone();
    let job_id_ret = job_id.clone();

    tauri::async_runtime::spawn(async move {
        let mut downloaded = 0usize;
        let mut skipped = 0usize;
        let mut failed = 0usize;
        let mut cancelled = false;
        let mut errors: Vec<String> = Vec::new();

        // Partition already-indexed reports up front
        let mut pending: Vec<(usize, CninfoReportCandidate)> = Vec::new();
        for (idx, cand) in candidates.into_iter().enumerate() {
            let already_id = open_database(&db_path).ok().and_then(|conn| {
                conn.query_row(
                    "SELECT id FROM reports WHERE announcement_id = ?1 LIMIT 1",
                    rusqlite::params![cand.announcement_id],
                    |r| r.get::<_, String>(0),
                )
                .ok()
            });
            if let Some(rid) = already_id {
                skipped += 1;
                let _ = app.emit(
                    "report-batch-progress",
                    &ReportBatchProgressEvent {
                        job_id: job_id.clone(),
                        company_id: comp.id.clone(),
                        company_name: comp.name.clone(),
                        current_index: skipped,
                        total,
                        announcement_id: cand.announcement_id,
                        title: cand.title.clone(),
                        fiscal_year: cand.fiscal_year,
                        report_type: cand.report_type,
                        stage: "skipped".to_string(),
                        message: format!("({}/{}) 已入库自动跳过：{}", skipped, total, cand.title),
                        local_report_id: Some(rid),
                    },
                );
            } else {
                pending.push((idx, cand));
            }
        }

        // 3-way polite concurrent pre-download pipeline feeding Stage-1 fast parse
        enum DownloadItem {
            Ok {
                cand: CninfoReportCandidate,
                file_path: String,
                sha256: String,
            },
            Err {
                cand: CninfoReportCandidate,
                error: String,
            },
        }

        let (dl_tx, mut dl_rx) = tokio::sync::mpsc::channel::<DownloadItem>(8);
        let dl_done_counter = Arc::new(AtomicUsize::new(skipped));
        let dl_sem = Arc::new(tokio::sync::Semaphore::new(3));

        let producer_cancel = cancel_flag.clone();
        let producer_pdfs = pdfs_dir.clone();
        let producer_code = comp.code.clone();
        let producer_dl_counter = dl_done_counter.clone();
        let producer_app = app.clone();
        let producer_job_id = job_id.clone();
        let producer_cid = comp.id.clone();
        let producer_cname = comp.name.clone();

        let producer_handle = tauri::async_runtime::spawn(async move {
            let mut join_handles = Vec::with_capacity(pending.len());
            for (slot_i, (_orig_idx, cand)) in pending.into_iter().enumerate() {
                if producer_cancel.load(Ordering::SeqCst) {
                    break;
                }
                // Mild stagger between launch slots to stay polite to CNINFO
                if slot_i > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(180)).await;
                }
                if producer_cancel.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(permit) = dl_sem.clone().acquire_owned().await else {
                    break;
                };
                if producer_cancel.load(Ordering::SeqCst) {
                    drop(permit);
                    break;
                }
                let tx = dl_tx.clone();
                let pdfs = producer_pdfs.clone();
                let code = producer_code.clone();
                let dl_cnt = producer_dl_counter.clone();
                let app_ev = producer_app.clone();
                let jid = producer_job_id.clone();
                let cid = producer_cid.clone();
                let cname = producer_cname.clone();

                let h = tauri::async_runtime::spawn(async move {
                    let _permit = permit;
                    let res =
                        download_pdf_to_dir(&cand.download_url, &code, cand.fiscal_year, &pdfs)
                            .await;
                    let done_now = dl_cnt.fetch_add(1, Ordering::SeqCst) + 1;
                    match res {
                        Ok((file_path, sha256)) => {
                            let _ = app_ev.emit(
                                "report-batch-progress",
                                &ReportBatchProgressEvent {
                                    job_id: jid,
                                    company_id: cid,
                                    company_name: cname,
                                    current_index: done_now.min(total),
                                    total,
                                    announcement_id: cand.announcement_id.clone(),
                                    title: cand.title.clone(),
                                    fiscal_year: cand.fiscal_year,
                                    report_type: cand.report_type.clone(),
                                    stage: "downloading".to_string(),
                                    message: format!(
                                        "并发下载 {}/{} ✓ · 等待秒开解析：{}",
                                        done_now.min(total),
                                        total,
                                        cand.title
                                    ),
                                    local_report_id: None,
                                },
                            );
                            let _ = tx
                                .send(DownloadItem::Ok {
                                    cand,
                                    file_path,
                                    sha256,
                                })
                                .await;
                        }
                        Err(e) => {
                            let _ = tx
                                .send(DownloadItem::Err {
                                    cand,
                                    error: e.to_string(),
                                })
                                .await;
                        }
                    }
                });
                join_handles.push(h);
            }
            drop(dl_tx);
            for h in join_handles {
                let _ = h.await;
            }
        });

        let mut processed = skipped;
        while let Some(item) = dl_rx.recv().await {
            if cancel_flag.load(Ordering::SeqCst) {
                cancelled = true;
                break;
            }
            processed += 1;
            let dl_so_far = dl_done_counter.load(Ordering::SeqCst).min(total);

            match item {
                DownloadItem::Ok {
                    cand,
                    file_path,
                    sha256,
                } => {
                    let _ = app.emit(
                        "report-batch-progress",
                        &ReportBatchProgressEvent {
                            job_id: job_id.clone(),
                            company_id: comp.id.clone(),
                            company_name: comp.name.clone(),
                            current_index: processed.min(total),
                            total,
                            announcement_id: cand.announcement_id.clone(),
                            title: cand.title.clone(),
                            fiscal_year: cand.fiscal_year,
                            report_type: cand.report_type.clone(),
                            stage: "indexing".to_string(),
                            message: format!(
                                "下载 {}/{} · 秒开解析 {}/{}：{}",
                                dl_so_far,
                                total,
                                processed.min(total),
                                total,
                                cand.title
                            ),
                            local_report_id: None,
                        },
                    );

                    let db_c = db_path.clone();
                    let comp_c = comp.clone();
                    let cand_c = cand.clone();
                    let stage1_res = tokio::task::spawn_blocking(move || {
                        register_downloaded_report_and_stage1(
                            &db_c,
                            &comp_c,
                            &cand_c,
                            file_path,
                            sha256,
                        )
                    })
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r);

                    match stage1_res {
                        Ok(rec) => {
                            downloaded += 1;
                            // Hand off Stage-2 semantic vectorization to background worker (non-blocking)
                            let _ = embedding_tx.send(EmbeddingQueueJob {
                                report_id: rec.id.clone(),
                                company_id: comp.id.clone(),
                                title: rec.title.clone(),
                            });
                            let _ = app.emit(
                                "report-batch-progress",
                                &ReportBatchProgressEvent {
                                    job_id: job_id.clone(),
                                    company_id: comp.id.clone(),
                                    company_name: comp.name.clone(),
                                    current_index: processed.min(total),
                                    total,
                                    announcement_id: cand.announcement_id.clone(),
                                    title: cand.title.clone(),
                                    fiscal_year: cand.fiscal_year,
                                    report_type: cand.report_type.clone(),
                                    stage: "done".to_string(),
                                    message: format!(
                                        "({}/{}) 秒开就绪：{}（{} 页 · {} 切片，后台补全向量）",
                                        processed.min(total),
                                        total,
                                        rec.title,
                                        rec.page_count,
                                        rec.chunk_count
                                    ),
                                    local_report_id: Some(rec.id),
                                },
                            );
                        }
                        Err(err) => {
                            failed += 1;
                            errors.push(format!("{}: {}", cand.title, err));
                            let _ = app.emit(
                                "report-batch-progress",
                                &ReportBatchProgressEvent {
                                    job_id: job_id.clone(),
                                    company_id: comp.id.clone(),
                                    company_name: comp.name.clone(),
                                    current_index: processed.min(total),
                                    total,
                                    announcement_id: cand.announcement_id.clone(),
                                    title: cand.title.clone(),
                                    fiscal_year: cand.fiscal_year,
                                    report_type: cand.report_type.clone(),
                                    stage: "failed".to_string(),
                                    message: format!(
                                        "({}/{}) 解析失败：{}（{}）",
                                        processed.min(total),
                                        total,
                                        cand.title,
                                        err
                                    ),
                                    local_report_id: None,
                                },
                            );
                        }
                    }
                }
                DownloadItem::Err { cand, error } => {
                    failed += 1;
                    errors.push(format!("{}: {}", cand.title, error));
                    let _ = app.emit(
                        "report-batch-progress",
                        &ReportBatchProgressEvent {
                            job_id: job_id.clone(),
                            company_id: comp.id.clone(),
                            company_name: comp.name.clone(),
                            current_index: processed.min(total),
                            total,
                            announcement_id: cand.announcement_id.clone(),
                            title: cand.title.clone(),
                            fiscal_year: cand.fiscal_year,
                            report_type: cand.report_type.clone(),
                            stage: "failed".to_string(),
                            message: format!(
                                "({}/{}) 下载失败：{}（{}）",
                                processed.min(total),
                                total,
                                cand.title,
                                error
                            ),
                            local_report_id: None,
                        },
                    );
                }
            }
        }

        if cancel_flag.load(Ordering::SeqCst) {
            cancelled = true;
            let _ = app.emit(
                "report-batch-progress",
                &ReportBatchProgressEvent {
                    job_id: job_id.clone(),
                    company_id: comp.id.clone(),
                    company_name: comp.name.clone(),
                    current_index: processed.min(total),
                    total,
                    announcement_id: String::new(),
                    title: String::new(),
                    fiscal_year: 0,
                    report_type: "annual".to_string(),
                    stage: "cancelled".to_string(),
                    message: format!("已取消批量队列（已完成 {} 份，跳过 {} 份）", downloaded, skipped),
                    local_report_id: None,
                },
            );
        }

        drop(dl_rx);
        let _ = producer_handle.await;

        running_flag.store(false, Ordering::SeqCst);
        let _ = app.emit(
            "report-batch-finished",
            &ReportBatchSummary {
                job_id,
                company_id: comp.id,
                company_name: comp.name,
                total,
                downloaded,
                skipped,
                failed,
                cancelled,
                errors,
            },
        );
    });

    Ok(serde_json::json!({
        "job_id": job_id_ret,
        "total": total,
    }))
}

#[tauri::command]
pub fn cancel_batch_report_download(state: State<'_, AppState>) -> Result<(), String> {
    state.batch_cancel.store(true, Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
pub async fn import_local_pdf(
    state: State<'_, AppState>,
    company_id: String,
    source_path: String,
    fiscal_year: i32,
    title: Option<String>,
) -> Result<ReportRecord, String> {
    let comp = {
        let conn = state.open_conn()?;
        get_company_by_id(&conn, &company_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("公司不存在: {}", company_id))?
    };

    let src = PathBuf::from(&source_path);
    let bytes = std::fs::read(&src).map_err(|e| format!("读取 PDF 失败: {}", e))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let sha256 = hex::encode(hasher.finalize());

    std::fs::create_dir_all(&state.pdfs_dir).map_err(|e| e.to_string())?;
    let dest = state
        .pdfs_dir
        .join(format!("{}_{}_{}.pdf", comp.code, fiscal_year, &sha256[..8]));
    if !dest.exists() {
        std::fs::write(&dest, &bytes).map_err(|e| e.to_string())?;
    }

    let report_title = title.unwrap_or_else(|| {
        src.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("导入年报")
            .to_string()
    });

    let report_id = {
        let conn = state.open_conn()?;
        if let Ok(existing_id) = conn.query_row(
            "SELECT id FROM reports WHERE sha256 = ?1 LIMIT 1",
            rusqlite::params![sha256],
            |r| r.get::<_, String>(0),
        ) {
            existing_id
        } else {
            let rid = format!("rep-{}-{}-{}", comp.code, fiscal_year, &sha256[..8]);
            let now = Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO reports (
                    id, company_id, market, fiscal_year, title, announcement_id,
                    sha256, file_path, page_count, is_revised, parse_status, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, 0, 0, 'pending', ?8)",
                rusqlite::params![
                    rid,
                    comp.id,
                    comp.market,
                    fiscal_year,
                    report_title,
                    sha256,
                    dest.to_string_lossy().to_string(),
                    now,
                ],
            )
            .map_err(|e| e.to_string())?;
            rid
        }
    };

    let db_path = state.db_path.clone();
    let rid_clone = report_id.clone();

    let rec = tokio::task::spawn_blocking(move || -> Result<ReportRecord, String> {
        let conn = open_database(&db_path).map_err(|e| e.to_string())?;
        index_report_stage1_fast(&conn, &rid_clone).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;

    let _ = state.embedding_tx.send(EmbeddingQueueJob {
        report_id: rec.id.clone(),
        company_id: comp.id,
        title: rec.title.clone(),
    });

    Ok(rec)
}

#[tauri::command]
pub fn list_company_reports(
    state: State<'_, AppState>,
    company_id: String,
) -> Result<Vec<ReportRecord>, String> {
    let conn = state.open_conn()?;
    db_list_reports(&conn, &company_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_report_sections(
    state: State<'_, AppState>,
    report_id: String,
) -> Result<Vec<ReportSection>, String> {
    let conn = state.open_conn()?;
    db_list_sections(&conn, &report_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn read_report_pdf_bytes(
    state: State<'_, AppState>,
    report_id: String,
) -> Result<Response, String> {
    let conn = state.open_conn()?;
    let rec = get_report_record(&conn, &report_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "年报不存在".to_string())?;
    let bytes = std::fs::read(&rec.file_path).map_err(|e| format!("读取 PDF 失败: {}", e))?;
    Ok(Response::new(bytes))
}

#[tauri::command]
pub async fn hybrid_search_reports(
    state: State<'_, AppState>,
    query: String,
    company_id: Option<String>,
    report_id: Option<String>,
    core_chapters_only: Option<bool>,
    scope: Option<String>,
    top_k: Option<usize>,
) -> Result<Vec<SearchHit>, String> {
    let db_path = state.db_path.clone();
    let embedder = state.get_or_load_embedder();
    let effective_scope =
        SearchScope::from_str_opt(scope.as_deref(), core_chapters_only.unwrap_or(false));
    tokio::task::spawn_blocking(move || -> Result<Vec<SearchHit>, String> {
        let conn = open_database(&db_path).map_err(|e| e.to_string())?;
        hybrid_search_scoped(
            &conn,
            embedder.as_deref(),
            &query,
            company_id.as_deref(),
            report_id.as_deref(),
            effective_scope,
            top_k.unwrap_or(10),
        )
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn run_playbook_or_qa(
    state: State<'_, AppState>,
    company_id: Option<String>,
    report_id: Option<String>,
    question: String,
    playbook_slug: Option<String>,
    core_chapters_only: Option<bool>,
    scope: Option<String>,
) -> Result<QaResult, String> {
    let (settings, playbook_prompt, playbook_name, search_query, is_first_three, effective_scope, structured_metrics_md) = {
        let conn = state.open_conn()?;
        let s = load_effective_app_settings(&conn).map_err(|e| e.to_string())?;
        let pbs = db_list_playbooks(&conn).map_err(|e| e.to_string())?;
        let pb = playbook_slug
            .as_deref()
            .and_then(|slug| pbs.into_iter().find(|p| p.slug == slug));
        let pb_name = pb.as_ref().map(|p| p.name.clone());
        let first_three = playbook_slug.as_deref() == Some("first_three_chapters");
        let resolved_scope = if first_three {
            SearchScope::CoreChapters
        } else if playbook_slug.as_deref() == Some("footnotes_red_flags")
            || playbook_slug.as_deref() == Some("three_statements_cashflow")
        {
            if scope.is_some() {
                SearchScope::from_str_opt(scope.as_deref(), false)
            } else {
                SearchScope::All
            }
        } else if scope.is_some() {
            SearchScope::from_str_opt(scope.as_deref(), core_chapters_only.unwrap_or(false))
        } else if let Some(c) = core_chapters_only {
            if c {
                SearchScope::CoreChapters
            } else {
                SearchScope::Narrative
            }
        } else {
            SearchScope::Narrative
        };
        let sq = resolve_playbook_search_query(&question, playbook_slug.as_deref(), pb_name.as_deref());
        let metrics_md = company_id
            .as_deref()
            .and_then(|cid| query_metrics(&conn, cid, true).ok())
            .and_then(|rows| format_metrics_context_summary(&rows));
        (
            s,
            pb.map(|p| p.prompt_template),
            pb_name,
            sq,
            first_three,
            resolved_scope,
            metrics_md,
        )
    };

    let db_path = state.db_path.clone();
    let embedder = state.get_or_load_embedder();
    let cid = company_id.clone();
    let rid = report_id.clone();
    let hits = tokio::task::spawn_blocking(move || -> Result<Vec<SearchHit>, String> {
        let conn = open_database(&db_path).map_err(|e| e.to_string())?;
        if is_first_three {
            // Directly concatenate cleaned Chapter 2 (financial summary) + Chapter 3 (MD&A) in page order
            load_core_chapter_hits(&conn, cid.as_deref(), rid.as_deref(), 48_000)
                .map_err(|e| e.to_string())
        } else {
            hybrid_search_scoped(
                &conn,
                embedder.as_deref(),
                &search_query,
                cid.as_deref(),
                rid.as_deref(),
                effective_scope,
                14,
            )
            .map_err(|e| e.to_string())
        }
    })
    .await
    .map_err(|e| e.to_string())??;

    let display_q = if question.trim().is_empty() {
        playbook_name
            .or_else(|| playbook_slug.clone())
            .unwrap_or_else(|| "年报精读".to_string())
    } else {
        question
    };
    let mode = if is_first_three {
        "core_chapters"
    } else {
        effective_scope.as_str()
    };
    let qa = run_qa_with_citations_and_metrics(
        &settings,
        mode,
        &display_q,
        playbook_prompt.as_deref(),
        hits,
        structured_metrics_md.as_deref(),
    )
    .await;

    let conn = state.open_conn()?;
    let citations_json = serde_json::to_string(&qa.citations).unwrap_or_else(|_| "[]".to_string());
    let _ = conn.execute(
        "INSERT INTO qa_history (id, company_id, report_id, mode, question, answer_md, citations_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        rusqlite::params![qa.id, company_id, report_id, qa.mode, display_q, qa.answer_md, citations_json, qa.created_at],
    );

    Ok(qa)
}

#[tauri::command]
pub fn list_playbooks(state: State<'_, AppState>) -> Result<Vec<Playbook>, String> {
    let conn = state.open_conn()?;
    db_list_playbooks(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_embedder_status() -> EmbedderStatus {
    check_native_status()
}

#[tauri::command]
pub async fn test_local_embedding(
    state: State<'_, AppState>,
    sample_text: String,
) -> Result<serde_json::Value, String> {
    let emb = state
        .get_or_load_embedder()
        .ok_or_else(|| "本地 ONNX 模型未就绪".to_string())?;
    let provider = emb.execution_provider.clone();
    let start = std::time::Instant::now();
    let vec = tokio::task::spawn_blocking(move || emb.embed_query(&sample_text))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let elapsed_ms = start.elapsed().as_millis();
    Ok(serde_json::json!({
        "dim": vec.len(),
        "elapsed_ms": elapsed_ms,
        "provider": provider,
        "preview": vec.iter().take(6).copied().collect::<Vec<f32>>(),
    }))
}

#[tauri::command]
pub fn get_financial_metrics(
    state: State<'_, AppState>,
    company_id: String,
    restated: bool,
) -> Result<Vec<FinancialMetric>, String> {
    let conn = state.open_conn()?;
    query_metrics(&conn, &company_id, restated).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn save_verified_metric(
    state: State<'_, AppState>,
    metric_id: String,
    new_value: f64,
    unit_scale: Option<String>,
    verified: bool,
    note: Option<String>,
) -> Result<FinancialMetric, String> {
    let conn = state.open_conn()?;
    manual_verify_metric(
        &conn,
        &metric_id,
        new_value,
        unit_scale.as_deref(),
        verified,
        note.as_deref(),
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn export_metrics_xlsx(
    state: State<'_, AppState>,
    company_id: String,
    restated: bool,
    out_path: String,
) -> Result<String, String> {
    let conn = state.open_conn()?;
    export_company_xlsx(&conn, &company_id, restated, &PathBuf::from(out_path))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn export_company_finpack(
    state: State<'_, AppState>,
    company_id: String,
    out_path: String,
) -> Result<FinpackSummary, String> {
    let conn = state.open_conn()?;
    export_finpack(&conn, &company_id, &PathBuf::from(out_path)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn import_company_finpack(
    state: State<'_, AppState>,
    finpack_path: String,
) -> Result<FinpackSummary, String> {
    let conn = state.open_conn()?;
    import_finpack(&conn, &PathBuf::from(finpack_path), &state.pdfs_dir)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn test_llm_connection(
    mut settings: AppSettings,
) -> Result<LlmConnectivityResult, String> {
    if settings.llm_api_key.trim().is_empty() {
        let _ = apply_dev_env_fallback(&mut settings);
    }
    test_llm_connectivity(&settings)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_app_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    let conn = state.open_conn()?;
    let mut settings = load_app_settings(&conn).map_err(|e| e.to_string())?;
    // Expose only whether dev fallback is active, never leak the secret key into UI fields or DB
    if let Some(_source) = detect_dev_env_fallback(&settings) {
        settings.dev_env_fallback_active = true;
        settings.dev_env_fallback_provider = "deepseek".to_string();
    }
    Ok(settings)
}

#[tauri::command]
pub fn save_app_settings(
    state: State<'_, AppState>,
    mut settings: AppSettings,
) -> Result<AppSettings, String> {
    settings.dev_env_fallback_active = false;
    settings.dev_env_fallback_provider = String::new();
    let conn = state.open_conn()?;
    db_save_settings(&conn, &settings).map_err(|e| e.to_string())?;
    if detect_dev_env_fallback(&settings).is_some() {
        settings.dev_env_fallback_active = true;
        settings.dev_env_fallback_provider = "deepseek".to_string();
    }
    Ok(settings)
}

/// Built-in default updater manifest URL compiled into the binary.
/// Can be overridden at build time via `NBT_UPDATER_ENDPOINT` (set automatically by `scripts/publish-update.ps1`).
pub fn builtin_updater_endpoint() -> String {
    option_env!("NBT_UPDATER_ENDPOINT")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("http://127.0.0.1:8787/latest.json")
        .to_string()
}

#[tauri::command]
pub async fn check_app_update(
    app: AppHandle,
    state: State<'_, AppState>,
    endpoint_override: Option<String>,
) -> Result<serde_json::Value, String> {
    let endpoint = endpoint_override
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            state
                .open_conn()
                .ok()
                .and_then(|c| load_app_settings(&c).ok())
                .map(|s| s.updater_endpoint.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(builtin_updater_endpoint);

    let parsed_url: url::Url = endpoint
        .parse()
        .map_err(|e| format!("更新源 URL 格式无效: {}", e))?;

    let updater = app
        .updater_builder()
        .endpoints(vec![parsed_url])
        .map_err(|e| format!("配置更新源失败: {}", e))?
        .build()
        .map_err(|e| format!("初始化更新引擎失败: {}", e))?;

    let current_version = app.package_info().version.to_string();
    match updater.check().await.map_err(|e| format!("检查更新失败: {}", e))? {
        Some(update) => {
            let payload = serde_json::json!({
                "available": true,
                "current_version": current_version,
                "version": update.version,
                "notes": update.body.clone().unwrap_or_default(),
                "pub_date": update.date.map(|d| d.to_string()),
                "endpoint": endpoint,
            });
            let mut guard = state.pending_update.lock().await;
            *guard = Some(update);
            Ok(payload)
        }
        None => {
            let mut guard = state.pending_update.lock().await;
            *guard = None;
            Ok(serde_json::json!({
                "available": false,
                "current_version": current_version,
                "version": current_version,
                "notes": "",
                "pub_date": null,
                "endpoint": endpoint,
            }))
        }
    }
}

#[tauri::command]
pub async fn install_app_update(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let update = {
        let mut guard = state.pending_update.lock().await;
        guard
            .take()
            .ok_or_else(|| "当前没有待安装的更新包，请先点击「检查更新」".to_string())?
    };

    let app_prog = app.clone();
    let app_done = app.clone();
    let downloaded = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let downloaded_cb = downloaded.clone();

    update
        .download_and_install(
            move |chunk_len, content_len| {
                let total = downloaded_cb.fetch_add(chunk_len as u64, Ordering::SeqCst)
                    + chunk_len as u64;
                let pct = content_len
                    .filter(|c| *c > 0)
                    .map(|c| ((total as f64 / c as f64) * 100.0).min(100.0).round() as u64);
                let _ = app_prog.emit(
                    "app-update-progress",
                    &serde_json::json!({
                        "stage": "downloading",
                        "downloaded": total,
                        "total": content_len,
                        "percent": pct,
                    }),
                );
            },
            move || {
                let _ = app_done.emit(
                    "app-update-progress",
                    &serde_json::json!({
                        "stage": "installing",
                        "percent": 100,
                    }),
                );
            },
        )
        .await
        .map_err(|e| format!("下载或签名校验/安装失败: {}", e))?;

    app.restart();
}

#[tauri::command]
pub fn enqueue_metrics_extraction(
    app: AppHandle,
    state: State<'_, AppState>,
    company_id: String,
    report_id: Option<String>,
) -> Result<ExtractionJobAccepted, String> {
    let (settings, reports) = {
        let conn = state.open_conn()?;
        let s = load_effective_app_settings(&conn).map_err(|e| e.to_string())?;
        let reps = db_list_reports(&conn, &company_id).map_err(|e| e.to_string())?;
        (s, reps)
    };

    if settings.resolve_extraction_endpoint().is_none() {
        return Err("请先在「设置与 MCP」中配置付费 LLM API Key（DeepSeek / Gemini / OpenAI 兼容）后再执行 AI 深度抽取。".to_string());
    }

    let mut targets: Vec<ReportRecord> = if let Some(ref rid) = report_id {
        reports.into_iter().filter(|r| &r.id == rid).collect()
    } else {
        reports
            .into_iter()
            .filter(|r| r.chunk_count > 0 || r.page_count > 0)
            .collect()
    };
    if targets.is_empty() {
        return Err("该公司暂无已解析入库的年报 PDF，请先在「年报研读台」下载或导入年报。".to_string());
    }

    // Sort ascending by fiscal_year so original filings precede restating comparative columns
    targets.sort_by_key(|r| (r.fiscal_year, if r.is_revised { 1 } else { 0 }));
    let report_ids: Vec<String> = targets.iter().map(|r| r.id.clone()).collect();
    let total_reports = report_ids.len();
    let job_id = format!("ext-{}", uuid::Uuid::new_v4());

    let queued_ev = ExtractionProgressEvent {
        job_id: job_id.clone(),
        company_id: company_id.clone(),
        report_id: targets[0].id.clone(),
        report_title: targets[0].title.clone(),
        fiscal_year: targets[0].fiscal_year,
        current_index: 1,
        total_reports,
        stage: "queued".to_string(),
        progress_pct: 5,
        message: format!("已加入后台队列，准备抽取 {} 份年报...", total_reports),
        located_pages: Vec::new(),
        metrics_saved: 0,
        warnings_count: 0,
        l3_pages_triggered: Vec::new(),
        l3_degraded_notice: None,
    };
    let _ = app.emit("metrics-extraction-progress", &queued_ev);

    let job = ExtractionQueueJob {
        job_id: job_id.clone(),
        company_id: company_id.clone(),
        report_ids: report_ids.clone(),
    };
    state
        .extraction_tx
        .send(job)
        .map_err(|_| "后台抽取队列已关闭，请重启应用".to_string())?;

    Ok(ExtractionJobAccepted {
        job_id,
        company_id,
        report_ids,
        total_reports,
    })
}

#[tauri::command]
pub fn rerun_accounting_checks(
    state: State<'_, AppState>,
    company_id: String,
) -> Result<ReconciliationReport, String> {
    let conn = state.open_conn()?;
    run_accounting_checks_detailed(&conn, &company_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_api_usage_dashboard(
    state: State<'_, AppState>,
) -> Result<nbt_core::models::ApiUsageDashboard, String> {
    let conn = state.open_conn()?;
    db_query_api_usage_dashboard(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn fetch_api_balance(
    state: State<'_, AppState>,
    settings_override: Option<AppSettings>,
) -> Result<nbt_core::models::ApiBalanceSnapshot, String> {
    let settings = if let Some(mut s) = settings_override {
        apply_dev_env_fallback(&mut s);
        s
    } else {
        let conn = state.open_conn()?;
        load_effective_app_settings(&conn).map_err(|e| e.to_string())?
    };
    fetch_remote_api_balance(&settings)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn clear_api_usage_logs(state: State<'_, AppState>) -> Result<(), String> {
    let conn = state.open_conn()?;
    db_clear_api_usage_logs(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_mcp_config_snippet(state: State<'_, AppState>) -> Result<String, String> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let mcp_candidates = [
        exe_dir.join("nianbaotong-mcp.exe"),
        exe_dir.join("resources").join("nianbaotong-mcp.exe"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("nianbaotong-mcp.exe"),
    ];
    let mcp_path = mcp_candidates
        .into_iter()
        .find(|p| p.exists())
        .unwrap_or_else(|| exe_dir.join("nianbaotong-mcp.exe"));

    let config = serde_json::json!({
        "mcpServers": {
            "nianbaotong": {
                "command": mcp_path.to_string_lossy().to_string(),
                "args": ["--db", state.db_path.to_string_lossy().to_string()]
            }
        }
    });
    serde_json::to_string_pretty(&config).map_err(|e| e.to_string())
}
