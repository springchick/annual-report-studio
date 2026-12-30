use nbt_core::db::{open_in_memory, upsert_company};
use nbt_core::export::xlsx::export_company_xlsx;
use nbt_core::llm::{call_llm_json_extraction, CircuitBreaker, RetryPolicy};
use nbt_core::metrics::extractor::run_report_extraction_on_conn;
use nbt_core::metrics::{
    manual_verify_metric, query_metrics, run_accounting_checks_detailed, upsert_metric,
};
use nbt_core::models::{AppSettings, BBox, Company, FinancialMetric, ResolvedEndpoint};
use nbt_core::pdf::locator::{locate_financial_statement_pages, StatementPageKind};
use rusqlite::params;
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct MockHttpResponse {
    status: u16,
    reason: &'static str,
    body: String,
}

async fn spawn_mock_server(
    handler: impl Fn(String, usize) -> MockHttpResponse + Send + Sync + 'static,
) -> (String, Arc<AtomicUsize>, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let counter = Arc::new(AtomicUsize::new(0));
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let c_clone = counter.clone();
    let b_clone = bodies.clone();
    let handler = Arc::new(handler);

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let c_inner = c_clone.clone();
            let b_inner = b_clone.clone();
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
                b_inner.lock().unwrap().push(body_str.clone());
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

    (format!("http://{}/v1", addr), counter, bodies)
}

fn openai_chat_json(inner_json: &str) -> String {
    serde_json::json!({
        "id": "mock-chat",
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

fn seed_company(conn: &rusqlite::Connection, id: &str, code: &str, name: &str) {
    let comp = Company {
        id: id.into(),
        market: "A_SH".into(),
        code: code.into(),
        name: name.into(),
        pinyin: "test".into(),
        org_id: None,
        industry: Some("白酒".into()),
        currency: "CNY".into(),
        accounting_standard: "CAS".into(),
        in_watchlist: true,
        latest_price: Some(1500.0),
        latest_pe_ttm: Some(22.0),
        latest_pb_mrq: Some(7.5),
        total_market_cap: None,
        updated_at: "2026-12-30T00:00:00Z".into(),
    };
    upsert_company(conn, &comp).unwrap();
}

fn insert_chunk(
    conn: &rusqlite::Connection,
    report_id: &str,
    page: i32,
    idx: i32,
    chunk_type: &str,
    content: &str,
    bbox_json: &str,
) {
    conn.execute(
        "INSERT INTO report_chunks (
            report_id, page_number, chunk_index, section_id, chunk_type,
            content, segmented_content, bbox_json, token_count
        ) VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?5, ?6, 20)",
        params![report_id, page, idx, chunk_type, content, bbox_json],
    )
    .unwrap();
}

#[test]
fn test_multimarket_financial_statement_locator() {
    // A-share simplified Chinese (skips TOC & deprioritizes parent-only statement)
    let a_pages = vec![
        (
            2,
            "目录\n合并资产负债表 ........ 80\n合并利润表 ........ 84\n合并现金流量表 ........ 86"
                .to_string(),
        ),
        (
            6,
            "第二节 主要会计数据和财务指标 营业收入 100 200 300 400 500 600 700 800 900".to_string(),
        ),
        (
            18,
            "利润分配预案 现金分红 每10股派 276.73元 主营业务分行业 分产品 2024 2023".to_string(),
        ),
        (
            80,
            "合并资产负债表 资产总计 280000 负债合计 50000 所有者权益合计 230000 流动资产合计 200000"
                .to_string(),
        ),
        (
            82,
            "母公司资产负债表 资产总计 180000 负债合计 30000 所有者权益合计 150000".to_string(),
        ),
        (
            84,
            "合并利润表 营业收入 170800 归属于母公司所有者的净利润 86200 基本每股收益 68.64"
                .to_string(),
        ),
        (
            86,
            "合并现金流量表 经营活动产生的现金流量净额 92400 投资活动产生的现金流量净额 -8500 筹资活动产生的现金流量净额 -60000"
                .to_string(),
        ),
    ];
    let a_loc = locate_financial_statement_pages(&a_pages, 120);
    let a_nums: Vec<i32> = a_loc.iter().map(|p| p.page_number).collect();
    assert!(!a_nums.contains(&2), "TOC should be skipped");
    assert!(a_nums.contains(&80), "should locate consolidated BS");
    assert!(a_nums.contains(&84), "should locate consolidated IS");
    assert!(a_nums.contains(&86), "should locate consolidated CF");
    assert!(a_nums.contains(&6), "should locate summary metrics");
    assert!(a_nums.contains(&18), "should locate dividend page");
    assert!(!a_nums.contains(&82), "parent-only BS should be deprioritized");

    // HK Traditional Chinese
    let hk_pages = vec![
        (
            5,
            "財務摘要 主要財務數據 收入總額 600000 550000 500000 100 200 300 400 500".to_string(),
        ),
        (
            90,
            "綜合財務狀況表 資產總值 1600000 負債總額 700000 權益總額 900000 流動資產 500000"
                .to_string(),
        ),
        (
            92,
            "綜合損益表 營業額 600000 本公司擁有人應佔溢利 190000 每股盈利 20.5 除稅前溢利 230000"
                .to_string(),
        ),
        (
            94,
            "綜合現金流量表 經營活動產生之現金流量淨額 220000 投資活動所用現金淨額 -90000"
                .to_string(),
        ),
    ];
    let hk_loc = locate_financial_statement_pages(&hk_pages, 200);
    assert!(hk_loc.iter().any(|p| p.page_number == 90 && p.kind == StatementPageKind::BalanceSheet));
    assert!(hk_loc.iter().any(|p| p.page_number == 92 && p.kind == StatementPageKind::IncomeStatement));
    assert!(hk_loc.iter().any(|p| p.page_number == 94 && p.kind == StatementPageKind::CashFlow));

    // US 10-K English
    let us_pages = vec![
        (
            50,
            "Consolidated Balance Sheets Total assets 352583 Total liabilities 290437 Total stockholders' equity 62146 Current assets 143566"
                .to_string(),
        ),
        (
            51,
            "Consolidated Statements of Operations Net sales 391035 Operating income 123216 Net income 93736 Diluted earnings per share 6.08"
                .to_string(),
        ),
        (
            53,
            "Consolidated Statements of Cash Flows Cash flows from operating activities 118254 Cash flows from investing activities 2935 Cash flows from financing activities -121983"
                .to_string(),
        ),
    ];
    let us_loc = locate_financial_statement_pages(&us_pages, 80);
    assert_eq!(us_loc.len(), 3);
    assert_eq!(us_loc[0].page_number, 50);
    assert_eq!(us_loc[1].page_number, 51);
    assert_eq!(us_loc[2].page_number, 53);

    // Sparse / scanned PDF returns low-density pages for L3 fallback
    let scanned_loc = locate_financial_statement_pages(&[], 5);
    assert!(!scanned_loc.is_empty());
    assert!(scanned_loc.iter().all(|p| p.is_low_density));
}

#[tokio::test]
async fn test_l2_extraction_restatement_and_human_lock_e2e() {
    let (base_url, req_count, _) = spawn_mock_server(|body, _idx| {
        let is_2024 = body.contains("报告财年（report_year）：2024");
        let inner = if !is_2024 {
            serde_json::json!({
                "accounting_standard": "CAS",
                "currency": "CNY",
                "default_unit_scale": "亿元",
                "metrics": [
                    { "metric_key": "revenue", "metric_label": "营业收入", "fiscal_year": 2023, "report_year": 2023, "value_num": 1476.94, "unit_scale": "亿元", "source_page": 10, "source_quote": "营业收入 1476.94" },
                    { "metric_key": "total_assets", "metric_label": "资产总计", "fiscal_year": 2023, "report_year": 2023, "value_num": 2726.00, "unit_scale": "亿元", "source_page": 11, "source_quote": "资产总计 2726.00" },
                    { "metric_key": "total_liabilities", "metric_label": "负债合计", "fiscal_year": 2023, "report_year": 2023, "value_num": 489.00, "unit_scale": "亿元", "source_page": 11, "source_quote": "负债合计 489.00" },
                    { "metric_key": "total_equity", "metric_label": "所有者权益合计", "fiscal_year": 2023, "report_year": 2023, "value_num": 2237.00, "unit_scale": "亿元", "source_page": 11, "source_quote": "所有者权益合计 2237.00" }
                ]
            })
        } else {
            serde_json::json!({
                "accounting_standard": "CAS",
                "currency": "CNY",
                "default_unit_scale": "亿元",
                "metrics": [
                    { "metric_key": "revenue", "metric_label": "营业收入", "fiscal_year": 2024, "report_year": 2024, "value_num": 1708.99, "unit_scale": "亿元", "source_page": 12, "source_quote": "营业收入 1708.99" },
                    { "metric_key": "revenue", "metric_label": "营业收入", "fiscal_year": 2023, "report_year": 2024, "value_num": 1505.60, "unit_scale": "亿元", "source_page": 12, "source_quote": "营业收入 1505.60" },
                    { "metric_key": "net_income_parent", "metric_label": "归母净利润", "fiscal_year": 2024, "report_year": 2024, "value_num": 862.28, "unit_scale": "亿元", "source_page": 12, "source_quote": "归母净利润 862.28" },
                    { "metric_key": "operating_cash_flow", "metric_label": "经营现金流净额", "fiscal_year": 2024, "report_year": 2024, "value_num": 924.64, "unit_scale": "亿元", "source_page": 13, "source_quote": "经营活动产生的现金流量净额 924.64" },
                    { "metric_key": "total_assets", "metric_label": "资产总计", "fiscal_year": 2024, "report_year": 2024, "value_num": 2989.00, "unit_scale": "亿元", "source_page": 14, "source_quote": "资产总计 2989.00" },
                    { "metric_key": "total_liabilities", "metric_label": "负债合计", "fiscal_year": 2024, "report_year": 2024, "value_num": 569.00, "unit_scale": "亿元", "source_page": 14, "source_quote": "负债合计 569.00" },
                    { "metric_key": "total_equity", "metric_label": "所有者权益合计", "fiscal_year": 2024, "report_year": 2024, "value_num": 2420.00, "unit_scale": "亿元", "source_page": 14, "source_quote": "所有者权益合计 2420.00" }
                ]
            })
        };
        MockHttpResponse {
            status: 200,
            reason: "OK",
            body: openai_chat_json(&inner.to_string()),
        }
    })
    .await;

    let conn = open_in_memory().unwrap();
    seed_company(&conn, "A_SH:600519", "600519", "贵州茅台");

    // 2023 report
    conn.execute(
        "INSERT INTO reports (id, company_id, market, fiscal_year, title, sha256, file_path, page_count, is_revised, parse_status, created_at)
         VALUES ('r2023', 'A_SH:600519', 'A_SH', 2023, '贵州茅台2023年年度报告', 'sha23', 'dummy23.pdf', 120, 0, 'indexed', '2026-12-30T00:00:00Z')",
        [],
    ).unwrap();
    insert_chunk(&conn, "r2023", 10, 0, "table", "合并利润表 单位：亿元 营业总收入 1476.94 营业收入 1476.94 营业成本 120.50 归属于母公司所有者的净利润 747.34 基本每股收益 59.49", r#"{"x":0.1,"y":0.25,"w":0.8,"h":0.12}"#);
    insert_chunk(&conn, "r2023", 11, 1, "table", "合并资产负债表 单位：亿元 流动资产合计 2100.00 资产总计 2726.00 流动负债合计 420.00 负债合计 489.00 所有者权益合计 2237.00", r#"{"x":0.1,"y":0.30,"w":0.8,"h":0.15}"#);

    // 2024 report (includes restated 2023 revenue)
    conn.execute(
        "INSERT INTO reports (id, company_id, market, fiscal_year, title, sha256, file_path, page_count, is_revised, parse_status, created_at)
         VALUES ('r2024', 'A_SH:600519', 'A_SH', 2024, '贵州茅台2024年年度报告', 'sha24', 'dummy24.pdf', 130, 0, 'indexed', '2026-12-30T00:00:00Z')",
        [],
    ).unwrap();
    insert_chunk(&conn, "r2024", 12, 0, "table", "合并利润表 单位：亿元 营业总收入 1708.99 营业收入 1708.99 2023年追溯重述 1505.60 归母净利润 862.28 基本每股收益 68.64", r#"{"x":0.12,"y":0.22,"w":0.76,"h":0.14}"#);
    insert_chunk(&conn, "r2024", 13, 1, "table", "合并现金流量表 单位：亿元 经营活动产生的现金流量净额 924.64 投资活动产生的现金流量净额 -85.00 筹资活动产生的现金流量净额 -600.00", r#"{"x":0.12,"y":0.35,"w":0.76,"h":0.10}"#);
    insert_chunk(&conn, "r2024", 14, 2, "table", "合并资产负债表 单位：亿元 流动资产合计 2300.00 资产总计 2989.00 流动负债合计 510.00 负债合计 569.00 所有者权益合计 2420.00", r#"{"x":0.12,"y":0.40,"w":0.76,"h":0.18}"#);

    let settings = AppSettings {
        llm_provider: "openai_compatible".into(),
        llm_api_key: "sk-mock".into(),
        llm_base_url: base_url,
        llm_model: "mock-model".into(),
        llm_fast_model: "mock-model".into(),
        vision_enabled: false,
        ..AppSettings::default()
    };
    let retry = RetryPolicy {
        max_attempts: 2,
        initial_backoff_ms: 10,
        max_backoff_ms: 40,
    };
    let breaker = CircuitBreaker::new(3, Duration::from_secs(60));
    let mut stages = Vec::new();

    let r1 = run_report_extraction_on_conn(
        &conn, "r2023", &settings, retry, &breaker, "job-1", 1, 2, |ev| stages.push(ev.stage),
    )
    .await
    .unwrap();
    assert_eq!(r1.metrics_extracted, 4);
    assert_eq!(r1.warning_count, 0);

    let r2 = run_report_extraction_on_conn(
        &conn, "r2024", &settings, retry, &breaker, "job-1", 2, 2, |_| {},
    )
    .await
    .unwrap();
    assert_eq!(r2.metrics_extracted, 7);
    assert_eq!(r2.warning_count, 0);
    assert!(stages.contains(&"locating_pages".to_string()));
    assert!(stages.contains(&"l2_extracting".to_string()));
    assert!(stages.contains(&"reconciling".to_string()));
    assert!(stages.contains(&"completed".to_string()));

    // Check dual-version restatement switching
    let restated = query_metrics(&conn, "A_SH:600519", true).unwrap();
    let orig = query_metrics(&conn, "A_SH:600519", false).unwrap();
    let rev23_restated = restated.iter().find(|m| m.metric_key == "revenue" && m.fiscal_year == 2023).unwrap();
    let rev23_orig = orig.iter().find(|m| m.metric_key == "revenue" && m.fiscal_year == 2023).unwrap();
    assert_eq!(rev23_restated.report_year, 2024);
    assert_eq!(rev23_restated.value_num, Some(1505.60));
    assert_eq!(rev23_orig.report_year, 2023);
    assert_eq!(rev23_orig.value_num, Some(1476.94));
    assert_eq!(rev23_restated.source_page, Some(12));
    assert!(rev23_restated.source_bbox.is_some());

    // Lock 2024 revenue as human_verified and re-run extraction — MUST NOT overwrite
    let rev24 = restated.iter().find(|m| m.metric_key == "revenue" && m.fiscal_year == 2024).unwrap();
    manual_verify_metric(&conn, &rev24.id, 1711.23, Some("亿元"), true, Some("人工核对原表")).unwrap();
    let r2_again = run_report_extraction_on_conn(
        &conn, "r2024", &settings, retry, &breaker, "job-2", 1, 1, |_| {},
    )
    .await
    .unwrap();
    assert!(r2_again.metrics_skipped_locked >= 1);

    let after = query_metrics(&conn, "A_SH:600519", true).unwrap();
    let rev24_after = after.iter().find(|m| m.metric_key == "revenue" && m.fiscal_year == 2024).unwrap();
    assert_eq!(rev24_after.value_num, Some(1711.23));
    assert!(rev24_after.human_verified);
    assert_eq!(rev24_after.check_status, "human_verified");
    assert_eq!(req_count.load(Ordering::SeqCst), 3);

    // Export XLSX and confirm it contains the human_verified value 1711.23 and audit sheet
    let tmp = std::env::temp_dir().join(format!("nbt_xlsx_e2e_{}", uuid::Uuid::new_v4()));
    let xlsx_path = tmp.join("model.xlsx");
    export_company_xlsx(&conn, "A_SH:600519", true, &xlsx_path).unwrap();
    let file = std::fs::File::open(&xlsx_path).unwrap();
    let mut zip = zip::ZipArchive::new(file).unwrap();
    let mut sheet1 = String::new();
    zip.by_name("xl/worksheets/sheet1.xml").unwrap().read_to_string(&mut sheet1).unwrap();
    assert!(sheet1.contains("1711.23"), "XLSX sheet1 must include latest human_verified value");
    let mut workbook_xml = String::new();
    zip.by_name("xl/workbook.xml").unwrap().read_to_string(&mut workbook_xml).unwrap();
    assert!(workbook_xml.contains("复核与溯源台账"));
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_reconciliation_identity_magnitude_and_dividend_rules() {
    let conn = open_in_memory().unwrap();
    seed_company(&conn, "A_SH:000001", "000001", "测试股份");

    let mk = |id: &str, key: &str, label: &str, fy: i32, val: f64, unit: &str, page: i32| {
        FinancialMetric {
            id: id.into(),
            company_id: "A_SH:000001".into(),
            metric_key: key.into(),
            metric_label: label.into(),
            fiscal_year: fy,
            report_year: fy,
            accounting_standard: "CAS".into(),
            currency: "CNY".into(),
            unit_scale: unit.into(),
            value_num: Some(val),
            value_text: Some(format!("{:.2}", val)),
            source_report_id: None,
            source_page: Some(page),
            source_bbox: Some(BBox::default()),
            check_status: "auto_passed".into(),
            check_note: None,
            human_verified: false,
            updated_at: "2026-12-30T00:00:00Z".into(),
        }
    };

    // Year 2023: balanced within rounding tolerance -> auto_passed
    upsert_metric(&conn, &mk("a23", "total_assets", "资产总计", 2023, 1000.0, "亿元", 40), false).unwrap();
    upsert_metric(&conn, &mk("l23", "total_liabilities", "负债合计", 2023, 400.0, "亿元", 40), false).unwrap();
    upsert_metric(&conn, &mk("e23", "total_equity", "所有者权益合计", 2023, 599.2, "亿元", 40), false).unwrap();
    upsert_metric(&conn, &mk("rev23", "revenue", "营业收入", 2023, 500.0, "亿元", 41), false).unwrap();

    // Year 2024: severe BS mismatch + 1000x revenue unit error + excessive dividend vs negative OCF
    upsert_metric(&conn, &mk("a24", "total_assets", "资产总计", 2024, 1500.0, "亿元", 42), false).unwrap();
    upsert_metric(&conn, &mk("l24", "total_liabilities", "负债合计", 2024, 400.0, "亿元", 42), false).unwrap();
    upsert_metric(&conn, &mk("e24", "total_equity", "所有者权益合计", 2024, 600.0, "亿元", 42), false).unwrap();
    upsert_metric(&conn, &mk("rev24", "revenue", "营业收入", 2024, 550000.0, "亿元", 43), false).unwrap();
    upsert_metric(&conn, &mk("ocf24", "operating_cash_flow", "经营现金流净额", 2024, -10.0, "亿元", 44), false).unwrap();
    upsert_metric(&conn, &mk("div24", "cash_dividend_total", "现金分红总额", 2024, 50.0, "亿元", 20), false).unwrap();

    let report = run_accounting_checks_detailed(&conn, "A_SH:000001").unwrap();
    assert!(report.warning_count >= 5, "got {:?}", report);
    assert!(report.severe_failed_pages.contains(&42));
    assert!(report.severe_failed_pages.contains(&43));

    let metrics = query_metrics(&conn, "A_SH:000001", true).unwrap();
    let a23 = metrics.iter().find(|m| m.id == "a23").unwrap();
    assert_eq!(a23.check_status, "auto_passed");

    let a24 = metrics.iter().find(|m| m.id == "a24").unwrap();
    assert_eq!(a24.check_status, "warning_reconcile");
    assert!(a24.check_note.as_deref().unwrap_or("").contains("资产负债表勾稽异常"));

    let rev24 = metrics.iter().find(|m| m.id == "rev24").unwrap();
    assert_eq!(rev24.check_status, "warning_reconcile");
    assert!(rev24.check_note.as_deref().unwrap_or("").contains("跨年数量级突变"));

    let div24 = metrics.iter().find(|m| m.id == "div24").unwrap();
    assert_eq!(div24.check_status, "warning_reconcile");
    assert!(div24.check_note.as_deref().unwrap_or("").contains("分红与现金流预警"));
}

fn write_temp_two_page_pdf() -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("nbt_l3_test_{}.pdf", uuid::Uuid::new_v4()));
    let c1 = b"BT /F1 14 Tf 50 720 Td (Page 1 Balance Sheet Summary) Tj ET";
    let c2 = b"BT /F1 14 Tf 50 720 Td (Page 2 Cash Flow Statement) Tj ET";
    let pdf = format!(
        "%PDF-1.4\n\
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
2 0 obj << /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >> endobj\n\
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R /Resources << /Font << /F1 7 0 R >> >> >> endobj\n\
4 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 6 0 R /Resources << /Font << /F1 7 0 R >> >> >> endobj\n\
5 0 obj << /Length {} >> stream\n{}\nendstream endobj\n\
6 0 obj << /Length {} >> stream\n{}\nendstream endobj\n\
7 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n\
xref\n0 8\n0000000000 65535 f \ntrailer << /Size 8 /Root 1 0 R >>\nstartxref\n0\n%%EOF\n",
        c1.len(),
        std::str::from_utf8(c1).unwrap(),
        c2.len(),
        std::str::from_utf8(c2).unwrap()
    );
    std::fs::write(&path, pdf.as_bytes()).unwrap();
    path
}

#[tokio::test]
async fn test_l3_vision_fallback_and_graceful_degradation() {
    let pdf_path = write_temp_two_page_pdf();
    let (base_url, _cnt, req_bodies) = spawn_mock_server(|body, _idx| {
        if body.contains("data:image/png;base64,") {
            // L3 Vision fixes the balance sheet identity on page 1
            let fixed = serde_json::json!({
                "accounting_standard": "CAS",
                "currency": "CNY",
                "default_unit_scale": "亿元",
                "metrics": [
                    { "metric_key": "total_assets", "metric_label": "资产总计", "fiscal_year": 2024, "report_year": 2024, "value_num": 1000.0, "unit_scale": "亿元", "source_page": 1 },
                    { "metric_key": "total_liabilities", "metric_label": "负债合计", "fiscal_year": 2024, "report_year": 2024, "value_num": 400.0, "unit_scale": "亿元", "source_page": 1 },
                    { "metric_key": "total_equity", "metric_label": "所有者权益合计", "fiscal_year": 2024, "report_year": 2024, "value_num": 600.0, "unit_scale": "亿元", "source_page": 1 }
                ]
            });
            MockHttpResponse {
                status: 200,
                reason: "OK",
                body: openai_chat_json(&fixed.to_string()),
            }
        } else {
            // L2 intentionally returns mismatched balance sheet triggering severe reconciliation failure on P1
            let bad = serde_json::json!({
                "accounting_standard": "CAS",
                "currency": "CNY",
                "default_unit_scale": "亿元",
                "metrics": [
                    { "metric_key": "total_assets", "metric_label": "资产总计", "fiscal_year": 2024, "report_year": 2024, "value_num": 1500.0, "unit_scale": "亿元", "source_page": 1 },
                    { "metric_key": "total_liabilities", "metric_label": "负债合计", "fiscal_year": 2024, "report_year": 2024, "value_num": 400.0, "unit_scale": "亿元", "source_page": 1 },
                    { "metric_key": "total_equity", "metric_label": "所有者权益合计", "fiscal_year": 2024, "report_year": 2024, "value_num": 600.0, "unit_scale": "亿元", "source_page": 1 }
                ]
            });
            MockHttpResponse {
                status: 200,
                reason: "OK",
                body: openai_chat_json(&bad.to_string()),
            }
        }
    })
    .await;

    let conn = open_in_memory().unwrap();
    seed_company(&conn, "A_SH:600000", "600000", "浦发测试");
    conn.execute(
        "INSERT INTO reports (id, company_id, market, fiscal_year, title, sha256, file_path, page_count, is_revised, parse_status, created_at)
         VALUES ('rl3', 'A_SH:600000', 'A_SH', 2024, '测试2024年年度报告', 'shal3', ?1, 2, 0, 'indexed', '2026-12-30T00:00:00Z')",
        params![pdf_path.to_string_lossy().to_string()],
    )
    .unwrap();
    insert_chunk(&conn, "rl3", 1, 0, "table", "合并资产负债表 资产总计 1000.00 负债合计 400.00 所有者权益合计 600.00 流动资产合计 700.00 流动负债合计 300.00 货币资金 200.00", r#"{"x":0.05,"y":0.1,"w":0.9,"h":0.3}"#);
    insert_chunk(&conn, "rl3", 2, 1, "table", "合并现金流量表 经营活动产生的现金流量净额 300.00 投资活动产生的现金流量净额 -100.00 筹资活动产生的现金流量净额 -50.00", r#"{"x":0.05,"y":0.1,"w":0.9,"h":0.3}"#);

    let retry = RetryPolicy {
        max_attempts: 2,
        initial_backoff_ms: 10,
        max_backoff_ms: 40,
    };

    // Case A: Vision disabled -> graceful degradation, no error, clear notice
    let settings_no_vision = AppSettings {
        llm_provider: "openai_compatible".into(),
        llm_api_key: "sk-mock".into(),
        llm_base_url: base_url.clone(),
        llm_model: "mock-l2".into(),
        llm_fast_model: "mock-l2".into(),
        vision_enabled: false,
        ..AppSettings::default()
    };
    let res_a = run_report_extraction_on_conn(
        &conn,
        "rl3",
        &settings_no_vision,
        retry,
        &CircuitBreaker::new(3, Duration::from_secs(60)),
        "job-a",
        1,
        1,
        |_| {},
    )
    .await
    .unwrap();
    assert!(res_a.warning_count >= 1);
    assert!(res_a.l3_vision_pages.is_empty());
    assert!(
        res_a
            .l3_degraded_notice
            .as_deref()
            .unwrap_or("")
            .contains("未在「设置与 MCP」启用视觉模型"),
        "got {:?}",
        res_a.l3_degraded_notice
    );

    // Case B: Vision enabled -> PDFium renders P1 PNG, sends base64 image, resolves mismatch to auto_passed
    let settings_vision = AppSettings {
        llm_provider: "openai_compatible".into(),
        llm_api_key: "sk-mock".into(),
        llm_base_url: base_url,
        llm_model: "mock-l2".into(),
        llm_fast_model: "mock-l2".into(),
        vision_enabled: true,
        vision_model: "mock-vision".into(),
        ..AppSettings::default()
    };
    let res_b = run_report_extraction_on_conn(
        &conn,
        "rl3",
        &settings_vision,
        retry,
        &CircuitBreaker::new(3, Duration::from_secs(60)),
        "job-b",
        1,
        1,
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(res_b.l3_vision_pages, vec![1]);
    assert_eq!(res_b.warning_count, 0, "L3 vision fix should clear BS identity warnings");
    assert!(
        req_bodies.lock().unwrap().iter().any(|b| b.contains("data:image/png;base64,")),
        "Vision API request must contain rendered PNG base64 data URL"
    );

    let after = query_metrics(&conn, "A_SH:600000", true).unwrap();
    let assets = after.iter().find(|m| m.metric_key == "total_assets").unwrap();
    assert_eq!(assets.value_num, Some(1000.0));
    assert_eq!(assets.check_status, "auto_passed");

    let _ = std::fs::remove_file(&pdf_path);
}

#[tokio::test]
async fn test_llm_429_exponential_backoff_and_circuit_breaker() {
    // Part 1: 2x 429 then 200 succeeds with exponential backoff
    let (url_recover, cnt_recover, _) = spawn_mock_server(|_body, idx| {
        if idx < 2 {
            MockHttpResponse {
                status: 429,
                reason: "Too Many Requests",
                body: r#"{"error":"rate limited"}"#.into(),
            }
        } else {
            MockHttpResponse {
                status: 200,
                reason: "OK",
                body: openai_chat_json(r#"{"metrics":[]}"#),
            }
        }
    })
    .await;

    let ep_recover = ResolvedEndpoint {
        provider: "openai_compatible".into(),
        api_key: "sk-test".into(),
        base_url: url_recover,
        model: "m".into(),
    };
    let retry = RetryPolicy {
        max_attempts: 4,
        initial_backoff_ms: 25,
        max_backoff_ms: 200,
    };
    let breaker = CircuitBreaker::new(3, Duration::from_secs(60));
    let t0 = Instant::now();
    let ok = call_llm_json_extraction(&ep_recover, "sys", "usr", retry, &breaker).await;
    assert!(ok.is_ok(), "should recover on 3rd attempt: {:?}", ok);
    assert_eq!(cnt_recover.load(Ordering::SeqCst), 3);
    // Expected backoff: 25ms + 50ms = 75ms
    assert!(t0.elapsed() >= Duration::from_millis(60), "elapsed {:?}", t0.elapsed());
    assert!(!breaker.is_open(), "breaker should reset after success");

    // Part 2: 3x consecutive 429 opens breaker; next call is blocked locally without hitting server
    let (url_fail, cnt_fail, _) = spawn_mock_server(|_body, _idx| MockHttpResponse {
        status: 429,
        reason: "Too Many Requests",
        body: r#"{"error":"rate limited"}"#.into(),
    })
    .await;
    let ep_fail = ResolvedEndpoint {
        provider: "openai_compatible".into(),
        api_key: "sk-test".into(),
        base_url: url_fail,
        model: "m".into(),
    };
    let breaker2 = CircuitBreaker::new(3, Duration::from_secs(60));
    let err1 = call_llm_json_extraction(&ep_fail, "sys", "usr", retry, &breaker2).await;
    assert!(err1.is_err());
    assert!(breaker2.is_open());
    let hits_before = cnt_fail.load(Ordering::SeqCst);
    assert_eq!(hits_before, 3);

    let err2 = call_llm_json_extraction(&ep_fail, "sys", "usr", retry, &breaker2).await;
    assert!(err2.is_err());
    assert_eq!(
        cnt_fail.load(Ordering::SeqCst),
        hits_before,
        "open circuit breaker must block requests locally"
    );
}
