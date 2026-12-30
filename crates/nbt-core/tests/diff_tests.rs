use nbt_core::db::{open_in_memory, upsert_company};
use nbt_core::diff::{
    build_dual_year_metric_snapshots, compute_inline_diff_tokens, compute_report_section_diff,
    delete_promise_audit, list_promise_audits, normalize_section_title, run_promise_audit_on_conn,
};
use nbt_core::llm::{CircuitBreaker, RetryPolicy};
use nbt_core::metrics::{query_metrics, upsert_metric};
use nbt_core::models::{AppSettings, BBox, Company, FinancialMetric};
use nbt_core::rag::fts::segment_text;
use rusqlite::{params, Connection};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn seed_company(conn: &Connection, id: &str, code: &str, name: &str) {
    let comp = Company {
        id: id.into(),
        market: "A_SH".into(),
        code: code.into(),
        name: name.into(),
        pinyin: "test".into(),
        org_id: None,
        industry: Some("高端制造".into()),
        currency: "CNY".into(),
        accounting_standard: "CAS".into(),
        in_watchlist: true,
        latest_price: Some(42.5),
        latest_pe_ttm: Some(15.2),
        latest_pb_mrq: Some(2.4),
        total_market_cap: None,
        updated_at: "2026-04-01T00:00:00Z".into(),
    };
    upsert_company(conn, &comp).unwrap();
}

fn seed_report(conn: &Connection, report_id: &str, company_id: &str, year: i32, page_count: i32) {
    conn.execute(
        "INSERT INTO reports (
            id, company_id, market, fiscal_year, report_type, title,
            sha256, file_path, page_count, is_revised, parse_status, created_at
        ) VALUES (?1, ?2, 'A_SH', ?3, 'annual', ?4, ?5, ?6, ?7, 0, 'parsed', '2026-04-01T00:00:00Z')",
        params![
            report_id,
            company_id,
            year,
            format!("{}年年度报告", year),
            format!("sha256-{}", report_id),
            format!("/tmp/{}.pdf", report_id),
            page_count,
        ],
    )
    .unwrap();
}

fn seed_section(
    conn: &Connection,
    sec_id: &str,
    report_id: &str,
    code: &str,
    title: &str,
    start_page: i32,
    end_page: i32,
    is_core: bool,
) {
    conn.execute(
        "INSERT INTO report_sections (
            id, report_id, section_code, title, level, start_page, end_page, is_core_chapter
        ) VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?7)",
        params![
            sec_id,
            report_id,
            code,
            title,
            start_page,
            end_page,
            if is_core { 1 } else { 0 }
        ],
    )
    .unwrap();
}

fn seed_chunk(
    conn: &Connection,
    report_id: &str,
    page: i32,
    chunk_index: i32,
    section_id: Option<&str>,
    content: &str,
    bbox: BBox,
) {
    let seg = segment_text(content);
    let bbox_json = serde_json::to_string(&bbox).unwrap();
    conn.execute(
        "INSERT INTO report_chunks (
            report_id, page_number, chunk_index, section_id, chunk_type,
            content, segmented_content, bbox_json, token_count
        ) VALUES (?1, ?2, ?3, ?4, 'paragraph', ?5, ?6, ?7, 20)",
        params![report_id, page, chunk_index, section_id, content, seg, bbox_json],
    )
    .unwrap();
}

async fn spawn_mock_llm_server(response_content: String) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let counter = Arc::new(AtomicUsize::new(0));
    let c_clone = counter.clone();

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let c_inner = c_clone.clone();
            let content = response_content.clone();
            tokio::spawn(async move {
                let mut buf = Vec::with_capacity(4096);
                let mut tmp = [0u8; 2048];
                let mut content_len = 0usize;
                let mut header_end = None;
                loop {
                    let Ok(n) = socket.read(&mut tmp).await else {
                        return;
                    };
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            let h = String::from_utf8_lossy(&buf[..pos]);
                            for line in h.lines() {
                                if line.to_ascii_lowercase().starts_with("content-length:") {
                                    if let Some(v) = line.split(':').nth(1) {
                                        content_len = v.trim().parse::<usize>().unwrap_or(0);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(he) = header_end {
                        if buf.len() >= he + content_len {
                            break;
                        }
                    }
                }
                c_inner.fetch_add(1, Ordering::SeqCst);
                let body = serde_json::json!({
                    "id": "mock-audit",
                    "choices": [{
                        "index": 0,
                        "message": {
                            "role": "assistant",
                            "content": content
                        }
                    }]
                })
                .to_string();
                let raw = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = socket.write_all(raw.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });

    (format!("http://{}/v1", addr), counter)
}

#[test]
fn section_title_normalization_and_priority() {
    let (k1, d1, p1) = normalize_section_title("第三节 经营情况讨论与分析");
    let (k2, d2, p2) = normalize_section_title("第3章 管理层讨论与分析");
    assert_eq!(k1, "mda");
    assert_eq!(k2, "mda");
    assert_eq!(d1, d2);
    assert_eq!(p1, 1);
    assert_eq!(p2, 1);

    let (kf, _, pf) = normalize_section_title("第十节 财务报告");
    assert_eq!(kf, "financial_report");
    assert!(pf > p1);

    let (kc, _, pc) = normalize_section_title("（二）核心竞争力分析");
    assert_eq!(kc, "core_competitiveness");
    assert!(pc < pf);
}

#[test]
fn inline_diff_tokens_reconstruct_exact_base_and_target() {
    let base = "2024年公司实现营业收入120.50亿元，同比增长8.50%，核心客户留存率保持稳定。";
    let target = "2025年公司实现营业收入145.80亿元，同比增长21.00%，海外市场占比显著提升，核心客户留存率保持稳定。";
    let tokens = compute_inline_diff_tokens(base, target);

    assert!(tokens.iter().any(|t| t.op == "delete"));
    assert!(tokens.iter().any(|t| t.op == "insert"));
    assert!(tokens.iter().any(|t| t.op == "equal"));

    let reconstructed_base: String = tokens
        .iter()
        .filter(|t| t.op == "equal" || t.op == "delete")
        .map(|t| t.text.as_str())
        .collect();
    let reconstructed_target: String = tokens
        .iter()
        .filter(|t| t.op == "equal" || t.op == "insert")
        .map(|t| t.text.as_str())
        .collect();

    assert_eq!(reconstructed_base, base);
    assert_eq!(reconstructed_target, target);
}

#[test]
fn section_diff_aligns_narrative_filters_financial_and_detects_all_change_types() {
    let conn = open_in_memory().unwrap();
    let cid = "A_SH:600888";
    seed_company(&conn, cid, "600888", "智造股份");
    seed_report(&conn, "rep-2024", cid, 2024, 180);
    seed_report(&conn, "rep-2025", cid, 2025, 195);

    // 2024 sections (uses "经营情况讨论与分析")
    seed_section(&conn, "s24-mda", "rep-2024", "第三节", "第三节 经营情况讨论与分析", 15, 42, true);
    seed_section(&conn, "s24-fin", "rep-2024", "第十节", "第十节 财务报告", 95, 180, false);

    // 2025 sections (uses "管理层讨论与分析")
    seed_section(&conn, "s25-mda", "rep-2025", "第三节", "第三节 管理层讨论与分析", 16, 48, true);
    seed_section(&conn, "s25-fin", "rep-2025", "第十节", "第十节 财务报告", 100, 195, false);

    // Noise chunks should be filtered out
    seed_chunk(&conn, "rep-2024", 15, 0, Some("s24-mda"), "..................", BBox::default());
    seed_chunk(&conn, "rep-2025", 16, 0, Some("s25-mda"), "第 16 页", BBox::default());

    // 1. Unchanged paragraph
    let same_p = "公司深耕工业自动化与精密伺服驱动领域超过二十年，坚持自主研发底层控制算法与核心功率器件。";
    seed_chunk(&conn, "rep-2024", 16, 1, Some("s24-mda"), same_p, BBox { x: 0.1, y: 0.1, w: 0.8, h: 0.08 });
    seed_chunk(&conn, "rep-2025", 17, 1, Some("s25-mda"), same_p, BBox { x: 0.1, y: 0.12, w: 0.8, h: 0.08 });

    // 2. Modified paragraph
    let mod_base = "报告期内，公司工业机器人业务实现营业收入28.40亿元，毛利率为31.20%，主要客户集中于华东汽车整车厂。";
    let mod_target = "报告期内，公司工业机器人业务实现营业收入36.80亿元，毛利率提升至34.50%，主要客户拓展至欧洲及东南亚新能源汽车整车厂。";
    seed_chunk(&conn, "rep-2024", 18, 2, Some("s24-mda"), mod_base, BBox { x: 0.1, y: 0.25, w: 0.8, h: 0.1 });
    seed_chunk(&conn, "rep-2025", 19, 2, Some("s25-mda"), mod_target, BBox { x: 0.1, y: 0.28, w: 0.8, h: 0.1 });

    // 3. Removed paragraph (only in 2024)
    seed_chunk(
        &conn,
        "rep-2024",
        20,
        3,
        Some("s24-mda"),
        "公司计划于明年择机剥离传统纺织机械代工产线，减少低毛利非核心资产占用。",
        BBox { x: 0.1, y: 0.5, w: 0.8, h: 0.09 },
    );

    // 4. Added paragraph (only in 2025)
    seed_chunk(
        &conn,
        "rep-2025",
        22,
        3,
        Some("s25-mda"),
        "报告期内公司正式发布具身智能关节模组新产品系列，已向三家人形机器人头部厂商实现小批量交付。",
        BBox { x: 0.1, y: 0.6, w: 0.8, h: 0.09 },
    );

    // Financial report footnote chunk (should be excluded when narrative_only = true)
    seed_chunk(
        &conn,
        "rep-2024",
        110,
        0,
        Some("s24-fin"),
        "合并资产负债表附注七、应收账款按坏账计提方法分类披露明细表数据。",
        BBox::default(),
    );
    seed_chunk(
        &conn,
        "rep-2025",
        115,
        0,
        Some("s25-fin"),
        "合并资产负债表附注七、应收账款按坏账计提方法分类披露明细表更新数据。",
        BBox::default(),
    );

    // Narrative-only mode
    let diff_narr = compute_report_section_diff(&conn, "rep-2024", "rep-2025", true).unwrap();
    assert_eq!(diff_narr.base_fiscal_year, 2024);
    assert_eq!(diff_narr.target_fiscal_year, 2025);
    assert_eq!(diff_narr.sections.len(), 1);
    let mda = &diff_narr.sections[0];
    assert_eq!(mda.section_key, "mda");
    assert!(mda.is_narrative);
    assert_eq!(mda.base_section_title.as_deref(), Some("第三节 经营情况讨论与分析"));
    assert_eq!(mda.target_section_title.as_deref(), Some("第三节 管理层讨论与分析"));
    assert_eq!(mda.unchanged_count, 1);
    assert_eq!(mda.modified_count, 1);
    assert_eq!(mda.removed_count, 1);
    assert_eq!(mda.added_count, 1);
    assert_eq!(diff_narr.total_added, 1);
    assert_eq!(diff_narr.total_removed, 1);
    assert_eq!(diff_narr.total_modified, 1);
    assert_eq!(diff_narr.total_unchanged, 1);

    let modified_item = mda
        .paragraphs
        .iter()
        .find(|p| p.change_type == "modified")
        .expect("modified item");
    assert!(modified_item.similarity >= 0.32 && modified_item.similarity < 0.92);
    assert!(!modified_item.inline_tokens.is_empty());
    assert_eq!(modified_item.base_page, Some(18));
    assert_eq!(modified_item.target_page, Some(19));

    // Full mode includes financial_report section too
    let diff_all = compute_report_section_diff(&conn, "rep-2024", "rep-2025", false).unwrap();
    assert_eq!(diff_all.sections.len(), 2);
    assert!(diff_all.sections.iter().any(|s| s.section_key == "financial_report" && !s.is_narrative));
}

#[test]
fn section_diff_virtual_overview_fallback_and_large_chapter_window() {
    let conn = open_in_memory().unwrap();
    let cid = "A_SH:600889";
    seed_company(&conn, cid, "600889", "大章测试");
    seed_report(&conn, "r24", cid, 2024, 90);
    seed_report(&conn, "r25", cid, 2025, 92);

    // No report_sections rows -> virtual "正文总览" fallback with 420 paragraphs (> 400 sliding window)
    for idx in 0..420 {
        let page = 1 + (idx / 10);
        let text24 = format!("第{:03}条业务经营分析说明：公司持续推进精益生产与数字化工厂升级项目。", idx);
        let text25 = if idx == 200 {
            format!("第{:03}条业务经营分析说明：公司加速推进精益生产、绿色低碳与AI智能工厂升级项目。", idx)
        } else {
            text24.clone()
        };
        seed_chunk(&conn, "r24", page, idx, None, &text24, BBox::default());
        seed_chunk(&conn, "r25", page, idx, None, &text25, BBox::default());
    }

    let start = Instant::now();
    let res = compute_report_section_diff(&conn, "r24", "r25", true).unwrap();
    let elapsed = start.elapsed();

    assert_eq!(res.sections.len(), 1);
    assert_eq!(res.sections[0].section_key, "overview");
    assert_eq!(res.total_modified, 1);
    assert_eq!(res.total_unchanged, 419);
    assert!(
        elapsed < Duration::from_secs(2),
        "large chapter diff took too long: {:?}",
        elapsed
    );
}

#[tokio::test]
async fn promise_audit_llm_mock_metrics_snapshot_and_persistence() {
    let conn = open_in_memory().unwrap();
    let cid = "A_SH:600900";
    seed_company(&conn, cid, "600900", "远航科技");
    seed_report(&conn, "r-2024", cid, 2024, 150);
    seed_report(&conn, "r-2025", cid, 2025, 160);

    seed_section(&conn, "s24", "r-2024", "第三节", "第三节 管理层讨论与分析", 10, 45, true);
    seed_section(&conn, "s25", "r-2025", "第三节", "第三节 管理层讨论与分析", 10, 48, true);

    seed_chunk(
        &conn,
        "r-2024",
        24,
        0,
        Some("s24"),
        "2025年度经营计划：公司力争实现营业收入同比增长15%以上，达到115亿元；资本开支预算安排20亿元用于华南智能基地扩产。",
        BBox { x: 0.08, y: 0.2, w: 0.84, h: 0.12 },
    );
    seed_chunk(
        &conn,
        "r-2024",
        26,
        1,
        Some("s24"),
        "未来三年股东回报与分红规划：公司承诺在满足日常经营资金需求前提下，每年现金分红比例不低于当年归母净利润的40%。",
        BBox { x: 0.08, y: 0.45, w: 0.84, h: 0.11 },
    );

    seed_chunk(
        &conn,
        "r-2025",
        18,
        0,
        Some("s25"),
        "2025年实际经营情况：全年实现营业收入120.00亿元，同比增长20.00%，超额完成年初115亿元的营收目标；实际资本开支12.50亿元，华南基地二期因审批节奏顺延。",
        BBox { x: 0.08, y: 0.15, w: 0.84, h: 0.13 },
    );
    seed_chunk(
        &conn,
        "r-2025",
        30,
        1,
        Some("s25"),
        "2025年度利润分配预案：拟派发现金分红总额10.00亿元，占当年归母净利润比例达45.00%，高于分红规划下限。",
        BBox { x: 0.08, y: 0.52, w: 0.84, h: 0.11 },
    );

    // Seed SQLite financial_metrics including a human_verified locked row!
    let now = "2026-04-01T00:00:00Z".to_string();
    upsert_metric(
        &conn,
        &FinancialMetric {
            id: "m-rev-2024".into(),
            company_id: cid.into(),
            metric_key: "revenue".into(),
            metric_label: "营业收入".into(),
            fiscal_year: 2024,
            report_year: 2024,
            accounting_standard: "CAS".into(),
            currency: "CNY".into(),
            unit_scale: "亿元".into(),
            value_num: Some(100.0),
            value_text: Some("100.00".into()),
            source_report_id: Some("r-2024".into()),
            source_page: Some(8),
            source_bbox: None,
            check_status: "human_verified".into(),
            check_note: Some("人工核对锁定".into()),
            human_verified: true,
            updated_at: now.clone(),
        },
        true,
    )
    .unwrap();

    upsert_metric(
        &conn,
        &FinancialMetric {
            id: "m-rev-2025".into(),
            company_id: cid.into(),
            metric_key: "revenue".into(),
            metric_label: "营业收入".into(),
            fiscal_year: 2025,
            report_year: 2025,
            accounting_standard: "CAS".into(),
            currency: "CNY".into(),
            unit_scale: "亿元".into(),
            value_num: Some(120.0),
            value_text: Some("120.00".into()),
            source_report_id: Some("r-2025".into()),
            source_page: Some(8),
            source_bbox: None,
            check_status: "human_verified".into(),
            check_note: Some("人工核对锁定".into()),
            human_verified: true,
            updated_at: now.clone(),
        },
        true,
    )
    .unwrap();

    // Check pure snapshot calculation
    let snaps = build_dual_year_metric_snapshots(&conn, cid, 2024, 2025).unwrap();
    assert_eq!(snaps.len(), 1);
    assert_eq!(snaps[0].metric_key, "revenue");
    assert_eq!(snaps[0].yoy_pct, Some(20.0));
    assert!(snaps[0].human_verified);

    // Spawn mock OpenAI-compatible HTTP LLM server
    let mock_json = serde_json::json!({
        "audits": [
            {
                "category": "revenue",
                "promise_title": "2025年营业收入同比增长15%以上",
                "promise_text": "力争实现营业收入同比增长15%以上，达到115亿元",
                "target_metric_hint": "营收 >= 115亿元 (+15%)",
                "actual_result_text": "2025年实际实现营业收入120.00亿元，同比增长20.00%",
                "status": "fulfilled",
                "verdict_reason": "结合SQLite人工锁定营收数据（100亿->120亿，+20%）与次年原文，超额完成目标。",
                "base_hit_index": 1,
                "target_hit_index": 1,
                "metric_keys": ["revenue"]
            },
            {
                "category": "capex",
                "promise_title": "华南智能基地资本开支20亿元计划",
                "promise_text": "资本开支预算安排20亿元用于华南智能基地扩产",
                "target_metric_hint": "资本开支 20亿元",
                "actual_result_text": "实际资本开支12.50亿元，二期审批顺延",
                "status": "partial",
                "verdict_reason": "实际投入完成预算的62.5%，因二期审批节奏推迟未能全额落地。",
                "base_hit_index": 1,
                "target_hit_index": 1,
                "metric_keys": []
            }
        ]
    })
    .to_string();

    let (base_url, calls) = spawn_mock_llm_server(mock_json).await;
    let settings = AppSettings {
        llm_provider: "openai_compatible".into(),
        llm_api_key: "test-mock-key-only".into(),
        llm_base_url: base_url,
        llm_model: "mock-model".into(),
        llm_fast_model: "mock-model".into(),
        ..AppSettings::default()
    };
    let breaker = CircuitBreaker::new(3, Duration::from_secs(30));
    let retry = RetryPolicy {
        max_attempts: 1,
        initial_backoff_ms: 10,
        max_backoff_ms: 20,
    };

    let run = run_promise_audit_on_conn(
        &conn,
        None,
        Some(&settings),
        cid,
        "r-2024",
        "r-2025",
        retry,
        &breaker,
    )
    .await
    .unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(run.provider_used, "openai_compatible");
    assert!(run.warning.is_none());
    assert_eq!(run.items.len(), 2);
    assert_eq!(run.items[0].status, "fulfilled");
    assert_eq!(run.items[0].base_source_page, Some(24));
    assert_eq!(run.items[0].target_source_page, Some(18));
    assert!(run.items[0].base_source_bbox.is_some());
    assert!(run.items[0].target_source_bbox.is_some());
    assert_eq!(run.items[0].metric_snapshots.len(), 1);
    assert!(run.items[0].metric_snapshots[0].human_verified);

    // Persisted in SQLite promise_audits
    let listed = list_promise_audits(&conn, cid, Some("r-2024"), Some("r-2025")).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].promise_title, run.items[0].promise_title);

    // Re-running replaces previous records for the same report pair (no duplicates)
    let _run2 = run_promise_audit_on_conn(
        &conn,
        None,
        Some(&settings),
        cid,
        "r-2024",
        "r-2025",
        retry,
        &breaker,
    )
    .await
    .unwrap();
    let listed_after_rerun =
        list_promise_audits(&conn, cid, Some("r-2024"), Some("r-2025")).unwrap();
    assert_eq!(listed_after_rerun.len(), 2);

    // Deleting one record works cleanly
    delete_promise_audit(&conn, &listed_after_rerun[0].id).unwrap();
    let listed_after_del =
        list_promise_audits(&conn, cid, Some("r-2024"), Some("r-2025")).unwrap();
    assert_eq!(listed_after_del.len(), 1);

    // Verify human_verified financial_metrics were NEVER altered
    let metrics_after = query_metrics(&conn, cid, true).unwrap();
    assert_eq!(metrics_after.len(), 2);
    assert!(metrics_after.iter().all(|m| m.human_verified));
    assert_eq!(
        metrics_after
            .iter()
            .find(|m| m.fiscal_year == 2025)
            .unwrap()
            .value_num,
        Some(120.0)
    );
}

#[tokio::test]
async fn promise_audit_offline_heuristic_and_open_circuit_breaker_fallback() {
    let conn = open_in_memory().unwrap();
    let cid = "A_SH:600901";
    seed_company(&conn, cid, "600901", "稳健电力");
    seed_report(&conn, "b-2024", cid, 2024, 120);
    seed_report(&conn, "t-2025", cid, 2025, 125);

    seed_section(&conn, "bs", "b-2024", "第三节", "第三节 管理层讨论与分析", 10, 40, true);
    seed_section(&conn, "ts", "t-2025", "第三节", "第三节 管理层讨论与分析", 10, 42, true);

    seed_chunk(
        &conn,
        "b-2024",
        21,
        0,
        Some("bs"),
        "2025年经营计划：预计实现营业收入增长10%，并保持现金分红规划不低于归母净利润50%。",
        BBox { x: 0.1, y: 0.2, w: 0.8, h: 0.1 },
    );
    seed_chunk(
        &conn,
        "t-2025",
        19,
        0,
        Some("ts"),
        "2025年公司顺利完成年度发电及营收计划，营业收入同比增长11.2%，现金分红比例达55%。",
        BBox { x: 0.1, y: 0.3, w: 0.8, h: 0.1 },
    );

    let offline_settings = AppSettings {
        llm_provider: "none".into(),
        llm_api_key: String::new(),
        ..AppSettings::default()
    };
    let breaker = CircuitBreaker::new(1, Duration::from_secs(60));
    let retry = RetryPolicy {
        max_attempts: 1,
        initial_backoff_ms: 10,
        max_backoff_ms: 20,
    };

    // Case 1: No API key -> offline_heuristic
    let res1 = run_promise_audit_on_conn(
        &conn,
        None,
        Some(&offline_settings),
        cid,
        "b-2024",
        "t-2025",
        retry,
        &breaker,
    )
    .await
    .unwrap();
    assert_eq!(res1.provider_used, "offline_heuristic");
    assert!(res1.warning.is_some());
    assert!(!res1.items.is_empty());
    assert_eq!(res1.items[0].base_source_page, Some(21));
    assert_eq!(res1.items[0].target_source_page, Some(19));
    assert_eq!(res1.items[0].status, "fulfilled");

    // Case 2: Open circuit breaker with configured key -> immediate fallback without network call
    breaker.record_failure();
    assert!(breaker.is_open());
    let key_settings = AppSettings {
        llm_provider: "openai_compatible".into(),
        llm_api_key: "sk-dummy".into(),
        llm_base_url: "http://127.0.0.1:1/v1".into(),
        llm_model: "mock".into(),
        ..AppSettings::default()
    };
    let res2 = run_promise_audit_on_conn(
        &conn,
        None,
        Some(&key_settings),
        cid,
        "b-2024",
        "t-2025",
        retry,
        &breaker,
    )
    .await
    .unwrap();
    assert_eq!(res2.provider_used, "offline_heuristic");
    assert!(res2.warning.as_deref().unwrap_or("").contains("熔断"));
}
