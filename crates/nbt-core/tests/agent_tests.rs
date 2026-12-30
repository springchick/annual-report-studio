use nbt_core::agent::tools::{execute_read_only_tool, ALLOWED_READ_ONLY_TOOLS};
use nbt_core::agent::{
    compact_agent_session_for_db_path, create_agent_session, delete_agent_session,
    export_agent_session_markdown, get_agent_session_messages, get_agent_skill_doc,
    list_agent_sessions, prepare_agent_turn, rename_agent_session, run_agent_turn_for_db_path,
};
use nbt_core::db::{open_database, save_app_settings, upsert_company};
use nbt_core::llm::{parse_llm_usage, CircuitBreaker, RetryPolicy};
use nbt_core::models::{AgentSendRequest, AppSettings, Company};
use nbt_core::rag::fts::segment_text;
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn make_temp_db(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nbt_agent_test_{}_{}", name, uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir.join("app.sqlite")
}

fn seed_sample_company_and_report(conn: &rusqlite::Connection) {
    let now = chrono::Utc::now().to_rfc3339();
    upsert_company(
        conn,
        &Company {
            id: "CN:600036".to_string(),
            market: "A_SH".to_string(),
            code: "600036".to_string(),
            name: "招商银行".to_string(),
            pinyin: "zsyh".to_string(),
            org_id: None,
            industry: Some("银行".to_string()),
            currency: "CNY".to_string(),
            accounting_standard: "CAS".to_string(),
            in_watchlist: true,
            latest_price: Some(42.5),
            latest_pe_ttm: Some(7.2),
            latest_pb_mrq: Some(0.95),
            total_market_cap: Some(1_070_000_000_000.0),
            updated_at: now.clone(),
        },
    )
    .expect("upsert company");

    conn.execute(
        "INSERT INTO reports (id, company_id, market, fiscal_year, report_type, title, announcement_id, sha256, file_path, page_count, is_revised, parse_status, indexed_at, created_at)
         VALUES ('rep-cmb-2025', 'CN:600036', 'A_SH', 2025, 'annual', '招商银行2025年年度报告', 'ann-1', 'sha-cmb-2025', 'cmb2025.pdf', 120, 0, 'indexed', ?1, ?1)",
        rusqlite::params![now],
    )
    .expect("insert report");

    conn.execute(
        "INSERT INTO report_sections (id, report_id, section_code, title, level, start_page, end_page, is_core_chapter)
         VALUES
         ('sec-mda', 'rep-cmb-2025', '第三节', '第三节 管理层讨论与分析', 1, 15, 58, 1),
         ('sec-fin', 'rep-cmb-2025', '第八节', '第八节 财务报告', 1, 75, 120, 0)",
        [],
    )
    .expect("insert sections");

    let text1 = "2025年本集团实现营业收入3375亿元，现金分红比例保持35%以上，零售AUM突破14.9万亿元。";
    let text2 = "财务报表附注：应收账款及信用减值准备明细如下。";
    conn.execute(
        "INSERT INTO report_chunks (report_id, page_number, chunk_index, section_id, chunk_type, content, segmented_content, bbox_json, token_count)
         VALUES
         ('rep-cmb-2025', 22, 0, 'sec-mda', 'paragraph', ?1, ?2, '{\"x\":0.1,\"y\":0.2,\"w\":0.8,\"h\":0.1}', 20),
         ('rep-cmb-2025', 92, 0, 'sec-fin', 'paragraph', ?3, ?4, '{\"x\":0.1,\"y\":0.3,\"w\":0.8,\"h\":0.1}', 15)",
        rusqlite::params![text1, segment_text(text1), text2, segment_text(text2)],
    )
    .expect("insert chunks");

    conn.execute(
        "INSERT INTO financial_metrics (id, company_id, metric_key, metric_label, fiscal_year, report_year, accounting_standard, currency, unit_scale, value_num, source_report_id, source_page, check_status, human_verified, updated_at)
         VALUES ('m-rev-2025', 'CN:600036', 'revenue', '营业收入', 2025, 2025, 'CAS', 'CNY', '亿元', 3375.0, 'rep-cmb-2025', 22, 'ok', 1, ?1)",
        rusqlite::params![now],
    )
    .expect("insert verified metric");
}

#[test]
fn test_agent_skill_doc_and_strict_read_only_tool_guard() {
    let doc = get_agent_skill_doc();
    assert_eq!(doc.mode, "read_only");
    assert_eq!(doc.allowed_tools.len(), 8);
    assert_eq!(doc.allowed_tools.len(), ALLOWED_READ_ONLY_TOOLS.len());
    assert!(doc.markdown.contains("纯只读"));
    assert!(doc.markdown.contains("Antigravity"));
    assert!(doc.markdown.contains("human_verified"));

    let db_path = make_temp_db("guard");
    let conn = open_database(&db_path).expect("open db");
    seed_sample_company_and_report(&conn);

    // Reject unknown / write-like tool names cleanly
    let rejected = execute_read_only_tool(
        &conn,
        None,
        "save_app_settings",
        &json!({ "llm_api_key": "evil" }),
        Some("CN:600036"),
        true,
    );
    assert!(!rejected.ok);
    assert!(rejected.summary.contains("安全拦截"));

    // Read-only search defaults to narrative scope and skips Section 8 footnotes
    let search_out = execute_read_only_tool(
        &conn,
        None,
        "search_annual_reports",
        &json!({ "query": "现金分红 营业收入" }),
        Some("CN:600036"),
        true,
    );
    assert!(search_out.ok);
    assert!(search_out.payload_json.contains("35%"));
    assert!(!search_out.citations.is_empty());
    assert_eq!(search_out.citations[0].page_number, 22);

    // Read-only metrics query never touches human_verified
    let met_out = execute_read_only_tool(
        &conn,
        None,
        "query_financial_metrics",
        &json!({ "code": "600036" }),
        Some("CN:600036"),
        true,
    );
    assert!(met_out.ok);
    assert!(met_out.payload_json.contains("3375"));
    let still_verified: i64 = conn
        .query_row(
            "SELECT human_verified FROM financial_metrics WHERE id = 'm-rev-2025'",
            [],
            |r| r.get(0),
        )
        .expect("check verified");
    assert_eq!(still_verified, 1);

    let _ = std::fs::remove_dir_all(db_path.parent().unwrap());
}

#[tokio::test]
async fn test_agent_multi_step_tool_calling_and_sqlite_persistence() {
    let db_path = make_temp_db("mock_loop");
    {
        let conn = open_database(&db_path).expect("open db");
        seed_sample_company_and_report(&conn);
    }

    // Spin up a local mock OpenAI-compatible server:
    // Request 1 -> asks agent to call `query_financial_metrics` and `search_annual_reports`
    // Request 2 -> receives tool outputs and produces cited final Markdown answer
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().expect("local addr");
    let call_counter = Arc::new(AtomicUsize::new(0));
    let counter_srv = call_counter.clone();

    let server_handle = tokio::spawn(async move {
        for _ in 0..2 {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let mut buf = vec![0u8; 32768];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let req_text = String::from_utf8_lossy(&buf[..n]).to_string();
            let turn = counter_srv.fetch_add(1, Ordering::SeqCst);

            let body = if turn == 0 {
                json!({
                    "choices": [{
                        "message": {
                            "role": "assistant",
                            "content": "",
                            "tool_calls": [
                                {
                                    "id": "call-metrics-1",
                                    "type": "function",
                                    "function": {
                                        "name": "query_financial_metrics",
                                        "arguments": "{\"code\":\"600036\",\"restated\":true}"
                                    }
                                },
                                {
                                    "id": "call-search-2",
                                    "type": "function",
                                    "function": {
                                        "name": "search_annual_reports",
                                        "arguments": "{\"query\":\"现金分红 零售AUM\",\"code\":\"600036\",\"scope\":\"narrative\"}"
                                    }
                                }
                            ]
                        }
                    }]
                })
                .to_string()
            } else {
                assert!(req_text.contains("3375"), "tool result must feed into turn 2");
                json!({
                    "choices": [{
                        "message": {
                            "role": "assistant",
                            "content": "招商银行 2025 年实现营业收入 **3375 亿元** [2025年报 P22]，现金分红比例保持 **35% 以上** [2025年报 P22]。"
                        }
                    }],
                    "usage": {
                        "prompt_tokens": 4200,
                        "prompt_cache_hit_tokens": 3500,
                        "completion_tokens": 180
                    }
                })
                .to_string()
            };

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = socket.write_all(resp.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    {
        let conn = open_database(&db_path).expect("open db");
        let mut settings = AppSettings::default();
        settings.llm_provider = "openai_compatible".to_string();
        settings.llm_api_key = "test-mock-key".to_string();
        settings.llm_base_url = format!("http://{}/v1", addr);
        settings.llm_model = "deepseek-flash".to_string();
        save_app_settings(&conn, &settings).expect("save settings");
    }

    let req = AgentSendRequest {
        session_id: None,
        scope_mode: "company".to_string(),
        company_id: Some("CN:600036".to_string()),
        report_id: Some("rep-cmb-2025".to_string()),
        message: "分析招商银行 2025 年营收与分红比例".to_string(),
        skill_slug: None,
    };

    let accepted = {
        let conn = open_database(&db_path).expect("open db");
        prepare_agent_turn(&conn, &req).expect("prepare turn")
    };

    let mut step_stages = Vec::new();
    let breaker = CircuitBreaker::new(3, Duration::from_secs(60));
    let finished = run_agent_turn_for_db_path(
        &db_path,
        None,
        &accepted.session.id,
        &accepted.assistant_message.id,
        &req,
        Arc::new(AtomicBool::new(false)),
        RetryPolicy {
            max_attempts: 1,
            initial_backoff_ms: 50,
            max_backoff_ms: 100,
        },
        &breaker,
        |ev| step_stages.push(ev.stage),
    )
    .await
    .expect("run agent turn");

    let _ = server_handle.await;

    assert_eq!(finished.status, "done");
    assert_eq!(finished.tool_count, 2);
    assert!(finished.citation_count >= 1);
    assert!(step_stages.contains(&"tool_call".to_string()));
    assert!(step_stages.contains(&"tool_result".to_string()));
    assert!(step_stages.contains(&"done".to_string()));

    // Verify SQLite persistence across reload (survives tab switch / restart)
    let conn = open_database(&db_path).expect("reopen db");
    let sessions = list_agent_sessions(&conn, 10).expect("list sessions");
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].status, "completed");

    let msgs = get_agent_session_messages(&conn, &accepted.session.id).expect("load msgs");
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[1].role, "assistant");
    assert_eq!(msgs[1].tool_calls.len(), 2);
    assert!(msgs[1].content_md.contains("3375 亿元"));
    assert!(msgs[1].citations.iter().any(|c| c.page_number == 22));
    assert_eq!(msgs[1].prompt_tokens, 4200);
    assert_eq!(msgs[1].cached_tokens, 3500);
    assert_eq!(msgs[1].completion_tokens, 180);

    // Verify rename, Markdown export, and /compact anchor persistence
    let renamed = rename_agent_session(&conn, &accepted.session.id, "招商银行分红深度复盘")
        .expect("rename");
    assert_eq!(renamed.title, "招商银行分红深度复盘");
    assert_eq!(renamed.total_cached_tokens, 3500);

    let md_path = db_path.parent().unwrap().join("export_session.md");
    export_agent_session_markdown(&conn, &accepted.session.id, &md_path).expect("export md");
    let exported = std::fs::read_to_string(&md_path).expect("read md");
    assert!(exported.contains("招商银行分红深度复盘"));
    assert!(exported.contains("3375 亿元"));

    let offline_breaker = CircuitBreaker::new(1, Duration::from_secs(60));
    offline_breaker.record_failure();
    let compacted = compact_agent_session_for_db_path(
        &db_path,
        &accepted.session.id,
        RetryPolicy::default(),
        &offline_breaker,
    )
    .await
    .expect("compact session");
    assert!(compacted.has_compacted_summary);

    // Verify DeepSeek / OpenAI / Gemini usage parsing helpers
    let u_oai = parse_llm_usage(&json!({
        "usage": { "prompt_tokens": 2000, "completion_tokens": 100, "prompt_tokens_details": { "cached_tokens": 1600 } }
    }));
    assert_eq!(u_oai.cached_tokens, 1600);
    let u_gem = parse_llm_usage(&json!({
        "usageMetadata": { "promptTokenCount": 3000, "candidatesTokenCount": 200, "cachedContentTokenCount": 2400 }
    }));
    assert_eq!(u_gem.cached_tokens, 2400);

    // Verify session create/delete lifecycle
    let s2 = create_agent_session(&conn, Some("跨公司对比"), "global", None).expect("create s2");
    assert_eq!(list_agent_sessions(&conn, 10).unwrap().len(), 2);
    delete_agent_session(&conn, &s2.id).expect("delete s2");
    assert_eq!(list_agent_sessions(&conn, 10).unwrap().len(), 1);

    let _ = std::fs::remove_dir_all(db_path.parent().unwrap());
}

#[tokio::test]
async fn test_agent_offline_fallback_and_legacy_qa_migration() {
    let db_path = make_temp_db("offline");
    {
        let conn = open_database(&db_path).expect("open db");
        seed_sample_company_and_report(&conn);
        // Seed one legacy qa_history row to verify automatic recovery on first load
        conn.execute(
            "INSERT INTO qa_history (id, company_id, report_id, mode, question, answer_md, citations_json, created_at)
             VALUES ('qa-old-1', 'CN:600036', 'rep-cmb-2025', 'narrative', '历史提问：分红如何？', '历史回答：分红率35% [2025年报 P22]', '[]', '2026-12-30T10:00:00Z')",
            [],
        )
        .expect("insert legacy qa");
        let sessions = list_agent_sessions(&conn, 10).expect("migrate legacy qa");
        assert_eq!(sessions.len(), 1);
        assert!(sessions[0].title.contains("招商银行"));
    }

    // Without API key -> degrades gracefully to offline_rag read-only lookup
    let req = AgentSendRequest {
        session_id: None,
        scope_mode: "company".to_string(),
        company_id: Some("CN:600036".to_string()),
        report_id: Some("rep-cmb-2025".to_string()),
        message: "招商银行现金分红比例".to_string(),
        skill_slug: None,
    };
    let accepted = {
        let conn = open_database(&db_path).expect("open db");
        prepare_agent_turn(&conn, &req).expect("prepare")
    };
    // Trip local circuit breaker so test runs 100% deterministically offline even if .env.local exists
    let breaker = CircuitBreaker::new(1, Duration::from_secs(60));
    breaker.record_failure();
    let finished = run_agent_turn_for_db_path(
        &db_path,
        None,
        &accepted.session.id,
        &accepted.assistant_message.id,
        &req,
        Arc::new(AtomicBool::new(false)),
        RetryPolicy::default(),
        &breaker,
        |_| {},
    )
    .await
    .expect("offline fallback");

    assert_eq!(finished.status, "done");
    assert_eq!(finished.provider_used, "circuit_breaker_fallback");
    assert!(finished.citation_count >= 1);

    let _ = std::fs::remove_dir_all(db_path.parent().unwrap());
}

#[test]
fn test_deepseek_peak_offpeak_cost_calculation_and_balance_parsing() {
    use chrono::TimeZone;
    use nbt_core::llm::usage::{
        clear_api_usage_logs, estimate_usage_cost_cny, is_deepseek_off_peak_beijing,
        parse_deepseek_balance_json, query_api_usage_dashboard, record_api_usage,
    };
    use nbt_core::llm::LlmUsageStats;

    // 2026-12-30 is Wednesday.
    // UTC 02:30 -> Beijing 10:30 (weekday morning peak -> NOT off-peak)
    let bj_peak = chrono::Utc.with_ymd_and_hms(2026, 12, 30, 2, 30, 0).unwrap();
    assert!(!is_deepseek_off_peak_beijing(bj_peak));

    // UTC 04:30 -> Beijing 12:30 (lunch break -> off-peak 50%)
    let bj_lunch = chrono::Utc.with_ymd_and_hms(2026, 12, 30, 4, 30, 0).unwrap();
    assert!(is_deepseek_off_peak_beijing(bj_lunch));

    // UTC 14:00 -> Beijing 22:00 (evening -> off-peak 50%)
    let bj_night = chrono::Utc.with_ymd_and_hms(2026, 12, 30, 14, 0, 0).unwrap();
    assert!(is_deepseek_off_peak_beijing(bj_night));

    // 2026-12-26 is Saturday -> off-peak all day
    let bj_weekend = chrono::Utc.with_ymd_and_hms(2026, 12, 26, 2, 30, 0).unwrap();
    assert!(is_deepseek_off_peak_beijing(bj_weekend));

    // deepseek-flash peak: 1M hit = ¥0.04, 1M miss = ¥2.00, 1M out = ¥8.00
    let usage = LlmUsageStats {
        prompt_tokens: 1_000_000,
        cached_tokens: 800_000,
        completion_tokens: 100_000,
    };
    let (peak_cost, peak_saved) = estimate_usage_cost_cny("deepseek", "deepseek-flash", &usage, false);
    // 0.8*0.04 + 0.2*2.00 + 0.1*8.00 = 0.032 + 0.40 + 0.80 = 1.232 CNY
    assert!((peak_cost - 1.232).abs() < 1e-6);
    // saved = 0.8 * (2.00 - 0.04) = 1.568 CNY
    assert!((peak_saved - 1.568).abs() < 1e-6);

    // Off-peak is exact 50% discount
    let (off_cost, off_saved) = estimate_usage_cost_cny("deepseek", "deepseek-flash", &usage, true);
    assert!((off_cost - 0.616).abs() < 1e-6);
    assert!((off_saved - 0.784).abs() < 1e-6);

    // Official DeepSeek /user/balance response parsing
    let bal = parse_deepseek_balance_json(
        &json!({
            "is_available": true,
            "balance_infos": [{
                "currency": "CNY",
                "total_balance": "110.50",
                "granted_balance": "10.50",
                "topped_up_balance": "100.00"
            }]
        }),
        "2026-12-30T14:55:00Z".to_string(),
    )
    .expect("parse deepseek balance");
    assert!(bal.supported);
    assert_eq!(bal.is_available, Some(true));
    assert_eq!(bal.total_balance, Some(110.50));
    assert_eq!(bal.granted_balance, Some(10.50));
    assert_eq!(bal.topped_up_balance, Some(100.00));

    // SQLite usage recording & dashboard aggregation
    let db_path = make_temp_db("usage_ledger");
    let conn = open_database(&db_path).expect("open db");
    record_api_usage(&conn, "agent", "deepseek", "deepseek-flash", &usage).expect("rec 1");
    record_api_usage(&conn, "matrix", "deepseek", "deepseek-flash", &usage).expect("rec 2");
    let dash = query_api_usage_dashboard(&conn).expect("dashboard");
    assert_eq!(dash.today.call_count, 2);
    assert_eq!(dash.all_time.call_count, 2);
    assert_eq!(dash.by_module.len(), 2);
    assert_eq!(dash.recent_logs.len(), 2);
    assert!(dash.all_time.estimated_cost_cny > 0.0);
    assert!(dash.all_time.cache_saved_cny > 0.0);

    clear_api_usage_logs(&conn).expect("clear logs");
    let dash_after = query_api_usage_dashboard(&conn).expect("dashboard after clear");
    assert_eq!(dash_after.all_time.call_count, 0);

    let _ = std::fs::remove_dir_all(db_path.parent().unwrap());
}
