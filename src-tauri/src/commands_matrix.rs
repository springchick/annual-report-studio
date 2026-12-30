//! Tauri IPC commands for Hebbia-style Matrix Research Workbench (owned by Worker 1: matrix-workbench).

use crate::commands::AppState;
use chrono::Utc;
use nbt_core::db::{load_effective_app_settings, open_database};
use nbt_core::llm::usage::with_usage_module;
use nbt_core::llm::{global_breaker, RetryPolicy};
use nbt_core::matrix;
use nbt_core::models::{
    MatrixCell, MatrixCellProgressEvent, MatrixReportOption, MatrixRun, MatrixRunDetail,
    MatrixRunFinishedEvent, MatrixStartRequest, MatrixTemplate,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

const MATRIX_MAX_CONCURRENCY: usize = 3;

#[tauri::command]
pub fn list_matrix_templates(state: State<'_, AppState>) -> Result<Vec<MatrixTemplate>, String> {
    let conn = state.open_conn()?;
    matrix::list_matrix_templates(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn save_matrix_template(
    state: State<'_, AppState>,
    template: MatrixTemplate,
) -> Result<MatrixTemplate, String> {
    let conn = state.open_conn()?;
    matrix::save_matrix_template(&conn, &template).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_matrix_template(
    state: State<'_, AppState>,
    template_id: String,
) -> Result<(), String> {
    let conn = state.open_conn()?;
    matrix::delete_matrix_template(&conn, &template_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_matrix_report_options(
    state: State<'_, AppState>,
) -> Result<Vec<MatrixReportOption>, String> {
    let conn = state.open_conn()?;
    matrix::list_matrix_report_options(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_matrix_runs(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<MatrixRun>, String> {
    let conn = state.open_conn()?;
    matrix::list_matrix_runs(&conn, limit.unwrap_or(20)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_matrix_run_detail(
    state: State<'_, AppState>,
    run_id: String,
) -> Result<Option<MatrixRunDetail>, String> {
    let conn = state.open_conn()?;
    matrix::get_matrix_run_detail(&conn, &run_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_matrix_run(state: State<'_, AppState>, run_id: String) -> Result<(), String> {
    let conn = state.open_conn()?;
    matrix::delete_matrix_run(&conn, &run_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn start_matrix_run(
    app: AppHandle,
    state: State<'_, AppState>,
    request: MatrixStartRequest,
) -> Result<MatrixRunDetail, String> {
    let (detail, settings) = {
        let conn = state.open_conn()?;
        let detail = matrix::create_matrix_run(&conn, &request).map_err(|e| e.to_string())?;
        let settings = load_effective_app_settings(&conn).map_err(|e| e.to_string())?;
        (detail, settings)
    };

    let db_path = state.db_path.clone();
    let embedder = state.get_or_load_embedder();
    let run_id = detail.run.id.clone();
    let rows_by_key: HashMap<String, _> = detail
        .run
        .rows
        .iter()
        .cloned()
        .map(|r| (r.row_key.clone(), r))
        .collect();
    let cols_by_key: HashMap<String, _> = detail
        .run
        .columns
        .iter()
        .cloned()
        .map(|c| (c.col_key.clone(), c))
        .collect();
    let pending_cells = detail.cells.clone();

    tauri::async_runtime::spawn(async move {
        let sem = Arc::new(Semaphore::new(MATRIX_MAX_CONCURRENCY));
        let mut join_set = JoinSet::new();

        for cell in pending_cells {
            let Some(row_desc) = rows_by_key.get(&cell.row_key).cloned() else {
                continue;
            };
            let Some(col_desc) = cols_by_key.get(&cell.col_key).cloned() else {
                continue;
            };

            let permit_sem = sem.clone();
            let app_c = app.clone();
            let db_c = db_path.clone();
            let emb_c = embedder.clone();
            let settings_c = settings.clone();

            join_set.spawn(async move {
                let Ok(_permit) = permit_sem.acquire_owned().await else {
                    return;
                };

                // Mark running & emit live progress
                let mut running_cell = cell.clone();
                running_cell.status = "running".to_string();
                running_cell.updated_at = Utc::now().to_rfc3339();
                if let Ok(conn) = open_database(&db_c) {
                    if let Ok((completed, total, _failed, run_status)) =
                        matrix::save_matrix_cell(&conn, &running_cell)
                    {
                        let _ = app_c.emit(
                            "matrix-cell-progress",
                            &MatrixCellProgressEvent {
                                run_id: running_cell.run_id.clone(),
                                cell: running_cell.clone(),
                                completed_cells: completed,
                                total_cells: total,
                                run_status,
                            },
                        );
                    }
                }

                // Execute RAG retrieval + LLM/offline synthesis
                let result_cell = match with_usage_module(
                    "matrix",
                    matrix::execute_matrix_cell(
                        &db_c,
                        emb_c,
                        running_cell.clone(),
                        &row_desc,
                        &col_desc,
                        &settings_c,
                        RetryPolicy::default(),
                        global_breaker(),
                    ),
                )
                .await
                {
                    Ok(c) => c,
                    Err(err) => {
                        let mut failed_cell = running_cell;
                        failed_cell.status = "failed".to_string();
                        failed_cell.error_message = Some(err.to_string());
                        failed_cell.updated_at = Utc::now().to_rfc3339();
                        failed_cell
                    }
                };

                // Persist finished cell & emit progress
                if let Ok(conn) = open_database(&db_c) {
                    if let Ok((completed, total, _failed, run_status)) =
                        matrix::save_matrix_cell(&conn, &result_cell)
                    {
                        let _ = app_c.emit(
                            "matrix-cell-progress",
                            &MatrixCellProgressEvent {
                                run_id: result_cell.run_id.clone(),
                                cell: result_cell,
                                completed_cells: completed,
                                total_cells: total,
                                run_status,
                            },
                        );
                    }
                }
            });
        }

        while join_set.join_next().await.is_some() {}

        if let Ok(conn) = open_database(&db_path) {
            if let Ok((completed, total, failed, final_status)) =
                matrix::finalize_matrix_run(&conn, &run_id)
            {
                let message = if failed > 0 {
                    format!(
                        "矩阵抽取完成：{}/{} 格（其中 {} 格失败，可单格重试）",
                        completed, total, failed
                    )
                } else {
                    format!("矩阵抽取完成：全部 {}/{} 格已生成带溯源结论", completed, total)
                };
                let _ = app.emit(
                    "matrix-run-finished",
                    &MatrixRunFinishedEvent {
                        run_id,
                        status: final_status,
                        completed_cells: completed,
                        total_cells: total,
                        failed_cells: failed,
                        message,
                    },
                );
            }
        }
    });

    Ok(detail)
}

#[tauri::command]
pub async fn retry_matrix_cell(
    app: AppHandle,
    state: State<'_, AppState>,
    run_id: String,
    row_key: String,
    col_key: String,
) -> Result<MatrixCell, String> {
    let (target_cell, row_desc, col_desc, settings) = {
        let conn = state.open_conn()?;
        let detail = matrix::get_matrix_run_detail(&conn, &run_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("Matrix 运行记录不存在: {}", run_id))?;
        let row_desc = detail
            .run
            .rows
            .iter()
            .find(|r| r.row_key == row_key)
            .cloned()
            .ok_or_else(|| format!("未找到矩阵行: {}", row_key))?;
        let col_desc = detail
            .run
            .columns
            .iter()
            .find(|c| c.col_key == col_key)
            .cloned()
            .ok_or_else(|| format!("未找到矩阵列: {}", col_key))?;
        let mut cell = detail
            .cells
            .into_iter()
            .find(|c| c.row_key == row_key && c.col_key == col_key)
            .ok_or_else(|| format!("未找到单元格 ({}, {})", row_key, col_key))?;
        cell.status = "running".to_string();
        cell.error_message = None;
        cell.updated_at = Utc::now().to_rfc3339();
        let (completed, total, _failed, run_status) =
            matrix::save_matrix_cell(&conn, &cell).map_err(|e| e.to_string())?;
        let _ = app.emit(
            "matrix-cell-progress",
            &MatrixCellProgressEvent {
                run_id: run_id.clone(),
                cell: cell.clone(),
                completed_cells: completed,
                total_cells: total,
                run_status,
            },
        );
        let settings = load_effective_app_settings(&conn).map_err(|e| e.to_string())?;
        (cell, row_desc, col_desc, settings)
    };

    let db_path = state.db_path.clone();
    let embedder = state.get_or_load_embedder();

    let updated = match with_usage_module(
        "matrix",
        matrix::execute_matrix_cell(
            &db_path,
            embedder,
            target_cell.clone(),
            &row_desc,
            &col_desc,
            &settings,
            RetryPolicy::default(),
            global_breaker(),
        ),
    )
    .await
    {
        Ok(c) => c,
        Err(err) => {
            let mut failed = target_cell;
            failed.status = "failed".to_string();
            failed.error_message = Some(err.to_string());
            failed.updated_at = Utc::now().to_rfc3339();
            failed
        }
    };

    let conn = state.open_conn()?;
    let (completed, total, _failed, run_status) =
        matrix::save_matrix_cell(&conn, &updated).map_err(|e| e.to_string())?;
    let effective_status = if completed >= total && total > 0 {
        matrix::finalize_matrix_run(&conn, &run_id)
            .map(|(_, _, _, s)| s)
            .unwrap_or(run_status)
    } else {
        run_status
    };
    let _ = app.emit(
        "matrix-cell-progress",
        &MatrixCellProgressEvent {
            run_id,
            cell: updated.clone(),
            completed_cells: completed,
            total_cells: total,
            run_status: effective_status,
        },
    );

    Ok(updated)
}

#[tauri::command]
pub fn export_matrix_xlsx(
    state: State<'_, AppState>,
    run_id: String,
    out_path: String,
) -> Result<String, String> {
    let conn = state.open_conn()?;
    matrix::export_matrix_run_xlsx(&conn, &run_id, &PathBuf::from(out_path))
        .map_err(|e| e.to_string())
}
