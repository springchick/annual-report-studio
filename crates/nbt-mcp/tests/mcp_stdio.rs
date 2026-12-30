use nbt_core::db::{open_database, upsert_company};
use nbt_core::market::eastmoney::{save_dividend_history, save_valuation_history};
use nbt_core::metrics::upsert_metric;
use nbt_core::models::{BBox, Company, DividendEvent, FinancialMetric, ValuationPoint};
use nbt_core::rag::fts::segment_text;
use rusqlite::params;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

#[test]
fn test_mcp_stdio_end_to_end() {
    let tmp_dir = std::env::temp_dir().join(format!("nbt_mcp_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let db_path = tmp_dir.join("app.sqlite");

    // Seed test SQLite database
    {
        let conn = open_database(&db_path).expect("open temp db");
        let comp = Company {
            id: "A_SH:600519".into(),
            market: "A_SH".into(),
            code: "600519".into(),
            name: "贵州茅台".into(),
            pinyin: "gzmt".into(),
            org_id: Some("gssh0600519".into()),
            industry: Some("白酒".into()),
            currency: "CNY".into(),
            accounting_standard: "CAS".into(),
            in_watchlist: true,
            latest_price: Some(1500.0),
            latest_pe_ttm: Some(23.5),
            latest_pb_mrq: Some(7.8),
            total_market_cap: Some(1.88e12),
            updated_at: "2026-12-30T00:00:00Z".into(),
        };
        upsert_company(&conn, &comp).unwrap();

        let vals = vec![
            ValuationPoint {
                trade_date: "2025-12-30".into(),
                close_price: Some(1480.0),
                pe_ttm: Some(22.0),
                pb_mrq: Some(7.5),
                total_market_cap: Some(1.85e12),
            },
            ValuationPoint {
                trade_date: "2026-12-30".into(),
                close_price: Some(1500.0),
                pe_ttm: Some(23.5),
                pb_mrq: Some(7.8),
                total_market_cap: Some(1.88e12),
            },
        ];
        save_valuation_history(&conn, &comp.id, &vals).unwrap();

        let divs = vec![DividendEvent {
            id: "d1".into(),
            company_id: comp.id.clone(),
            report_date: "2025-12-31".into(),
            fiscal_year: 2025,
            plan_profile: "10派280元".into(),
            pretax_bonus_per_10: Some(280.0),
            per_share_rmb: Some(28.0),
            ex_dividend_date: Some("2026-06-26".into()),
            equity_record_date: Some("2026-06-25".into()),
            plan_notice_date: Some("2026-04-17".into()),
            assign_progress: "实施分配".into(),
        }];
        save_dividend_history(&conn, &comp.id, &divs).unwrap();

        conn.execute(
            "INSERT INTO reports (id, company_id, market, fiscal_year, title, sha256, file_path, page_count, is_revised, parse_status, created_at)
             VALUES ('rep-1', 'A_SH:600519', 'A_SH', 2025, '贵州茅台2025年年度报告', 'sha-test-1', 'dummy.pdf', 180, 0, 'indexed', '2026-12-30T00:00:00Z')",
            [],
        ).unwrap();

        conn.execute(
            "INSERT INTO report_sections (id, report_id, section_code, title, level, start_page, end_page, is_core_chapter)
             VALUES ('sec-3', 'rep-1', '第三节', '第三节 管理层讨论与分析', 1, 9, 40, 1),
                    ('sec-5', 'rep-1', '第五节', '第五节 重要事项', 1, 41, 76, 0),
                    ('sec-8', 'rep-1', '第八节', '第八节 财务报告', 1, 77, 180, 0)",
            [],
        ).unwrap();

        let text = "报告期内公司实现营业收入1708亿元，现金分红比例保持高位，毛利率94%。";
        let seg = segment_text(text);
        let text_s5 = "第五节重要事项：公司承诺现金分红率不低于75%，无重大对外担保及诉讼。";
        let seg_s5 = segment_text(text_s5);
        let text_s8 = "第八节财务报告附注：应收账款账龄一年以内余额1200万元，商誉减值准备为零。";
        let seg_s8 = segment_text(text_s8);
        conn.execute(
            "INSERT INTO report_chunks (report_id, page_number, chunk_index, section_id, chunk_type, content, segmented_content, bbox_json, token_count)
             VALUES ('rep-1', 12, 0, 'sec-3', 'paragraph', ?1, ?2, '{\"x\":0.1,\"y\":0.2,\"w\":0.8,\"h\":0.1}', 16),
                    ('rep-1', 45, 0, 'sec-5', 'paragraph', ?3, ?4, '{\"x\":0.1,\"y\":0.2,\"w\":0.8,\"h\":0.1}', 18),
                    ('rep-1', 98, 0, 'sec-8', 'paragraph', ?5, ?6, '{\"x\":0.1,\"y\":0.2,\"w\":0.8,\"h\":0.1}', 18)",
            params![text, seg, text_s5, seg_s5, text_s8, seg_s8],
        ).unwrap();

        upsert_metric(
            &conn,
            &FinancialMetric {
                id: "m-rev-2025".into(),
                company_id: comp.id.clone(),
                metric_key: "revenue".into(),
                metric_label: "营业收入".into(),
                fiscal_year: 2025,
                report_year: 2025,
                accounting_standard: "CAS".into(),
                currency: "CNY".into(),
                unit_scale: "元".into(),
                value_num: Some(170800000000.0),
                value_text: Some("170800000000.00".into()),
                source_report_id: Some("rep-1".into()),
                source_page: Some(12),
                source_bbox: Some(BBox::default()),
                check_status: "ok".into(),
                check_note: None,
                human_verified: true,
                updated_at: "2026-12-30T00:00:00Z".into(),
            },
            true,
        )
        .unwrap();
    }

    let bin = env!("CARGO_BIN_EXE_nianbaotong-mcp");
    let mut child = Command::new(bin)
        .args(["--db", db_path.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn nianbaotong-mcp");

    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let mut send = |msg: Value| -> Value {
        writeln!(stdin, "{}", serde_json::to_string(&msg).unwrap()).unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        let n = stdout.read_line(&mut line).expect("read jsonrpc response");
        assert!(n > 0, "EOF from MCP server");
        serde_json::from_str(&line).expect("parse jsonrpc response")
    };

    // 1. initialize (must include strategic instructions for external agents)
    let init = send(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": { "protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": { "name": "test", "version": "1.0" } }
    }));
    assert_eq!(init["result"]["serverInfo"]["name"], "nianbaotong-mcp");
    let instr = init["result"]["instructions"].as_str().expect("instructions");
    assert!(instr.contains("narrative") && instr.contains("financial_report"));

    // 2. tools/list
    let tools = send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }));
    let tool_arr = tools["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tool_arr.len(), 8);

    // 2b. get_report_outline
    let outline = send(json!({
        "jsonrpc": "2.0", "id": 20, "method": "tools/call",
        "params": { "name": "get_report_outline", "arguments": { "code": "600519" } }
    }));
    assert_eq!(outline["result"]["isError"], false);
    let outline_text = outline["result"]["content"][0]["text"].as_str().unwrap();
    assert!(outline_text.contains("\"financial_report_start_page\": 77"));
    assert!(outline_text.contains("\"zone\": \"narrative\""));
    assert!(outline_text.contains("\"zone\": \"financial_report\""));

    // 3. list_companies
    let r1 = send(json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": { "name": "list_companies", "arguments": { "watchlist_only": true } }
    }));
    assert_eq!(r1["result"]["isError"], false);
    assert!(r1["result"]["content"][0]["text"].as_str().unwrap().contains("600519"));

    // 4. get_valuation_and_dividends
    let r2 = send(json!({
        "jsonrpc": "2.0", "id": 4, "method": "tools/call",
        "params": { "name": "get_valuation_and_dividends", "arguments": { "code": "600519", "window": "5y" } }
    }));
    assert_eq!(r2["result"]["isError"], false);
    assert!(r2["result"]["content"][0]["text"].as_str().unwrap().contains("static_dividend"));

    // 5. search_annual_reports (default scope=narrative covers Section 1-7 and skips Section 8 footnotes)
    let r3 = send(json!({
        "jsonrpc": "2.0", "id": 5, "method": "tools/call",
        "params": { "name": "search_annual_reports", "arguments": { "query": "分红率 重大对外担保", "code": "600519" } }
    }));
    assert_eq!(r3["result"]["isError"], false);
    let r3_txt = r3["result"]["content"][0]["text"].as_str().unwrap();
    assert!(r3_txt.contains("\"scope\": \"narrative\""));
    assert!(r3_txt.contains("75%"));
    assert!(!r3_txt.contains("应收账款账龄"));

    // 5b. search_annual_reports with scope=financial_report drills into Section 8 footnotes
    let r3b = send(json!({
        "jsonrpc": "2.0", "id": 51, "method": "tools/call",
        "params": { "name": "search_annual_reports", "arguments": { "query": "应收账款账龄 商誉减值", "code": "600519", "scope": "financial_report" } }
    }));
    assert_eq!(r3b["result"]["isError"], false);
    let r3b_txt = r3b["result"]["content"][0]["text"].as_str().unwrap();
    assert!(r3b_txt.contains("\"scope\": \"financial_report\""));
    assert!(r3b_txt.contains("应收账款账龄"));

    // 6. query_financial_metrics
    let r4 = send(json!({
        "jsonrpc": "2.0", "id": 6, "method": "tools/call",
        "params": { "name": "query_financial_metrics", "arguments": { "code": "600519", "restated": true } }
    }));
    assert_eq!(r4["result"]["isError"], false);
    assert!(r4["result"]["content"][0]["text"].as_str().unwrap().contains("revenue"));

    // 7. read_report_page
    let r5 = send(json!({
        "jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": { "name": "read_report_page", "arguments": { "report_id": "rep-1", "page_number": 12 } }
    }));
    assert_eq!(r5["result"]["isError"], false);
    assert!(r5["result"]["content"][0]["text"].as_str().unwrap().contains("现金分红"));

    // 8. query_matrix_runs (Phase 2 read-only MCP tool)
    let r6 = send(json!({
        "jsonrpc": "2.0", "id": 8, "method": "tools/call",
        "params": { "name": "query_matrix_runs", "arguments": { "limit": 5 } }
    }));
    assert_eq!(r6["result"]["isError"], false);
    assert!(r6["result"]["content"][0]["text"].as_str().unwrap().contains("\"runs\""));

    // 9. query_promise_audits (Phase 2 read-only MCP tool)
    let r7 = send(json!({
        "jsonrpc": "2.0", "id": 9, "method": "tools/call",
        "params": { "name": "query_promise_audits", "arguments": { "code": "600519" } }
    }));
    assert_eq!(r7["result"]["isError"], false);
    assert!(r7["result"]["content"][0]["text"].as_str().unwrap().contains("\"summary\""));

    drop(stdin);
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}
