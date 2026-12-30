//! Tauri IPC commands for Narrative Red/Green Section Diff & Management Promise Audits (owned by Worker 2: narrative-diff).

use crate::commands::AppState;
use nbt_core::diff;
use nbt_core::llm::usage::with_usage_module;
use nbt_core::models::{PromiseAuditRecord, PromiseAuditRunResult, ReportDiffResult};
use tauri::State;

#[tauri::command]
pub fn compute_report_section_diff(
    state: State<'_, AppState>,
    base_report_id: String,
    target_report_id: String,
    narrative_only: Option<bool>,
) -> Result<ReportDiffResult, String> {
    let conn = state.open_conn()?;
    diff::compute_report_section_diff(
        &conn,
        &base_report_id,
        &target_report_id,
        narrative_only.unwrap_or(true),
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_promise_audits(
    state: State<'_, AppState>,
    company_id: String,
    base_report_id: Option<String>,
    target_report_id: Option<String>,
) -> Result<Vec<PromiseAuditRecord>, String> {
    let conn = state.open_conn()?;
    diff::list_promise_audits(
        &conn,
        &company_id,
        base_report_id.as_deref(),
        target_report_id.as_deref(),
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn run_promise_audit(
    state: State<'_, AppState>,
    company_id: String,
    base_report_id: String,
    target_report_id: String,
) -> Result<PromiseAuditRunResult, String> {
    let db_path = state.db_path.clone();
    let embedder = state.get_or_load_embedder();
    with_usage_module(
        "promise_audit",
        diff::run_promise_audit_for_db_path(
            &db_path,
            embedder,
            &company_id,
            &base_report_id,
            &target_report_id,
        ),
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_promise_audit(state: State<'_, AppState>, audit_id: String) -> Result<(), String> {
    let conn = state.open_conn()?;
    diff::delete_promise_audit(&conn, &audit_id).map_err(|e| e.to_string())
}
