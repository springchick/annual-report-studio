mod commands;
mod commands_agent;
mod commands_diff;
mod commands_matrix;

use commands::AppState;
use nbt_core::db::open_database;
use nbt_core::market::cninfo::seed_popular_stocks_if_empty;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tauri::Manager;

fn resolve_data_dir(app: &tauri::App) -> PathBuf {
    app.path()
        .app_local_data_dir()
        .unwrap_or_else(|_| PathBuf::from("data"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            // Fit initial window cleanly within current monitor's logical bounds (handles 1080p@125%/150% DPI screens)
            if let Some(win) = app.get_webview_window("main") {
                if let Ok(Some(monitor)) = win.current_monitor() {
                    let scale = monitor.scale_factor().max(1.0);
                    let logical_screen = monitor.size().to_logical::<f64>(scale);
                    let target_w = 1380.0_f64.min((logical_screen.width * 0.92).max(900.0));
                    let target_h = 860.0_f64.min((logical_screen.height * 0.88).max(600.0));
                    let _ = win.set_size(tauri::LogicalSize::new(target_w, target_h));
                    let _ = win.center();
                }
            }

            let data_dir = resolve_data_dir(app);
            let db_path = data_dir.join("app.sqlite");
            let pdfs_dir = data_dir.join("pdfs");
            std::fs::create_dir_all(&pdfs_dir)?;

            let conn = open_database(&db_path)?;
            let _ = seed_popular_stocks_if_empty(&conn);
            nbt_core::llm::usage::set_usage_sink_db_path(db_path.clone());

            let shared_embedder: Arc<Mutex<Option<Arc<nbt_core::rag::embedder::LocalEmbedder>>>> =
                Arc::new(Mutex::new(None));

            let (extraction_tx, extraction_rx) = tokio::sync::mpsc::unbounded_channel();
            let app_handle = app.handle().clone();
            let worker_db_path = db_path.clone();
            tauri::async_runtime::spawn(commands::run_extraction_queue_worker(
                app_handle,
                worker_db_path,
                extraction_rx,
            ));

            let (embedding_tx, embedding_rx) = tokio::sync::mpsc::unbounded_channel();
            // Resume any Stage-1 parsed reports that still need background Stage-2 ONNX embeddings
            if let Ok(mut stmt) = conn.prepare(
                "SELECT id, company_id, title FROM reports WHERE parse_status = 'parsed' ORDER BY created_at ASC",
            ) {
                if let Ok(rows) = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                }) {
                    for row in rows.flatten() {
                        let _ = embedding_tx.send(commands::EmbeddingQueueJob {
                            report_id: row.0,
                            company_id: row.1,
                            title: row.2,
                        });
                    }
                }
            }

            let app_handle_emb = app.handle().clone();
            let worker_db_path_emb = db_path.clone();
            let worker_embedder = shared_embedder.clone();
            tauri::async_runtime::spawn(commands::run_embedding_queue_worker(
                app_handle_emb,
                worker_db_path_emb,
                worker_embedder,
                embedding_rx,
            ));

            app.manage(AppState {
                db_path,
                pdfs_dir,
                embedder: shared_embedder,
                extraction_tx,
                embedding_tx,
                batch_cancel: Arc::new(AtomicBool::new(false)),
                batch_running: Arc::new(AtomicBool::new(false)),
                pending_update: tokio::sync::Mutex::new(None),
                agent_cancel_map: Arc::new(Mutex::new(std::collections::HashMap::new())),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::search_stocks,
            commands::list_watchlist,
            commands::add_to_watchlist,
            commands::remove_from_watchlist,
            commands::refresh_company_market_data,
            commands::get_valuation_dashboard,
            commands::list_major_events,
            commands::mark_event_read,
            commands::mark_all_events_read,
            commands::fetch_cninfo_reports,
            commands::download_and_index_report,
            commands::start_batch_report_download,
            commands::cancel_batch_report_download,
            commands::import_local_pdf,
            commands::list_company_reports,
            commands::get_report_sections,
            commands::read_report_pdf_bytes,
            commands::hybrid_search_reports,
            commands::run_playbook_or_qa,
            commands::list_playbooks,
            commands::get_embedder_status,
            commands::test_local_embedding,
            commands::test_llm_connection,
            commands::get_api_usage_dashboard,
            commands::fetch_api_balance,
            commands::clear_api_usage_logs,
            commands::get_financial_metrics,
            commands::save_verified_metric,
            commands::enqueue_metrics_extraction,
            commands::rerun_accounting_checks,
            commands::export_metrics_xlsx,
            commands::export_company_finpack,
            commands::import_company_finpack,
            commands::get_app_settings,
            commands::save_app_settings,
            commands::get_mcp_config_snippet,
            commands::check_app_update,
            commands::install_app_update,
            commands_matrix::list_matrix_templates,
            commands_matrix::save_matrix_template,
            commands_matrix::delete_matrix_template,
            commands_matrix::list_matrix_report_options,
            commands_matrix::list_matrix_runs,
            commands_matrix::get_matrix_run_detail,
            commands_matrix::delete_matrix_run,
            commands_matrix::start_matrix_run,
            commands_matrix::retry_matrix_cell,
            commands_matrix::export_matrix_xlsx,
            commands_diff::compute_report_section_diff,
            commands_diff::list_promise_audits,
            commands_diff::run_promise_audit,
            commands_diff::delete_promise_audit,
            commands_agent::get_agent_skill_doc,
            commands_agent::list_agent_sessions,
            commands_agent::create_agent_session,
            commands_agent::delete_agent_session,
            commands_agent::get_agent_session_messages,
            commands_agent::send_agent_message,
            commands_agent::stop_agent_run,
            commands_agent::rename_agent_session,
            commands_agent::compact_agent_session,
            commands_agent::export_agent_session_markdown,
        ])
        .run(tauri::generate_context!())
        .expect("error while running 年报通 application");
}
