//! Tauri IPC commands for the built-in Read-Only Investment Research Agent.
//! Runs asynchronously in the background so switching tabs never interrupts or loses progress.

use crate::commands::AppState;
use nbt_core::agent::{
    compact_agent_session_for_db_path, create_agent_session as db_create_session,
    default_global_breaker, delete_agent_session as db_delete_session,
    export_agent_session_markdown as core_export_session_md,
    get_agent_session_messages as db_get_messages, get_agent_skill_doc as core_get_skill_doc,
    list_agent_sessions as db_list_sessions, prepare_agent_turn,
    rename_agent_session as db_rename_session, run_agent_turn_for_db_path,
};
use nbt_core::llm::usage::with_usage_module;
use nbt_core::llm::RetryPolicy;
use nbt_core::models::{
    AgentMessage, AgentRunFinishedEvent, AgentSendAccepted, AgentSendRequest, AgentSession,
    AgentSkillDoc, AgentStepEvent,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};

#[tauri::command]
pub fn get_agent_skill_doc() -> AgentSkillDoc {
    core_get_skill_doc()
}

#[tauri::command]
pub fn list_agent_sessions(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<AgentSession>, String> {
    let conn = state.open_conn()?;
    db_list_sessions(&conn, limit.unwrap_or(30)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn create_agent_session(
    state: State<'_, AppState>,
    title: Option<String>,
    scope_mode: String,
    company_id: Option<String>,
) -> Result<AgentSession, String> {
    let conn = state.open_conn()?;
    db_create_session(&conn, title.as_deref(), &scope_mode, company_id.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_agent_session(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<(), String> {
    if let Ok(mut map) = state.agent_cancel_map.lock() {
        if let Some(flag) = map.remove(&session_id) {
            flag.store(true, Ordering::Relaxed);
        }
    }
    let conn = state.open_conn()?;
    db_delete_session(&conn, &session_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_agent_session_messages(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Vec<AgentMessage>, String> {
    let conn = state.open_conn()?;
    db_get_messages(&conn, &session_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn stop_agent_run(state: State<'_, AppState>, session_id: String) -> Result<bool, String> {
    let map = state
        .agent_cancel_map
        .lock()
        .map_err(|_| "获取取消状态锁失败".to_string())?;
    if let Some(flag) = map.get(&session_id) {
        flag.store(true, Ordering::Relaxed);
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
pub fn rename_agent_session(
    state: State<'_, AppState>,
    session_id: String,
    new_title: String,
) -> Result<AgentSession, String> {
    let conn = state.open_conn()?;
    db_rename_session(&conn, &session_id, &new_title).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn compact_agent_session(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<AgentSession, String> {
    let db_path = state.db_path.clone();
    with_usage_module(
        "compact",
        compact_agent_session_for_db_path(
            &db_path,
            &session_id,
            RetryPolicy::default(),
            default_global_breaker(),
        ),
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn export_agent_session_markdown(
    state: State<'_, AppState>,
    session_id: String,
    out_path: String,
) -> Result<String, String> {
    let conn = state.open_conn()?;
    core_export_session_md(&conn, &session_id, &PathBuf::from(out_path)).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn send_agent_message(
    app: AppHandle,
    state: State<'_, AppState>,
    request: AgentSendRequest,
) -> Result<AgentSendAccepted, String> {
    let accepted = {
        let conn = state.open_conn()?;
        prepare_agent_turn(&conn, &request).map_err(|e| e.to_string())?
    };

    let session_id = accepted.session.id.clone();
    let message_id = accepted.assistant_message.id.clone();
    let cancel_flag = Arc::new(AtomicBool::new(false));
    {
        if let Ok(mut map) = state.agent_cancel_map.lock() {
            if let Some(prev) = map.insert(session_id.clone(), cancel_flag.clone()) {
                prev.store(true, Ordering::Relaxed);
            }
        }
    }

    let db_path = state.db_path.clone();
    let embedder = state.get_or_load_embedder();
    let cancel_map = state.agent_cancel_map.clone();
    let req_clone = request.clone();
    let app_clone = app.clone();
    let sid_bg = session_id.clone();
    let mid_bg = message_id.clone();
    let session_title_bg = accepted.session.title.clone();

    tauri::async_runtime::spawn(async move {
        let app_step = app_clone.clone();
        let res = with_usage_module(
            "agent",
            run_agent_turn_for_db_path(
                &db_path,
                embedder,
                &sid_bg,
                &mid_bg,
                &req_clone,
                cancel_flag,
                RetryPolicy::default(),
                default_global_breaker(),
                move |ev: AgentStepEvent| {
                    let _ = app_step.emit("agent-step-event", &ev);
                },
            ),
        )
        .await;

        if let Ok(mut map) = cancel_map.lock() {
            map.remove(&sid_bg);
        }

        match res {
            Ok(finished) => {
                let _ = app_clone.emit("agent-run-finished", &finished);
            }
            Err(err) => {
                let _ = app_clone.emit(
                    "agent-run-finished",
                    &AgentRunFinishedEvent {
                        session_id: sid_bg,
                        session_title: session_title_bg,
                        message_id: mid_bg,
                        status: "failed".to_string(),
                        citation_count: 0,
                        tool_count: 0,
                        provider_used: "error".to_string(),
                        summary: format!("智能体运行异常：{}", err),
                    },
                );
            }
        }
    });

    Ok(accepted)
}
