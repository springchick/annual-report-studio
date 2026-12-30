//! Built-in Pure Rust Read-Only Investment Research Agent (inspired by `pi`'s minimal tool loop).
//!
//! Safety guarantee:
//! - Equipped with an explicit `AGENT_SKILL.md` constitution.
//! - Structurally restricted to 8 read-only SQLite query tools (`tools::ALLOWED_READ_ONLY_TOOLS`).
//! - Persists multi-turn sessions & tool traces in SQLite (`agent_sessions` / `agent_messages`).
//! - Runs asynchronously with cancellation so switching frontend tabs never drops in-flight analyses.

pub mod tools;

use crate::db::{get_company_by_id, list_playbooks, load_effective_app_settings, open_database};
use crate::llm::{
    call_llm_text_raw, call_llm_with_tools, global_breaker, resolve_chat_endpoint, CircuitBreaker,
    LlmChatTurn, LlmUsageStats, RetryPolicy,
};
use crate::models::{
    AgentMessage, AgentRunFinishedEvent, AgentSendAccepted, AgentSendRequest, AgentSession,
    AgentSkillDoc, AgentStepEvent, AgentToolCallTrace, Citation,
};
use crate::rag::embedder::LocalEmbedder;
use crate::rag::hybrid::list_company_reports;
use anyhow::{anyhow, Result};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::json;
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tools::{execute_read_only_tool, read_only_tool_specs, ALLOWED_READ_ONLY_TOOLS};

pub const AGENT_SKILL_MD: &str = include_str!("AGENT_SKILL.md");
pub const MAX_AGENT_TOOL_STEPS: usize = 8;

pub fn get_agent_skill_doc() -> AgentSkillDoc {
    AgentSkillDoc {
        title: "年报通 · 内置纯只读投研智能体守则".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        mode: "read_only".to_string(),
        allowed_tools: ALLOWED_READ_ONLY_TOOLS
            .iter()
            .map(|s| s.to_string())
            .collect(),
        forbidden_actions: vec![
            "禁止修改任何软件设置与 API Key（请在右上角「设置」页操作）".to_string(),
            "禁止增删自选股、下载/删除文件或执行任何 Shell 命令".to_string(),
            "禁止覆盖任何用户已锁定为 human_verified 的财务指标记录".to_string(),
            "软件配置、插件安装与开发维护请使用外部 Antigravity".to_string(),
        ],
        markdown: AGENT_SKILL_MD.to_string(),
    }
}

fn derive_session_title(
    message: &str,
    skill_name: Option<&str>,
    company_name: Option<&str>,
) -> String {
    let base = if let Some(sn) = skill_name.filter(|s| !s.trim().is_empty()) {
        sn.trim().to_string()
    } else {
        let trimmed = message.trim();
        let first_line = trimmed.lines().next().unwrap_or(trimmed);
        let short: String = first_line.chars().take(26).collect();
        if first_line.chars().count() > 26 {
            format!("{}…", short)
        } else if short.is_empty() {
            "新建投研对话".to_string()
        } else {
            short
        }
    };
    if let Some(cname) = company_name.filter(|s| !s.trim().is_empty()) {
        if !base.contains(cname) {
            return format!("{} · {}", cname, base);
        }
    }
    base
}

fn row_to_session(r: &rusqlite::Row<'_>) -> rusqlite::Result<AgentSession> {
    let compacted_len: i64 = r.get(7).unwrap_or(0);
    Ok(AgentSession {
        id: r.get(0)?,
        title: r.get(1)?,
        scope_mode: r.get(2)?,
        company_id: r.get(3)?,
        company_name: r.get(4)?,
        status: r.get(5)?,
        message_count: r.get::<_, i64>(6)?.max(0) as usize,
        has_compacted_summary: compacted_len > 0,
        total_prompt_tokens: r.get::<_, i64>(8).unwrap_or(0).max(0) as u64,
        total_cached_tokens: r.get::<_, i64>(9).unwrap_or(0).max(0) as u64,
        created_at: r.get(10)?,
        updated_at: r.get(11)?,
    })
}

fn row_to_message(r: &rusqlite::Row<'_>) -> rusqlite::Result<AgentMessage> {
    let tool_raw: String = r.get(4)?;
    let cit_raw: String = r.get(5)?;
    let tool_calls: Vec<AgentToolCallTrace> =
        serde_json::from_str(&tool_raw).unwrap_or_default();
    let citations: Vec<Citation> = serde_json::from_str(&cit_raw).unwrap_or_default();
    Ok(AgentMessage {
        id: r.get(0)?,
        session_id: r.get(1)?,
        role: r.get(2)?,
        content_md: r.get(3)?,
        skill_slug: r.get(6)?,
        tool_calls,
        citations,
        provider_used: r.get(7)?,
        status: r.get(8)?,
        error_message: r.get(9)?,
        prompt_tokens: r.get::<_, i64>(10).unwrap_or(0).max(0) as u64,
        cached_tokens: r.get::<_, i64>(11).unwrap_or(0).max(0) as u64,
        completion_tokens: r.get::<_, i64>(12).unwrap_or(0).max(0) as u64,
        created_at: r.get(13)?,
        updated_at: r.get(14)?,
    })
}

pub fn list_agent_sessions(conn: &Connection, limit: usize) -> Result<Vec<AgentSession>> {
    // Also surface any legacy `qa_history` entries once into a read-only archive session if no agent_sessions exist yet
    migrate_legacy_qa_history_if_needed(conn)?;

    let mut stmt = conn.prepare(
        "SELECT s.id, s.title, s.scope_mode, s.company_id, s.company_name, s.status,
                (SELECT COUNT(*) FROM agent_messages m WHERE m.session_id = s.id) AS msg_cnt,
                LENGTH(COALESCE(s.compacted_summary, '')) AS compacted_len,
                COALESCE((SELECT SUM(m.prompt_tokens) FROM agent_messages m WHERE m.session_id = s.id), 0) AS sum_prompt,
                COALESCE((SELECT SUM(m.cached_tokens) FROM agent_messages m WHERE m.session_id = s.id), 0) AS sum_cached,
                s.created_at, s.updated_at
         FROM agent_sessions s
         ORDER BY s.updated_at DESC
         LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![limit.clamp(1, 100) as i64], row_to_session)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn migrate_legacy_qa_history_if_needed(conn: &Connection) -> Result<()> {
    let existing_sessions: i64 = conn
        .query_row("SELECT COUNT(*) FROM agent_sessions", [], |r| r.get(0))
        .unwrap_or(0);
    if existing_sessions > 0 {
        return Ok(());
    }
    let mut stmt = conn.prepare(
        "SELECT id, company_id, mode, question, answer_md, citations_json, created_at
         FROM qa_history
         ORDER BY created_at DESC
         LIMIT 10",
    )?;
    let legacy_rows: Vec<(String, Option<String>, String, String, String, String, String)> = stmt
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?
        .filter_map(Result::ok)
        .collect();

    if legacy_rows.is_empty() {
        return Ok(());
    }

    let tx = conn.unchecked_transaction()?;
    for (qid, company_id, _mode, question, answer_md, citations_json, created_at) in legacy_rows {
        let company_name = company_id
            .as_deref()
            .and_then(|cid| get_company_by_id(&tx, cid).ok().flatten())
            .map(|c| c.name);
        let sid = format!("legacy-{}", qid);
        let title = derive_session_title(&question, None, company_name.as_deref());
        let _ = tx.execute(
            "INSERT OR IGNORE INTO agent_sessions (id, title, scope_mode, company_id, company_name, status, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'completed', ?6, ?6)",
            params![
                sid,
                title,
                if company_id.is_some() { "company" } else { "global" },
                company_id,
                company_name,
                created_at
            ],
        );
        let _ = tx.execute(
            "INSERT OR IGNORE INTO agent_messages (id, session_id, role, content_md, skill_slug, tool_calls_json, citations_json, provider_used, status, error_message, created_at, updated_at)
             VALUES (?1, ?2, 'user', ?3, NULL, '[]', '[]', NULL, 'done', NULL, ?4, ?4)",
            params![format!("{}-u", sid), sid, question, created_at],
        );
        let _ = tx.execute(
            "INSERT OR IGNORE INTO agent_messages (id, session_id, role, content_md, skill_slug, tool_calls_json, citations_json, provider_used, status, error_message, created_at, updated_at)
             VALUES (?1, ?2, 'assistant', ?3, NULL, '[]', ?4, 'legacy_qa', 'done', NULL, ?5, ?5)",
            params![format!("{}-a", sid), sid, answer_md, citations_json, created_at],
        );
    }
    tx.commit()?;
    Ok(())
}

pub fn get_agent_session(conn: &Connection, session_id: &str) -> Result<Option<AgentSession>> {
    conn.query_row(
        "SELECT s.id, s.title, s.scope_mode, s.company_id, s.company_name, s.status,
                (SELECT COUNT(*) FROM agent_messages m WHERE m.session_id = s.id) AS msg_cnt,
                LENGTH(COALESCE(s.compacted_summary, '')) AS compacted_len,
                COALESCE((SELECT SUM(m.prompt_tokens) FROM agent_messages m WHERE m.session_id = s.id), 0) AS sum_prompt,
                COALESCE((SELECT SUM(m.cached_tokens) FROM agent_messages m WHERE m.session_id = s.id), 0) AS sum_cached,
                s.created_at, s.updated_at
         FROM agent_sessions s
         WHERE s.id = ?1",
        params![session_id],
        row_to_session,
    )
    .optional()
    .map_err(Into::into)
}

pub fn rename_agent_session(
    conn: &Connection,
    session_id: &str,
    new_title: &str,
) -> Result<AgentSession> {
    let trimmed = new_title.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("会话标题不能为空"));
    }
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE agent_sessions SET title = ?1, updated_at = ?2 WHERE id = ?3",
        params![trimmed, now, session_id],
    )?;
    get_agent_session(conn, session_id)?.ok_or_else(|| anyhow!("会话不存在: {}", session_id))
}

pub fn export_agent_session_markdown(
    conn: &Connection,
    session_id: &str,
    out_path: &Path,
) -> Result<String> {
    let sess = get_agent_session(conn, session_id)?
        .ok_or_else(|| anyhow!("会话不存在: {}", session_id))?;
    let msgs = get_agent_session_messages(conn, session_id)?;
    let mut md = format!(
        "# {}\n\n> 导出自「年报通」内置只读投研智能体 · 作用范围：{}\n\n---\n\n",
        sess.title,
        if sess.scope_mode == "global" {
            "全库跨公司对比"
        } else {
            sess.company_name.as_deref().unwrap_or("单标的")
        }
    );
    for m in &msgs {
        if m.role == "user" {
            md.push_str(&format!("## 提问\n\n{}\n\n", m.content_md));
        } else {
            md.push_str("## 智能体研判\n\n");
            if !m.tool_calls.is_empty() {
                let tools_str: Vec<String> = m
                    .tool_calls
                    .iter()
                    .map(|t| format!("`{}`（{}）", t.tool_name, t.result_summary))
                    .collect();
                md.push_str(&format!("> 只读工具轨迹：{}\n\n", tools_str.join(" → ")));
            }
            md.push_str(&m.content_md);
            md.push_str("\n\n---\n\n");
        }
    }
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(out_path, md)?;
    Ok(out_path.to_string_lossy().to_string())
}

pub fn create_agent_session(
    conn: &Connection,
    title: Option<&str>,
    scope_mode: &str,
    company_id: Option<&str>,
) -> Result<AgentSession> {
    let now = Utc::now().to_rfc3339();
    let id = format!("ag-{}", uuid::Uuid::new_v4());
    let normalized_scope = if scope_mode == "global" {
        "global"
    } else {
        "company"
    };
    let company_name = company_id
        .and_then(|cid| get_company_by_id(conn, cid).ok().flatten())
        .map(|c| c.name);
    let final_title = title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            if let Some(ref cname) = company_name {
                format!("{} · 新建投研对话", cname)
            } else {
                "全库跨公司投研对话".to_string()
            }
        });

    conn.execute(
        "INSERT INTO agent_sessions (id, title, scope_mode, company_id, company_name, status, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 'idle', ?6, ?6)",
        params![id, final_title, normalized_scope, company_id, company_name, now],
    )?;

    get_agent_session(conn, &id)?.ok_or_else(|| anyhow!("创建 Agent 会话失败"))
}

pub fn delete_agent_session(conn: &Connection, session_id: &str) -> Result<()> {
    conn.execute("DELETE FROM agent_sessions WHERE id = ?1", params![session_id])?;
    Ok(())
}

pub fn get_agent_session_messages(conn: &Connection, session_id: &str) -> Result<Vec<AgentMessage>> {
    let mut stmt = conn.prepare(
        "SELECT id, session_id, role, content_md, tool_calls_json, citations_json,
                skill_slug, provider_used, status, error_message,
                prompt_tokens, cached_tokens, completion_tokens, created_at, updated_at
         FROM agent_messages
         WHERE session_id = ?1
         ORDER BY created_at ASC, rowid ASC",
    )?;
    let rows = stmt.query_map(params![session_id], row_to_message)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn get_agent_message(conn: &Connection, message_id: &str) -> Result<Option<AgentMessage>> {
    conn.query_row(
        "SELECT id, session_id, role, content_md, tool_calls_json, citations_json,
                skill_slug, provider_used, status, error_message,
                prompt_tokens, cached_tokens, completion_tokens, created_at, updated_at
         FROM agent_messages
         WHERE id = ?1",
        params![message_id],
        row_to_message,
    )
    .optional()
    .map_err(Into::into)
}

/// Persists the user message and an initial `running` assistant placeholder before spawning the background loop.
pub fn prepare_agent_turn(conn: &Connection, req: &AgentSendRequest) -> Result<AgentSendAccepted> {
    let playbooks = list_playbooks(conn).unwrap_or_default();
    let matched_pb = req
        .skill_slug
        .as_deref()
        .and_then(|slug| playbooks.into_iter().find(|p| p.slug == slug));
    let skill_name = matched_pb.as_ref().map(|p| p.name.clone());

    let user_text = if !req.message.trim().is_empty() {
        req.message.trim().to_string()
    } else if let Some(ref sn) = skill_name {
        format!("请运行投研技能「{}」", sn)
    } else {
        return Err(anyhow!("请输入投研问题或选择一个投研技能"));
    };

    let company_name = req
        .company_id
        .as_deref()
        .and_then(|cid| get_company_by_id(conn, cid).ok().flatten())
        .map(|c| c.name);

    let session = if let Some(sid) = req
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(existing) = get_agent_session(conn, sid)? {
            // Update title if it's still a default empty session
            let now = Utc::now().to_rfc3339();
            let normalized_scope = if req.scope_mode == "global" {
                "global"
            } else {
                "company"
            };
            let new_title = if existing.message_count == 0 {
                derive_session_title(&user_text, skill_name.as_deref(), company_name.as_deref())
            } else {
                existing.title.clone()
            };
            conn.execute(
                "UPDATE agent_sessions SET title = ?1, scope_mode = ?2, company_id = COALESCE(?3, company_id),
                        company_name = COALESCE(?4, company_name), status = 'running', updated_at = ?5
                 WHERE id = ?6",
                params![
                    new_title,
                    normalized_scope,
                    req.company_id,
                    company_name,
                    now,
                    existing.id
                ],
            )?;
            get_agent_session(conn, &existing.id)?.ok_or_else(|| anyhow!("读取会话失败"))?
        } else {
            let title =
                derive_session_title(&user_text, skill_name.as_deref(), company_name.as_deref());
            create_agent_session(conn, Some(&title), &req.scope_mode, req.company_id.as_deref())?
        }
    } else {
        let title =
            derive_session_title(&user_text, skill_name.as_deref(), company_name.as_deref());
        create_agent_session(conn, Some(&title), &req.scope_mode, req.company_id.as_deref())?
    };

    let now_u = Utc::now().to_rfc3339();
    let user_msg_id = format!("msg-u-{}", uuid::Uuid::new_v4());
    conn.execute(
        "INSERT INTO agent_messages (id, session_id, role, content_md, skill_slug, tool_calls_json, citations_json, provider_used, status, error_message, created_at, updated_at)
         VALUES (?1, ?2, 'user', ?3, ?4, '[]', '[]', NULL, 'done', NULL, ?5, ?5)",
        params![user_msg_id, session.id, user_text, req.skill_slug, now_u],
    )?;

    let now_a = Utc::now().to_rfc3339();
    let asst_msg_id = format!("msg-a-{}", uuid::Uuid::new_v4());
    conn.execute(
        "INSERT INTO agent_messages (id, session_id, role, content_md, skill_slug, tool_calls_json, citations_json, provider_used, status, error_message, created_at, updated_at)
         VALUES (?1, ?2, 'assistant', '', ?3, '[]', '[]', NULL, 'running', NULL, ?4, ?4)",
        params![asst_msg_id, session.id, req.skill_slug, now_a],
    )?;
    conn.execute(
        "UPDATE agent_sessions SET status = 'running', updated_at = ?1 WHERE id = ?2",
        params![now_a, session.id],
    )?;

    let session = get_agent_session(conn, &session.id)?.ok_or_else(|| anyhow!("读取会话失败"))?;
    let user_message =
        get_agent_message(conn, &user_msg_id)?.ok_or_else(|| anyhow!("读取用户消息失败"))?;
    let assistant_message =
        get_agent_message(conn, &asst_msg_id)?.ok_or_else(|| anyhow!("读取助手消息失败"))?;

    Ok(AgentSendAccepted {
        session,
        user_message,
        assistant_message,
    })
}

fn persist_assistant_progress(
    conn: &Connection,
    session_id: &str,
    message_id: &str,
    content_md: &str,
    traces: &[AgentToolCallTrace],
    citations: &[Citation],
    provider_used: Option<&str>,
    msg_status: &str,
    session_status: &str,
    error_message: Option<&str>,
    usage: &LlmUsageStats,
) -> Result<AgentMessage> {
    let now = Utc::now().to_rfc3339();
    let traces_json = serde_json::to_string(traces)?;
    let cits_json = serde_json::to_string(citations)?;
    conn.execute(
        "UPDATE agent_messages
         SET content_md = ?1, tool_calls_json = ?2, citations_json = ?3,
             provider_used = ?4, status = ?5, error_message = ?6,
             prompt_tokens = ?7, cached_tokens = ?8, completion_tokens = ?9, updated_at = ?10
         WHERE id = ?11",
        params![
            content_md,
            traces_json,
            cits_json,
            provider_used,
            msg_status,
            error_message,
            usage.prompt_tokens as i64,
            usage.cached_tokens as i64,
            usage.completion_tokens as i64,
            now,
            message_id
        ],
    )?;
    conn.execute(
        "UPDATE agent_sessions SET status = ?1, updated_at = ?2 WHERE id = ?3",
        params![session_status, now, session_id],
    )?;
    get_agent_message(conn, message_id)?.ok_or_else(|| anyhow!("更新助手消息后读取失败"))
}

fn dedup_citations(citations: Vec<Citation>) -> Vec<Citation> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for c in citations {
        let key = format!("{}:{}", c.report_id, c.page_number);
        if seen.insert(key) {
            out.push(c);
        }
    }
    out
}

/// Strictly static system prompt across ALL sessions and ALL turns so DeepSeek / OpenAI / Gemini
/// automatic prefix prompt caching hits on `(system + tools)` every single time!
pub fn static_system_prompt() -> &'static str {
    AGENT_SKILL_MD
}

/// Build the per-turn user message envelope containing session scope metadata and optional Skill instructions,
/// keeping `system` and all earlier conversation turns byte-for-byte immutable for maximum prefix cache hit rate.
fn format_turn_user_envelope(
    conn: &Connection,
    scope_mode: &str,
    company_id: Option<&str>,
    report_id: Option<&str>,
    skill_prompt: Option<&str>,
    raw_user_text: &str,
) -> String {
    let mut ctx = String::new();
    if scope_mode == "global" {
        ctx.push_str("[上下文: 全库跨公司对比模式]\n");
    } else if let Some(cid) = company_id {
        if let Ok(Some(comp)) = get_company_by_id(conn, cid) {
            let reps = list_company_reports(conn, &comp.id).unwrap_or_default();
            let years: Vec<String> = reps
                .iter()
                .map(|r| format!("{}({}:id={})", r.fiscal_year, r.report_type, r.id))
                .collect();
            ctx.push_str(&format!(
                "[上下文: 锁定标的={}({}) | 市场={} | 已入库报告={}]\n",
                comp.name,
                comp.code,
                comp.market,
                if years.is_empty() {
                    "暂无".to_string()
                } else {
                    years.join("、")
                }
            ));
        }
    }
    if let Some(rid) = report_id.filter(|s| !s.trim().is_empty()) {
        ctx.push_str(&format!("[聚焦报告ID: {}]\n", rid));
    }
    if let Some(sp) = skill_prompt.filter(|s| !s.trim().is_empty()) {
        ctx.push_str("\n【本次激活投研技能指令】\n");
        ctx.push_str(sp);
        ctx.push_str("\n\n【用户请求】\n");
    }
    ctx.push_str(raw_user_text);
    ctx
}

/// Compact older conversation messages in `session_id` into a single frozen summary anchor
/// (`compacted_summary` + `compacted_before_rowid`) so subsequent turns start from a concise,
/// prefix-cache-friendly context without sliding-window cache invalidation.
pub async fn compact_agent_session_for_db_path(
    db_path: &Path,
    session_id: &str,
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
) -> Result<AgentSession> {
    let (settings, prev_summary, rows_to_compact, max_rowid) = {
        let conn = open_database(db_path)?;
        let s = load_effective_app_settings(&conn)?;
        let (prev_sum, prev_before): (String, i64) = conn
            .query_row(
                "SELECT COALESCE(compacted_summary, ''), COALESCE(compacted_before_rowid, 0)
                 FROM agent_sessions WHERE id = ?1",
                params![session_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| anyhow!("会话不存在: {}", session_id))?;

        let mut stmt = conn.prepare(
            "SELECT rowid, role, content_md
             FROM agent_messages
             WHERE session_id = ?1 AND rowid > ?2 AND status = 'done' AND TRIM(content_md) != ''
             ORDER BY rowid ASC",
        )?;
        let list: Vec<(i64, String, String)> = stmt
            .query_map(params![session_id, prev_before], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .filter_map(Result::ok)
            .collect();
        let max_id = list.last().map(|x| x.0).unwrap_or(prev_before);
        (s, prev_sum, list, max_id)
    };

    if rows_to_compact.is_empty() {
        let conn = open_database(db_path)?;
        return get_agent_session(&conn, session_id)?
            .ok_or_else(|| anyhow!("会话不存在: {}", session_id));
    }

    let mut transcript = String::new();
    if !prev_summary.trim().is_empty() {
        transcript.push_str("【历史摘要】\n");
        transcript.push_str(&prev_summary);
        transcript.push_str("\n\n");
    }
    transcript.push_str("【新增待压缩对话】\n");
    for (_, role, content) in &rows_to_compact {
        let tag = if role == "user" { "用户" } else { "智能体" };
        let clipped: String = content.chars().take(1800).collect();
        transcript.push_str(&format!("- {}: {}\n", tag, clipped));
    }

    let summary_md = if let Some(ep) = resolve_chat_endpoint(&settings) {
        if !breaker.is_open() {
            let sys = "你是严谨的投研会话上下文压缩器。请将以下多轮投研对话提炼为一份精炼、高密度、保留所有核心公司代码、关键财务数字、结论与 [YYYY年报 Pxx] 页码引用的中文结构化摘要（控制在 600 字以内），用于后续对话前缀缓存复用。";
            match call_llm_text_raw(&ep, sys, &transcript, retry, breaker).await {
                Ok(s) if !s.trim().is_empty() => s.trim().to_string(),
                _ => deterministic_compact_summary(&prev_summary, &rows_to_compact),
            }
        } else {
            deterministic_compact_summary(&prev_summary, &rows_to_compact)
        }
    } else {
        deterministic_compact_summary(&prev_summary, &rows_to_compact)
    };

    let conn = open_database(db_path)?;
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE agent_sessions
         SET compacted_summary = ?1, compacted_before_rowid = ?2, updated_at = ?3
         WHERE id = ?4",
        params![summary_md, max_rowid, now, session_id],
    )?;
    get_agent_session(&conn, session_id)?.ok_or_else(|| anyhow!("压缩后读取会话失败"))
}

fn deterministic_compact_summary(
    prev_summary: &str,
    rows: &[(i64, String, String)],
) -> String {
    let mut out = String::new();
    if !prev_summary.trim().is_empty() {
        let kept: String = prev_summary.chars().take(600).collect();
        out.push_str(&kept);
        out.push('\n');
    }
    for (_, role, content) in rows {
        let tag = if role == "user" { "问" } else { "答" };
        let short: String = content.replace('\n', " ").chars().take(160).collect();
        out.push_str(&format!("- {}：{}\n", tag, short));
    }
    out
}

fn build_offline_agent_answer(
    conn: &Connection,
    embedder: Option<&LocalEmbedder>,
    user_query: &str,
    company_id: Option<&str>,
    locked_company_only: bool,
    reason: &str,
) -> (String, Vec<AgentToolCallTrace>, Vec<Citation>) {
    let mut traces = Vec::new();
    let mut all_citations = Vec::new();
    let mut md = format!("> **离线只读检索模式**：{}\n\n", reason);

    // 1. Query structured metrics if company is available
    let mut metrics_note = String::new();
    if let Some(cid) = company_id {
        if let Ok(Some(comp)) = get_company_by_id(conn, cid) {
            let t0 = Instant::now();
            let args = json!({ "code": comp.code, "restated": true });
            let out = execute_read_only_tool(
                conn,
                embedder,
                "query_financial_metrics",
                &args,
                company_id,
                locked_company_only,
            );
            traces.push(AgentToolCallTrace {
                call_id: "offline-metrics".to_string(),
                tool_name: "query_financial_metrics".to_string(),
                arguments_json: args.to_string(),
                status: if out.ok { "ok" } else { "error" }.to_string(),
                elapsed_ms: t0.elapsed().as_millis() as u64,
                result_summary: out.summary.clone(),
            });
            all_citations.extend(out.citations);
            if out.ok {
                metrics_note = format!("- **财务指标台账**：{}\n", out.summary);
            }
        }
    }

    // 2. Hybrid search annual reports (default Narrative scope)
    let t1 = Instant::now();
    let search_args = json!({
        "query": user_query,
        "scope": "narrative",
        "top_k": 6
    });
    let search_out = execute_read_only_tool(
        conn,
        embedder,
        "search_annual_reports",
        &search_args,
        company_id,
        locked_company_only,
    );
    traces.push(AgentToolCallTrace {
        call_id: "offline-search".to_string(),
        tool_name: "search_annual_reports".to_string(),
        arguments_json: search_args.to_string(),
        status: if search_out.ok { "ok" } else { "error" }.to_string(),
        elapsed_ms: t1.elapsed().as_millis() as u64,
        result_summary: search_out.summary.clone(),
    });
    all_citations.extend(search_out.citations);

    md.push_str(&format!("### 问题：{}\n\n", user_query));
    if !metrics_note.is_empty() {
        md.push_str(&metrics_note);
        md.push('\n');
    }

    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&search_out.payload_json) {
        if let Some(hits) = parsed.get("hits").and_then(|v| v.as_array()) {
            if hits.is_empty() {
                md.push_str("本地年报库未检索到匹配切片。请先在「年报研读」下载并索引至少一份年报 PDF。\n");
            } else {
                md.push_str("### 本地检索命中的高相关原文证据\n\n");
                for (i, h) in hits.iter().enumerate() {
                    let cit = h.get("citation").and_then(|v| v.as_str()).unwrap_or("年报");
                    let sec = h
                        .get("section_title")
                        .and_then(|v| v.as_str())
                        .unwrap_or("正文");
                    let content = h.get("content").and_then(|v| v.as_str()).unwrap_or("");
                    let snippet: String = content.chars().take(280).collect();
                    md.push_str(&format!(
                        "{}. **[{}]** · *{}*\n   > {}\n\n",
                        i + 1,
                        cit,
                        sec,
                        snippet.replace('\n', " ")
                    ));
                }
            }
        }
    }

    (md, traces, dedup_citations(all_citations))
}

/// Core multi-turn Read-Only Agent loop designed to run safely in a background task.
pub async fn run_agent_turn_for_db_path<F>(
    db_path: &Path,
    embedder: Option<Arc<LocalEmbedder>>,
    session_id: &str,
    message_id: &str,
    request: &AgentSendRequest,
    cancel_flag: Arc<AtomicBool>,
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
    mut on_step: F,
) -> Result<AgentRunFinishedEvent>
where
    F: FnMut(AgentStepEvent),
{
    // Load append-only conversation prefix (preserving byte-identical history for API prefix caching!)
    let (settings, mut turns, session_title, user_display_text) = {
        let conn = open_database(db_path)?;
        let s = load_effective_app_settings(&conn)?;
        let playbooks = list_playbooks(&conn).unwrap_or_default();
        let pb = request
            .skill_slug
            .as_deref()
            .and_then(|slug| playbooks.into_iter().find(|p| p.slug == slug));
        let skill_prompt = pb.as_ref().map(|p| p.prompt_template.clone());
        let sess = get_agent_session(&conn, session_id)?
            .ok_or_else(|| anyhow!("会话不存在: {}", session_id))?;

        let (compacted_summary, compacted_before_rowid): (String, i64) = conn
            .query_row(
                "SELECT COALESCE(compacted_summary, ''), COALESCE(compacted_before_rowid, 0)
                 FROM agent_sessions WHERE id = ?1",
                params![session_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or_default();

        let mut stmt = conn.prepare(
            "SELECT rowid, id, role, content_md
             FROM agent_messages
             WHERE session_id = ?1 AND rowid > ?2 AND id != ?3 AND TRIM(content_md) != ''
             ORDER BY rowid ASC",
        )?;
        let raw_hist: Vec<(i64, String, String, String)> = stmt
            .query_map(params![session_id, compacted_before_rowid, message_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .filter_map(Result::ok)
            .collect();

        let mut chat_turns = Vec::new();
        // Fixed session-level anchor (deterministic from session record, never mutates mid-session -> 100% prefix cache stable!)
        let session_anchor = if sess.scope_mode == "global" {
            "[会话模式: 全库跨公司对比]".to_string()
        } else if let Some(ref cid) = sess.company_id {
            if let Ok(Some(comp)) = get_company_by_id(&conn, cid) {
                format!("[会话模式: 锁定标的={}({}) 市场={}]", comp.name, comp.code, comp.market)
            } else {
                format!("[会话模式: 锁定标的={}]", cid)
            }
        } else {
            "[会话模式: 全库跨公司对比]".to_string()
        };

        if !compacted_summary.trim().is_empty() {
            chat_turns.push(LlmChatTurn::User(format!(
                "{}\n【已压缩的前序会话记忆锚点（只读参考）】\n{}",
                session_anchor, compacted_summary
            )));
            chat_turns.push(LlmChatTurn::AssistantText(
                "已加载前序会话压缩摘要，后续将继续严格遵守只读规则与页码溯源规范。".to_string(),
            ));
        } else {
            chat_turns.push(LlmChatTurn::User(session_anchor));
            chat_turns.push(LlmChatTurn::AssistantText(
                "明白，我将严格遵守只读投研守则并仅调用 8 个本地只读工具回答后续问题。".to_string(),
            ));
        }

        let mut last_user_text = request.message.clone();
        let last_idx = raw_hist.len().saturating_sub(1);
        for (idx, (_, _, role, content_md)) in raw_hist.iter().enumerate() {
            if role == "user" {
                last_user_text = content_md.clone();
                if idx == last_idx && skill_prompt.is_some() {
                    let enveloped = format_turn_user_envelope(
                        &conn,
                        &request.scope_mode,
                        request.company_id.as_deref(),
                        request.report_id.as_deref(),
                        skill_prompt.as_deref(),
                        content_md,
                    );
                    chat_turns.push(LlmChatTurn::User(enveloped));
                } else {
                    chat_turns.push(LlmChatTurn::User(content_md.clone()));
                }
            } else {
                chat_turns.push(LlmChatTurn::AssistantText(content_md.clone()));
            }
        }
        (s, chat_turns, sess.title, last_user_text)
    };
    let system_prompt = static_system_prompt();
    let mut cumulative_usage = LlmUsageStats::default();

    let locked_company_only = request.scope_mode != "global";
    let endpoint = resolve_chat_endpoint(&settings);

    // Offline / no API key / open circuit breaker fallback
    if endpoint.is_none() || breaker.is_open() {
        let reason = if breaker.is_open() {
            "付费 API 熔断保护已触发（连续限流/错误），60 秒内自动降级为本地只读检索直出。"
        } else {
            "当前未配置付费 API Key，已执行本地只读混合检索并展示原文证据（可在右上角「设置」填入 DeepSeek / Gemini API Key 启用自主多步投研推理）。"
        };
        let provider = if breaker.is_open() {
            "circuit_breaker_fallback"
        } else {
            "offline_rag"
        };
        let conn = open_database(db_path)?;
        let (md, traces, citations) = build_offline_agent_answer(
            &conn,
            embedder.as_deref(),
            &user_display_text,
            request.company_id.as_deref(),
            locked_company_only,
            reason,
        );
        let updated = persist_assistant_progress(
            &conn,
            session_id,
            message_id,
            &md,
            &traces,
            &citations,
            Some(provider),
            "done",
            "completed",
            None,
            &cumulative_usage,
        )?;
        on_step(AgentStepEvent {
            session_id: session_id.to_string(),
            message_id: message_id.to_string(),
            stage: "done".to_string(),
            step_index: 1,
            label: "本地只读检索完成".to_string(),
            tool_trace: None,
            assistant_message: Some(updated),
        });
        return Ok(AgentRunFinishedEvent {
            session_id: session_id.to_string(),
            session_title,
            message_id: message_id.to_string(),
            status: "done".to_string(),
            citation_count: citations.len(),
            tool_count: traces.len(),
            provider_used: provider.to_string(),
            summary: format!("本地只读检索完成（{} 处原文引用）", citations.len()),
        });
    }

    let ep = endpoint.unwrap();
    let provider_tag = if settings.dev_env_fallback_active {
        format!("{} (dev-env)", ep.provider)
    } else {
        ep.provider.clone()
    };
    let tool_specs = read_only_tool_specs();
    let mut traces: Vec<AgentToolCallTrace> = Vec::new();
    let mut collected_citations: Vec<Citation> = Vec::new();

    for step in 1..=MAX_AGENT_TOOL_STEPS {
        if cancel_flag.load(Ordering::Relaxed) {
            let conn = open_database(db_path)?;
            let final_md = "已由用户手动停止本次投研分析。".to_string();
            let cits = dedup_citations(collected_citations);
            let updated = persist_assistant_progress(
                &conn,
                session_id,
                message_id,
                &final_md,
                &traces,
                &cits,
                Some(&provider_tag),
                "cancelled",
                "cancelled",
                None,
                &cumulative_usage,
            )?;
            on_step(AgentStepEvent {
                session_id: session_id.to_string(),
                message_id: message_id.to_string(),
                stage: "cancelled".to_string(),
                step_index: step,
                label: "已停止生成".to_string(),
                tool_trace: None,
                assistant_message: Some(updated),
            });
            return Ok(AgentRunFinishedEvent {
                session_id: session_id.to_string(),
                session_title,
                message_id: message_id.to_string(),
                status: "cancelled".to_string(),
                citation_count: cits.len(),
                tool_count: traces.len(),
                provider_used: provider_tag,
                summary: "已手动停止本次投研分析".to_string(),
            });
        }

        on_step(AgentStepEvent {
            session_id: session_id.to_string(),
            message_id: message_id.to_string(),
            stage: "thinking".to_string(),
            step_index: step,
            label: if step == 1 {
                "正在规划只读检索步骤…".to_string()
            } else {
                format!("第 {} 轮整合证据与推理…", step)
            },
            tool_trace: None,
            assistant_message: None,
        });

        let llm_res =
            call_llm_with_tools(&ep, system_prompt, &turns, &tool_specs, retry, breaker).await;

        let turn_resp = match llm_res {
            Ok(r) => {
                cumulative_usage.add_assign(&r.usage);
                r
            }
            Err(err) => {
                // Graceful fallback to local read-only evidence so user still gets cited value
                let conn = open_database(db_path)?;
                let reason = format!("付费 API 调用失败（{}），已安全回退为本地只读检索证据。", err);
                let (md, fb_traces, fb_cits) = build_offline_agent_answer(
                    &conn,
                    embedder.as_deref(),
                    &user_display_text,
                    request.company_id.as_deref(),
                    locked_company_only,
                    &reason,
                );
                traces.extend(fb_traces);
                collected_citations.extend(fb_cits);
                let cits = dedup_citations(collected_citations);
                let updated = persist_assistant_progress(
                    &conn,
                    session_id,
                    message_id,
                    &md,
                    &traces,
                    &cits,
                    Some("offline_fallback"),
                    "done",
                    "completed",
                    Some(&err.to_string()),
                    &cumulative_usage,
                )?;
                on_step(AgentStepEvent {
                    session_id: session_id.to_string(),
                    message_id: message_id.to_string(),
                    stage: "done".to_string(),
                    step_index: step,
                    label: "API 异常，已安全回退为本地原文证据".to_string(),
                    tool_trace: None,
                    assistant_message: Some(updated),
                });
                return Ok(AgentRunFinishedEvent {
                    session_id: session_id.to_string(),
                    session_title,
                    message_id: message_id.to_string(),
                    status: "done".to_string(),
                    citation_count: cits.len(),
                    tool_count: traces.len(),
                    provider_used: "offline_fallback".to_string(),
                    summary: format!("API 异常已降级本地证据（{} 处引用）", cits.len()),
                });
            }
        };

        // If no tool calls requested, we have the final grounded answer!
        if turn_resp.tool_calls.is_empty() {
            let final_md = turn_resp
                .content
                .unwrap_or_else(|| "未能生成有效回复，请重试。".to_string());
            let cits = dedup_citations(collected_citations);
            let conn = open_database(db_path)?;
            let updated = persist_assistant_progress(
                &conn,
                session_id,
                message_id,
                &final_md,
                &traces,
                &cits,
                Some(&provider_tag),
                "done",
                "completed",
                None,
                &cumulative_usage,
            )?;
            on_step(AgentStepEvent {
                session_id: session_id.to_string(),
                message_id: message_id.to_string(),
                stage: "done".to_string(),
                step_index: step,
                label: format!("分析完成（调用 {} 次只读工具）", traces.len()),
                tool_trace: None,
                assistant_message: Some(updated),
            });
            return Ok(AgentRunFinishedEvent {
                session_id: session_id.to_string(),
                session_title,
                message_id: message_id.to_string(),
                status: "done".to_string(),
                citation_count: cits.len(),
                tool_count: traces.len(),
                provider_used: provider_tag,
                summary: format!(
                    "投研分析完成（{} 次只读工具 · {} 处原文引用）",
                    traces.len(),
                    cits.len()
                ),
            });
        }

        // Execute each requested read-only tool call locally
        turns.push(LlmChatTurn::AssistantToolCalls {
            content: turn_resp.content.clone(),
            tool_calls: turn_resp.tool_calls.clone(),
        });

        for tc in turn_resp.tool_calls {
            if cancel_flag.load(Ordering::Relaxed) {
                break;
            }
            let args_str = serde_json::to_string(&tc.arguments).unwrap_or_else(|_| "{}".to_string());
            let running_trace = AgentToolCallTrace {
                call_id: tc.id.clone(),
                tool_name: tc.name.clone(),
                arguments_json: args_str.clone(),
                status: "running".to_string(),
                elapsed_ms: 0,
                result_summary: "正在查询本地数据库…".to_string(),
            };
            on_step(AgentStepEvent {
                session_id: session_id.to_string(),
                message_id: message_id.to_string(),
                stage: "tool_call".to_string(),
                step_index: step,
                label: format!("调用只读工具 {}", tc.name),
                tool_trace: Some(running_trace),
                assistant_message: None,
            });

            let db_p = db_path.to_path_buf();
            let emb_clone = embedder.clone();
            let tname = tc.name.clone();
            let targs = tc.arguments.clone();
            let default_cid = request.company_id.clone();

            let t0 = Instant::now();
            let outcome = tokio::task::spawn_blocking(move || {
                match open_database(&db_p) {
                    Ok(conn) => execute_read_only_tool(
                        &conn,
                        emb_clone.as_deref(),
                        &tname,
                        &targs,
                        default_cid.as_deref(),
                        locked_company_only,
                    ),
                    Err(e) => tools::ToolExecutionOutcome {
                        payload_json: json!({ "error": e.to_string() }).to_string(),
                        summary: format!("打开数据库失败：{}", e),
                        citations: Vec::new(),
                        ok: false,
                    },
                }
            })
            .await
            .unwrap_or_else(|e| tools::ToolExecutionOutcome {
                payload_json: json!({ "error": e.to_string() }).to_string(),
                summary: format!("执行异常：{}", e),
                citations: Vec::new(),
                ok: false,
            });
            let elapsed_ms = t0.elapsed().as_millis() as u64;

            collected_citations.extend(outcome.citations);
            let done_trace = AgentToolCallTrace {
                call_id: tc.id.clone(),
                tool_name: tc.name.clone(),
                arguments_json: args_str,
                status: if outcome.ok { "ok" } else { "error" }.to_string(),
                elapsed_ms,
                result_summary: outcome.summary.clone(),
            };
            traces.push(done_trace.clone());

            // Persist incremental traces so even switching pages mid-run displays live progress!
            let cits_snap = dedup_citations(collected_citations.clone());
            let updated_msg = open_database(db_path)
                .ok()
                .and_then(|conn| {
                    persist_assistant_progress(
                        &conn,
                        session_id,
                        message_id,
                        "",
                        &traces,
                        &cits_snap,
                        Some(&provider_tag),
                        "running",
                        "running",
                        None,
                        &cumulative_usage,
                    )
                    .ok()
                });

            on_step(AgentStepEvent {
                session_id: session_id.to_string(),
                message_id: message_id.to_string(),
                stage: "tool_result".to_string(),
                step_index: step,
                label: format!("{}：{}", tc.name, outcome.summary),
                tool_trace: Some(done_trace),
                assistant_message: updated_msg,
            });

            turns.push(LlmChatTurn::ToolResult {
                tool_call_id: tc.id,
                tool_name: tc.name,
                content: outcome.payload_json,
            });
        }
    }

    // Reached max tool steps: force a final synthesis without tools
    turns.push(LlmChatTurn::User(
        "已达到最大工具检索轮次，请立即基于目前已获取的全部本地证据输出最终结构化投研结论，并附带 [YYYY年报 Pxx] 引用。".to_string(),
    ));
    let synth_resp = call_llm_with_tools(&ep, system_prompt, &turns, &[], retry, breaker).await;
    let final_md = match synth_resp {
        Ok(r) => {
            cumulative_usage.add_assign(&r.usage);
            r.content
                .unwrap_or_else(|| "已收集上述本地只读证据，请继续追问具体细节。".to_string())
        }
        Err(e) => format!("汇总阶段 API 异常：{}（已保留全部工具检索记录）", e),
    };
    let cits = dedup_citations(collected_citations);
    let conn = open_database(db_path)?;
    let updated = persist_assistant_progress(
        &conn,
        session_id,
        message_id,
        &final_md,
        &traces,
        &cits,
        Some(&provider_tag),
        "done",
        "completed",
        None,
        &cumulative_usage,
    )?;
    on_step(AgentStepEvent {
        session_id: session_id.to_string(),
        message_id: message_id.to_string(),
        stage: "done".to_string(),
        step_index: MAX_AGENT_TOOL_STEPS,
        label: "投研汇总完成".to_string(),
        tool_trace: None,
        assistant_message: Some(updated),
    });

    Ok(AgentRunFinishedEvent {
        session_id: session_id.to_string(),
        session_title,
        message_id: message_id.to_string(),
        status: "done".to_string(),
        citation_count: cits.len(),
        tool_count: traces.len(),
        provider_used: provider_tag,
        summary: format!(
            "投研分析完成（{} 次只读工具 · {} 处原文引用）",
            traces.len(),
            cits.len()
        ),
    })
}

pub fn default_global_breaker() -> &'static CircuitBreaker {
    global_breaker()
}
