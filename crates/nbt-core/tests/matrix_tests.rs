use nbt_core::db::{open_database, open_in_memory, upsert_company};
use nbt_core::llm::{CircuitBreaker, RetryPolicy};
use nbt_core::matrix::{
    choose_scope_for_question, create_matrix_run, delete_matrix_run, delete_matrix_template,
    execute_matrix_cell, export_matrix_run_xlsx, finalize_matrix_run, get_matrix_run_detail,
    list_matrix_report_options, list_matrix_runs, list_matrix_templates, retrieve_matrix_cell_hits,
    save_matrix_cell, save_matrix_template, seed_builtin_matrix_templates, synthesize_matrix_cell,
    BUILTIN_TEMPLATE_ID, BUILTIN_TEMPLATE_SLUG,
};
use nbt_core::models::{
    AppSettings, Company, MatrixColumn, MatrixStartRequest, MatrixTemplate,
};
use nbt_core::rag::fts::{segment_text, SearchScope};
use rusqlite::{params, Connection};
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct MockHttpResponse {
    status: u16,
    reason: &'static str,
    body: String,
}

async fn spawn_mock_llm_server(
    handler: impl Fn(String, usize) -> MockHttpResponse + Send + Sync + 'static,
) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let counter = Arc::new(AtomicUsize::new(0));
    let c_clone = counter.clone();
    let handler = Arc::new(handler);

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let c_inner = c_clone.clone();
            let h = handler.clone();
            tokio::spawn(async move {
                let mut buf = Vec::with_capacity(8192);
                let mut tmp = [0u8; 4096];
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
                            let header_str = String::from_utf8_lossy(&buf[..pos]);
                            for line in header_str.lines() {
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

                let body_str = if let Some(he) = header_end {
                    String::from_utf8_lossy(&buf[he..]).to_string()
                } else {
                    String::new()
                };
                let idx = c_inner.fetch_add(1, Ordering::SeqCst);
                let resp = h(body_str, idx);
                let raw = format!(
                    "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp.status,
                    resp.reason,
                    resp.body.len(),
                    resp.body
                );
                let _ = socket.write_all(raw.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });

    (format!("http://{}/v1", addr), counter)
}

fn openai_chat_json(inner_json: &str) -> String {
    serde_json::json!({
        "id": "mock-matrix-chat",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": inner_json
            }
        }]
    })
    .to_string()
}

fn seed_company(conn: &Connection, id: &str, code: &str, name: &str) {
    let comp = Company {
        id: id.into(),
        market: "A_SH".into(),
        code: code.into(),
        name: name.into(),
        pinyin: "test".into(),
        org_id: None,
        industry: Some("消费".into()),
        currency: "CNY".into(),
        accounting_standard: "CAS".into(),
        in_watchlist: true,
        latest_price: Some(100.0),
        latest_pe_ttm: Some(18.0),
        latest_pb_mrq: Some(4.0),
        total_market_cap: Some(1.2e11),
        updated_at: "2026-12-30T00:00:00Z".into(),
    };
    upsert_company(conn, &comp).unwrap();
}

fn seed_report(
    conn: &Connection,
    report_id: &str,
    company_id: &str,
    fiscal_year: i32,
    report_type: &str,
    title: &str,
    page_count: i32,
) {
    conn.execute(
        "INSERT INTO reports (
            id, company_id, market, fiscal_year, report_type, title, announcement_id,
            sha256, file_path, page_count, is_revised, parse_status, created_at
        ) VALUES (?1, ?2, 'A_SH', ?3, ?4, ?5, NULL, ?6, '/tmp/mock.pdf', ?7, 0, 'parsed', '2026-12-30T00:00:00Z')",
        params![
            report_id,
            company_id,
            fiscal_year,
            report_type,
            title,
            format!("sha-{}", report_id),
            page_count
        ],
    )
    .unwrap();
}

fn insert_section(
    conn: &Connection,
    section_id: &str,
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
            section_id,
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

fn insert_chunk(
    conn: &Connection,
    report_id: &str,
    page_number: i32,
    chunk_index: i32,
    section_id: Option<&str>,
    content: &str,
    bbox_json: &str,
) {
    let segmented = segment_text(content);
    conn.execute(
        "INSERT INTO report_chunks (
            report_id, page_number, chunk_index, section_id, chunk_type,
            content, segmented_content, bbox_json, token_count
        ) VALUES (?1, ?2, ?3, ?4, 'paragraph', ?5, ?6, ?7, 32)",
        params![
            report_id,
            page_number,
            chunk_index,
            section_id,
            content,
            segmented,
            bbox_json
        ],
    )
    .unwrap();
}

#[test]
fn test_builtin_template_seeding_and_custom_crud() {
    let conn = open_in_memory().unwrap();
    // Calling seed again must be completely idempotent
    seed_builtin_matrix_templates(&conn).unwrap();
    seed_builtin_matrix_templates(&conn).unwrap();

    let templates = list_matrix_templates(&conn).unwrap();
    assert_eq!(templates.len(), 1);
    let builtin = &templates[0];
    assert_eq!(builtin.id, BUILTIN_TEMPLATE_ID);
    assert_eq!(builtin.slug, BUILTIN_TEMPLATE_SLUG);
    assert_eq!(builtin.name, "A股年报核心研究五维模板");
    assert!(builtin.is_builtin);
    let keys: Vec<&str> = builtin.columns.iter().map(|c| c.col_key.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            "revenue_drivers",
            "capex_expansion",
            "dividend_return",
            "top5_customers",
            "key_risks"
        ]
    );

    // Built-in template cannot be deleted or overwritten directly
    assert!(delete_matrix_template(&conn, BUILTIN_TEMPLATE_ID).is_err());
    assert!(save_matrix_template(&conn, builtin).is_err());

    // Create custom template
    let custom = save_matrix_template(
        &conn,
        &MatrixTemplate {
            id: String::new(),
            slug: String::new(),
            name: "高股息红利追踪模板".to_string(),
            description: "聚焦分红率与资本开支拐点".to_string(),
            columns: vec![
                MatrixColumn {
                    col_key: "div_policy".to_string(),
                    label: "分红承诺".to_string(),
                    question: "未来三年现金分红比例下限承诺是什么？".to_string(),
                    scope_hint: Some("narrative".to_string()),
                },
                MatrixColumn {
                    col_key: "debt_detail".to_string(),
                    label: "有息负债明细".to_string(),
                    question: "短期借款与长期借款到期结构及利率水平？".to_string(),
                    scope_hint: Some("auto".to_string()),
                },
            ],
            is_builtin: false,
            updated_at: String::new(),
        },
    )
    .unwrap();
    assert!(!custom.is_builtin);
    assert!(!custom.id.is_empty());
    assert_eq!(list_matrix_templates(&conn).unwrap().len(), 2);

    // Update custom template
    let mut updated_input = custom.clone();
    updated_input.name = "高股息红利追踪模板 V2".to_string();
    let updated = save_matrix_template(&conn, &updated_input).unwrap();
    assert_eq!(updated.id, custom.id);
    assert_eq!(updated.name, "高股息红利追踪模板 V2");

    // Delete custom template
    delete_matrix_template(&conn, &custom.id).unwrap();
    assert_eq!(list_matrix_templates(&conn).unwrap().len(), 1);
}

#[test]
fn test_choose_scope_for_question_smart_routing() {
    // Explicit hints always take priority
    assert_eq!(
        choose_scope_for_question("商誉减值明细", Some("narrative")),
        SearchScope::Narrative
    );
    assert_eq!(
        choose_scope_for_question("核心营收驱动", Some("all")),
        SearchScope::All
    );
    assert_eq!(
        choose_scope_for_question("管理层讨论", Some("core_chapters")),
        SearchScope::CoreChapters
    );
    assert_eq!(
        choose_scope_for_question("管理层讨论", Some("financial_report")),
        SearchScope::FinancialReport
    );

    // Auto / None: footnote drill-down questions -> All
    for q in [
        "前五大客户销售占比及集中度变化",
        "商誉余额及减值测试关键假设",
        "应收账款账龄结构与坏账准备",
        "关联交易定价公允性与附注披露",
        "在建工程转固进度与资本化利息",
        "存货跌价准备计提比例",
        "短期借款与长期借款期限结构",
        "主要会计政策变更说明",
    ] {
        assert_eq!(
            choose_scope_for_question(q, Some("auto")),
            SearchScope::All,
            "expected All for question: {}",
            q
        );
    }

    // Auto / None: MD&A / strategy / dividend / risk / capex -> Narrative
    for q in [
        "报告期核心营收增长驱动与毛利率变化原因",
        "未来年度资本开支与产能扩建指引",
        "现金分红预案与股东回报承诺",
        "管理层披露的主要经营风险与应对策略",
    ] {
        assert_eq!(
            choose_scope_for_question(q, None),
            SearchScope::Narrative,
            "expected Narrative for question: {}",
            q
        );
    }
}

#[test]
fn test_report_options_and_narrative_to_all_fallback() {
    let conn = open_in_memory().unwrap();
    seed_company(&conn, "A_SH:600519", "600519", "贵州茅台");
    seed_report(
        &conn,
        "rep-mt-2024",
        "A_SH:600519",
        2024,
        "annual",
        "贵州茅台2024年年度报告",
        180,
    );
    insert_section(&conn, "s-mda", "rep-mt-2024", "第三节", "管理层讨论与分析", 10, 45, true);
    insert_section(&conn, "s-fin", "rep-mt-2024", "第十节", "财务报告", 80, 180, false);

    insert_chunk(
        &conn,
        "rep-mt-2024",
        22,
        0,
        Some("s-mda"),
        "报告期公司核心营收同比增长15.7%，茅台酒直销渠道占比持续提升，毛利率保持在91.9%。",
        r#"{"x":0.10,"y":0.20,"w":0.80,"h":0.06}"#,
    );
    // Place a rare special term only in financial report footnote (page 135)
    insert_chunk(
        &conn,
        "rep-mt-2024",
        135,
        0,
        Some("s-fin"),
        "境外子公司稀土特种包装材料采购合同履约保证金期末余额为3,200万元。",
        r#"{"x":0.12,"y":0.44,"w":0.76,"h":0.05}"#,
    );

    let options = list_matrix_report_options(&conn).unwrap();
    assert_eq!(options.len(), 1);
    assert_eq!(options[0].company_code, "600519");
    assert_eq!(options[0].company_name, "贵州茅台");
    assert_eq!(options[0].chunk_count, 2);

    // Narrative hit works without expanding to All
    let (scope_nar, hits_nar) = retrieve_matrix_cell_hits(
        &conn,
        None,
        "rep-mt-2024",
        "核心营收增长与直销渠道毛利率",
        Some("auto"),
        6,
    )
    .unwrap();
    assert_eq!(scope_nar, SearchScope::Narrative);
    assert_eq!(hits_nar.len(), 1);
    assert_eq!(hits_nar[0].page_number, 22);

    // Question defaults to Narrative, has 0 Narrative hits, so automatically falls back to All
    let (scope_fb, hits_fb) = retrieve_matrix_cell_hits(
        &conn,
        None,
        "rep-mt-2024",
        "稀土特种包装材料履约保证金",
        Some("auto"),
        6,
    )
    .unwrap();
    assert_eq!(scope_fb, SearchScope::All);
    assert_eq!(hits_fb.len(), 1);
    assert_eq!(hits_fb[0].page_number, 135);
}

#[tokio::test]
async fn test_matrix_cell_offline_mock_llm_fallback_and_xlsx_export() {
    let temp_dir = std::env::temp_dir().join(format!("nbt-matrix-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&temp_dir).unwrap();
    let db_path = temp_dir.join("matrix_test.sqlite");

    {
        let conn = open_database(&db_path).unwrap();
        seed_company(&conn, "A_SH:600519", "600519", "贵州茅台");
        seed_company(&conn, "A_SZ:000858", "000858", "五粮液");

        seed_report(
            &conn,
            "rep-mt-2024",
            "A_SH:600519",
            2024,
            "annual",
            "贵州茅台2024年年度报告",
            180,
        );
        insert_section(&conn, "mt-mda", "rep-mt-2024", "第三节", "管理层讨论与分析", 12, 48, true);
        insert_section(&conn, "mt-fin", "rep-mt-2024", "第十节", "财务报告", 90, 180, false);

        insert_chunk(
            &conn,
            "rep-mt-2024",
            18,
            0,
            Some("mt-mda"),
            "2024年公司实现营业总收入1741亿元，同比增长15.66%，核心产品茅台酒量价齐升，系列酒突破240亿元。",
            r#"{"x":0.08,"y":0.18,"w":0.84,"h":0.07}"#,
        );
        insert_chunk(
            &conn,
            "rep-mt-2024",
            28,
            1,
            Some("mt-mda"),
            "i茅台数字营销平台全年实现不含税收入超200亿元，直销渠道成为营收增长核心驱动引擎，毛利率达92.1%。",
            r#"{"x":0.09,"y":0.52,"w":0.82,"h":0.06}"#,
        );
        insert_chunk(
            &conn,
            "rep-mt-2024",
            122,
            0,
            Some("mt-fin"),
            "附注披露：前五大客户销售额合计占年度销售总额比例为11.45%，其中无关联方大客户，客户集中度较低。",
            r#"{"x":0.11,"y":0.33,"w":0.78,"h":0.05}"#,
        );

        seed_report(
            &conn,
            "rep-wly-2024",
            "A_SZ:000858",
            2024,
            "annual",
            "五粮液2024年年度报告",
            170,
        );
        insert_section(&conn, "wly-mda", "rep-wly-2024", "第三节", "管理层讨论与分析", 10, 46, true);
        insert_chunk(
            &conn,
            "rep-wly-2024",
            21,
            0,
            Some("wly-mda"),
            "五粮液2024年营业收入实现稳健增长，第八代五粮液动销良好，核心营收驱动来自高价位酒放量。",
            r#"{"x":0.10,"y":0.25,"w":0.80,"h":0.06}"#,
        );
    }

    let columns = vec![
        MatrixColumn {
            col_key: "revenue_drivers".to_string(),
            label: "核心营收驱动".to_string(),
            question: "核心营收增长驱动因素及毛利率变化是什么？".to_string(),
            scope_hint: Some("auto".to_string()),
        },
        MatrixColumn {
            col_key: "top5_customers".to_string(),
            label: "前五大客户/集中度变化".to_string(),
            question: "前五大客户销售额占比及集中度如何？".to_string(),
            scope_hint: Some("auto".to_string()),
        },
    ];

    let detail = {
        let conn = open_database(&db_path).unwrap();
        create_matrix_run(
            &conn,
            &MatrixStartRequest {
                title: Some("2024白酒横向矩阵测试".to_string()),
                row_mode: "multi_company_year".to_string(),
                template_id: Some(BUILTIN_TEMPLATE_ID.to_string()),
                company_id: None,
                fiscal_year: Some(2024),
                report_ids: vec!["rep-mt-2024".to_string(), "rep-wly-2024".to_string()],
                columns: columns.clone(),
            },
        )
        .unwrap()
    };
    assert_eq!(detail.run.total_cells, 4);
    assert_eq!(detail.cells.len(), 4);

    // 1) Mock HTTP LLM returning structured JSON pointing best_hit_index to 2
    let (mock_url, mock_calls) = spawn_mock_llm_server(|_body, _idx| MockHttpResponse {
        status: 200,
        reason: "OK",
        body: openai_chat_json(
            r#"{"summary":"2024年营收1741亿元(+15.66%)，i茅台与直销渠道驱动毛利率升至92.1%。","detail":"- 营业总收入1741亿元，同比+15.66% [2024年报 P18]\n- i茅台不含税收入超200亿元，毛利率92.1% [2024年报 P28]","best_hit_index":2}"#,
        ),
    })
    .await;

    let llm_settings = AppSettings {
        llm_provider: "openai_compatible".to_string(),
        llm_api_key: "test-mock-key-never-real".to_string(),
        llm_base_url: mock_url,
        llm_model: "mock-model".to_string(),
        ..AppSettings::default()
    };
    let breaker = CircuitBreaker::new(3, Duration::from_secs(60));
    let fast_retry = RetryPolicy {
        max_attempts: 1,
        initial_backoff_ms: 10,
        max_backoff_ms: 20,
    };

    let row_mt = detail.run.rows.iter().find(|r| r.report_id == "rep-mt-2024").unwrap();
    let row_wly = detail.run.rows.iter().find(|r| r.report_id == "rep-wly-2024").unwrap();

    // Cell (mt, revenue_drivers) via Mock LLM
    let c_mt_rev = detail
        .cells
        .iter()
        .find(|c| c.row_key == "rep-mt-2024" && c.col_key == "revenue_drivers")
        .unwrap()
        .clone();
    let done_mt_rev = execute_matrix_cell(
        &db_path,
        None,
        c_mt_rev,
        row_mt,
        &columns[0],
        &llm_settings,
        fast_retry,
        &breaker,
    )
    .await
    .unwrap();
    assert_eq!(mock_calls.load(Ordering::SeqCst), 1);
    assert_eq!(done_mt_rev.status, "done");
    assert_eq!(done_mt_rev.scope_used, "narrative");
    assert_eq!(done_mt_rev.provider_used.as_deref(), Some("openai_compatible"));
    assert!(done_mt_rev.answer_summary.contains("1741亿元"));
    assert_eq!(done_mt_rev.source_report_id.as_deref(), Some("rep-mt-2024"));
    // Both P18 and P28 matched; best_hit_index = 2 picks whichever hit is index 1 (second hit)
    assert!(matches!(done_mt_rev.source_page, Some(18) | Some(28)));
    assert!(done_mt_rev.source_bbox.is_some());
    assert!(done_mt_rev.citations.len() >= 2);

    // Cell (mt, top5_customers) via offline mode (no API key) -> must select Scope::All and hit P122
    let offline_settings = AppSettings::default();
    let c_mt_top5 = detail
        .cells
        .iter()
        .find(|c| c.row_key == "rep-mt-2024" && c.col_key == "top5_customers")
        .unwrap()
        .clone();
    let done_mt_top5 = execute_matrix_cell(
        &db_path,
        None,
        c_mt_top5,
        row_mt,
        &columns[1],
        &offline_settings,
        fast_retry,
        &breaker,
    )
    .await
    .unwrap();
    assert_eq!(done_mt_top5.status, "done");
    assert_eq!(done_mt_top5.scope_used, "all");
    assert_eq!(done_mt_top5.provider_used.as_deref(), Some("offline_rag"));
    assert_eq!(done_mt_top5.source_page, Some(122));
    assert!(done_mt_top5.source_snippet.as_deref().unwrap_or("").contains("11.45%"));

    // Cell (wly, revenue_drivers) via failing Mock HTTP (500) -> safe fallback preserving bbox & citations
    let (fail_url, _) = spawn_mock_llm_server(|_, _| MockHttpResponse {
        status: 500,
        reason: "Internal Server Error",
        body: r#"{"error":"mock outage"}"#.to_string(),
    })
    .await;
    let fail_settings = AppSettings {
        llm_provider: "openai_compatible".to_string(),
        llm_api_key: "test-mock-key-fail".to_string(),
        llm_base_url: fail_url,
        llm_model: "mock-model".to_string(),
        ..AppSettings::default()
    };
    let c_wly_rev = detail
        .cells
        .iter()
        .find(|c| c.row_key == "rep-wly-2024" && c.col_key == "revenue_drivers")
        .unwrap()
        .clone();
    let done_wly_rev = execute_matrix_cell(
        &db_path,
        None,
        c_wly_rev,
        row_wly,
        &columns[0],
        &fail_settings,
        fast_retry,
        &breaker,
    )
    .await
    .unwrap();
    assert_eq!(done_wly_rev.status, "done");
    assert_eq!(done_wly_rev.provider_used.as_deref(), Some("offline_fallback"));
    assert_eq!(done_wly_rev.source_page, Some(21));
    assert!(done_wly_rev.source_bbox.is_some());
    assert!(!done_wly_rev.citations.is_empty());

    // Cell (wly, top5_customers) -> no matching chunk -> "empty"
    let c_wly_top5 = detail
        .cells
        .iter()
        .find(|c| c.row_key == "rep-wly-2024" && c.col_key == "top5_customers")
        .unwrap()
        .clone();
    let done_wly_top5 = synthesize_matrix_cell(
        c_wly_top5,
        row_wly,
        &columns[1],
        SearchScope::All,
        Vec::new(),
        &offline_settings,
        fast_retry,
        &breaker,
    )
    .await;
    assert_eq!(done_wly_top5.status, "empty");

    // Persist all 4 cells to SQLite, finalize run, verify reload & export real .xlsx
    let xlsx_path = temp_dir.join("matrix_export.xlsx");
    {
        let conn = open_database(&db_path).unwrap();
        for cell in [&done_mt_rev, &done_mt_top5, &done_wly_rev, &done_wly_top5] {
            save_matrix_cell(&conn, cell).unwrap();
        }
        let (completed, total, failed, status) =
            finalize_matrix_run(&conn, &detail.run.id).unwrap();
        assert_eq!((completed, total, failed), (4, 4, 0));
        assert_eq!(status, "completed");

        let runs = list_matrix_runs(&conn, 10).unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].completed_cells, 4);

        let reloaded = get_matrix_run_detail(&conn, &detail.run.id).unwrap().unwrap();
        assert_eq!(reloaded.cells.len(), 4);

        let saved_path = export_matrix_run_xlsx(&conn, &detail.run.id, &xlsx_path).unwrap();
        assert_eq!(saved_path, xlsx_path.to_string_lossy());

        // Inspect exported .xlsx ZIP structure & content
        let file = std::fs::File::open(&xlsx_path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut workbook_xml = String::new();
        archive
            .by_name("xl/workbook.xml")
            .unwrap()
            .read_to_string(&mut workbook_xml)
            .unwrap();
        assert!(workbook_xml.contains("矩阵结论总览"));
        assert!(workbook_xml.contains("溯源明细与证据"));

        let mut sheet1_xml = String::new();
        archive
            .by_name("xl/worksheets/sheet1.xml")
            .unwrap()
            .read_to_string(&mut sheet1_xml)
            .unwrap();
        assert!(sheet1_xml.contains("frozen"), "Sheet 1 should freeze row 1 & col 1");

        let mut shared_xml = String::new();
        if let Ok(mut ss) = archive.by_name("xl/sharedStrings.xml") {
            ss.read_to_string(&mut shared_xml).unwrap();
        }
        let combined = format!("{}\n{}", sheet1_xml, shared_xml);
        assert!(combined.contains("1741亿元"));
        assert!(combined.contains("[2024年报 P122]"));
        assert!(combined.contains("11.45%"));

        // Delete run cascades cleanly
        delete_matrix_run(&conn, &detail.run.id).unwrap();
        assert!(get_matrix_run_detail(&conn, &detail.run.id).unwrap().is_none());
    }

    let _ = std::fs::remove_dir_all(&temp_dir);
}
