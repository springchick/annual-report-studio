use chrono::NaiveDate;
use nbt_core::db::{
    apply_dev_env_fallback_from_map, load_app_settings, open_in_memory, parse_env_local_content,
    save_app_settings, upsert_company,
};
use nbt_core::export::finpack::{export_finpack, import_finpack};
use nbt_core::export::xlsx::export_company_xlsx;
use nbt_core::llm::{format_metrics_context_summary, resolve_playbook_search_query};
use nbt_core::market::cninfo::{
    filter_annual_report_candidates, filter_periodic_report_candidates, repair_builtin_org_ids,
    search_stocks_local,
};
use nbt_core::market::valuation::{
    compute_metric_summary, compute_static_dividend_yield, compute_ttm_dividend_yield,
};
use nbt_core::metrics::{manual_verify_metric, query_metrics, run_accounting_checks, upsert_metric};
use nbt_core::models::{AppSettings, BBox, Company, DividendEvent, FinancialMetric, ValuationLight};
use nbt_core::pdf::pdfium::{is_noise_chunk, is_noise_line, normalize_table_line_spacing};
use nbt_core::pdf::sections::detect_sections;
use nbt_core::rag::embedder::{dot_product, LocalEmbedder};
use nbt_core::rag::fts::segment_text;
use nbt_core::rag::hybrid::{hybrid_search, load_core_chapter_hits};
use rusqlite::params;

#[test]
fn test_schema_and_stock_search() {
    let conn = open_in_memory().expect("open in-memory db");
    let hits = search_stocks_local(&conn, "gzmt", 10).expect("search stocks");
    assert!(!hits.is_empty(), "should find 600519 by pinyin gzmt");
    assert_eq!(hits[0].code, "600519");

    let by_name = search_stocks_local(&conn, "茅台", 5).expect("search by name");
    assert_eq!(by_name[0].code, "600519");
}

#[test]
fn test_cninfo_filtering_and_revision_preference() {
    let raw = vec![
        ("1".to_string(), "贵州茅台2024年年度报告".to_string(), "finalpage/2025-04-03/1.PDF".to_string(), Some(1743609600000)),
        ("2".to_string(), "贵州茅台2024年年度报告摘要".to_string(), "finalpage/2025-04-03/2.PDF".to_string(), Some(1743609600000)),
        ("3".to_string(), "贵州茅台2024年年度报告（英文版）".to_string(), "finalpage/2025-04-03/3.PDF".to_string(), Some(1743609600000)),
        ("4".to_string(), "贵州茅台2024年年度报告（修订版）".to_string(), "finalpage/2025-04-10/4.PDF".to_string(), Some(1744214400000)),
        ("5".to_string(), "关于取消2023年年度报告说明会的公告".to_string(), "finalpage/2024-04-01/5.PDF".to_string(), Some(1711929600000)),
        ("6".to_string(), "贵州茅台2023年年度报告".to_string(), "finalpage/2024-04-03/6.PDF".to_string(), Some(1712102400000)),
    ];
    let filtered = filter_annual_report_candidates(raw);
    assert_eq!(filtered.len(), 2);
    assert_eq!(filtered[0].fiscal_year, 2024);
    assert_eq!(filtered[0].announcement_id, "4");
    assert!(filtered[0].is_revised);
    assert_eq!(filtered[1].fiscal_year, 2023);
    assert_eq!(filtered[1].announcement_id, "6");

    // Zijin Mining real CNINFO titles: 2024 official typo "2024年年报报告" + H-share filing noise
    let zijin_raw = vec![
        ("10".to_string(), "紫金矿业集团股份有限公司2025年年度报告".to_string(), "finalpage/2026-03-21/10.PDF".to_string(), Some(1774051200000)),
        ("11".to_string(), "紫金矿业集团股份有限公司2024年年报报告".to_string(), "finalpage/2025-03-22/11.PDF".to_string(), Some(1742601600000)),
        ("12".to_string(), "紫金矿业H股市场公告-2021年年度报告".to_string(), "finalpage/2022-04-26/12.PDF".to_string(), Some(1650931200000)),
    ];
    let zijin = filter_annual_report_candidates(zijin_raw);
    assert_eq!(zijin.len(), 2);
    assert_eq!(zijin[0].fiscal_year, 2025);
    assert_eq!(zijin[1].fiscal_year, 2024);
    assert_eq!(zijin[1].announcement_id, "11");

    // Stale guessed orgId should be repaired automatically by repair_builtin_org_ids
    let conn = open_in_memory().expect("open in-memory db");
    let _ = search_stocks_local(&conn, "zjky", 5).expect("seed");
    conn.execute(
        "UPDATE companies SET org_id = 'gssh0601899' WHERE code = '601899'",
        [],
    )
    .unwrap();
    let fixed = repair_builtin_org_ids(&conn).unwrap();
    assert!(fixed >= 1);
    let repaired_org: String = conn
        .query_row("SELECT org_id FROM companies WHERE code = '601899'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(repaired_org, "9900004143");
}

#[test]
fn test_valuation_percentile_and_dividend_yield_breakdown() {
    let vals: Vec<f64> = (1..=100).map(|x| x as f64).collect();
    let low = compute_metric_summary(&vals, Some(8.0));
    assert_eq!(low.light, ValuationLight::ExtremeUndervalued);
    let mid = compute_metric_summary(&vals, Some(50.0));
    assert_eq!(mid.light, ValuationLight::Fair);
    let high = compute_metric_summary(&vals, Some(95.0));
    assert_eq!(high.light, ValuationLight::ExtremeOvervalued);

    let events = vec![
        DividendEvent {
            id: "d1".into(),
            company_id: "A_SH:600519".into(),
            report_date: "2025-12-31".into(),
            fiscal_year: 2025,
            plan_profile: "10派280元".into(),
            pretax_bonus_per_10: Some(280.0),
            per_share_rmb: Some(28.0),
            ex_dividend_date: Some("2026-06-26".into()),
            equity_record_date: Some("2026-06-25".into()),
            plan_notice_date: Some("2026-04-17".into()),
            assign_progress: "实施分配".into(),
        },
        DividendEvent {
            id: "d2".into(),
            company_id: "A_SH:600519".into(),
            report_date: "2025-09-30".into(),
            fiscal_year: 2025,
            plan_profile: "10派240元".into(),
            pretax_bonus_per_10: Some(240.0),
            per_share_rmb: Some(24.0),
            ex_dividend_date: Some("2025-12-19".into()),
            equity_record_date: Some("2025-12-18".into()),
            plan_notice_date: Some("2025-11-06".into()),
            assign_progress: "实施分配".into(),
        },
        DividendEvent {
            id: "d3".into(),
            company_id: "A_SH:600519".into(),
            report_date: "2026-09-30".into(),
            fiscal_year: 2026,
            plan_profile: "10派256元".into(),
            pretax_bonus_per_10: Some(256.0),
            per_share_rmb: Some(25.6),
            ex_dividend_date: Some("2026-12-18".into()),
            equity_record_date: Some("2026-12-17".into()),
            plan_notice_date: Some("2026-11-28".into()),
            assign_progress: "实施分配".into(),
        },
    ];

    let static_b = compute_static_dividend_yield(&events, Some(1500.0));
    assert_eq!(static_b.fiscal_year, Some(2025));
    assert!((static_b.numerator_dps - 52.0).abs() < 1e-6);
    assert!((static_b.yield_pct.unwrap() - (52.0 / 1500.0 * 100.0)).abs() < 1e-4);

    let as_of = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
    let ttm_b = compute_ttm_dividend_yield(&events, Some(1500.0), as_of);
    // d2 (2025-12-19) is > 365 days ago, so only d1 (28.0) + d3 (25.6) = 53.6
    assert_eq!(ttm_b.included_events.len(), 2);
    assert!((ttm_b.numerator_dps - 53.6).abs() < 1e-6);
    assert!(ttm_b.formula_text.contains("53.6000"));
}

#[test]
fn test_section_detection_skips_toc() {
    let pages = vec![
        (
            2,
            vec![
                "目录".to_string(),
                "第一节 重要提示 ........ 3".to_string(),
                "第二节 公司简介和主要财务指标 ........ 6".to_string(),
                "第三节 管理层讨论与分析 ........ 12".to_string(),
            ],
        ),
        (6, vec!["第二节 公司简介和主要财务指标".to_string(), "一、公司信息".to_string()]),
        (12, vec!["第三节 管理层讨论与分析".to_string(), "一、经营情况讨论".to_string()]),
        (45, vec!["第四节 公司治理".to_string()]),
    ];
    let secs = detect_sections(&pages, 120);
    assert_eq!(secs.len(), 3);
    assert_eq!(secs[0].start_page, 6);
    assert_eq!(secs[0].end_page, 11);
    assert!(secs[0].is_core_chapter);
    assert_eq!(secs[1].start_page, 12);
    assert_eq!(secs[1].end_page, 44);
    assert!(secs[1].is_core_chapter);
    assert!(!secs[2].is_core_chapter);
}

#[test]
fn test_metrics_restatement_checks_and_human_lock() {
    let conn = open_in_memory().unwrap();
    let comp = Company {
        id: "A_SH:600519".into(),
        market: "A_SH".into(),
        code: "600519".into(),
        name: "贵州茅台".into(),
        pinyin: "gzmt".into(),
        org_id: Some("gssh0600519".into()),
        industry: None,
        currency: "CNY".into(),
        accounting_standard: "CAS".into(),
        in_watchlist: true,
        latest_price: Some(1500.0),
        latest_pe_ttm: Some(22.0),
        latest_pb_mrq: Some(7.5),
        total_market_cap: None,
        updated_at: "2026-12-30T00:00:00Z".into(),
    };
    upsert_company(&conn, &comp).unwrap();

    let mk = |id: &str, key: &str, label: &str, fy: i32, ry: i32, val: f64| FinancialMetric {
        id: id.into(),
        company_id: comp.id.clone(),
        metric_key: key.into(),
        metric_label: label.into(),
        fiscal_year: fy,
        report_year: ry,
        accounting_standard: "CAS".into(),
        currency: "CNY".into(),
        unit_scale: "元".into(),
        value_num: Some(val),
        value_text: Some(format!("{:.2}", val)),
        source_report_id: None,
        source_page: Some(8),
        source_bbox: Some(BBox::default()),
        check_status: "ok".into(),
        check_note: None,
        human_verified: false,
        updated_at: "2026-12-30T00:00:00Z".into(),
    };

    upsert_metric(&conn, &mk("m1", "revenue", "营业收入", 2023, 2023, 1470.0), false).unwrap();
    upsert_metric(&conn, &mk("m2", "revenue", "营业收入", 2023, 2024, 1505.0), false).unwrap();

    let restated = query_metrics(&conn, &comp.id, true).unwrap();
    assert_eq!(restated[0].value_num, Some(1505.0));
    let as_rep = query_metrics(&conn, &comp.id, false).unwrap();
    assert_eq!(as_rep[0].value_num, Some(1470.0));

    // Lock human_verified and ensure automated re-upsert cannot overwrite
    manual_verify_metric(&conn, "m2", 1508.88, None, true, Some("人工核对原表")).unwrap();
    let overwritten = upsert_metric(&conn, &mk("m2", "revenue", "营业收入", 2023, 2024, 9999.0), false).unwrap();
    assert!(!overwritten);
    let after = query_metrics(&conn, &comp.id, true).unwrap();
    assert_eq!(after[0].value_num, Some(1508.88));
    assert!(after[0].human_verified);

    // Balance sheet mismatch triggers warning
    upsert_metric(&conn, &mk("a1", "total_assets", "总资产", 2024, 2024, 3000.0), false).unwrap();
    upsert_metric(&conn, &mk("l1", "total_liabilities", "总负债", 2024, 2024, 500.0), false).unwrap();
    upsert_metric(&conn, &mk("e1", "total_equity", "净资产", 2024, 2024, 2000.0), false).unwrap();
    let flagged = run_accounting_checks(&conn, &comp.id).unwrap();
    assert!(flagged >= 1);

    // Verify XLSX export and finpack roundtrip
    let tmp = std::env::temp_dir().join(format!("nbt_test_{}", uuid::Uuid::new_v4()));
    let xlsx_path = tmp.join("model.xlsx");
    export_company_xlsx(&conn, &comp.id, true, &xlsx_path).unwrap();
    assert!(std::fs::metadata(&xlsx_path).unwrap().len() > 2000);

    let fp_path = tmp.join("maotai.finpack");
    let exported = export_finpack(&conn, &comp.id, &fp_path).unwrap();
    assert_eq!(exported.company_code, "600519");

    let conn2 = open_in_memory().unwrap();
    let imported = import_finpack(&conn2, &fp_path, &tmp.join("pdfs")).unwrap();
    assert_eq!(imported.metric_count, exported.metric_count);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_fts5_and_local_onnx_hybrid_search() {
    let conn = open_in_memory().unwrap();
    let comp = Company {
        id: "A_SH:600519".into(),
        market: "A_SH".into(),
        code: "600519".into(),
        name: "贵州茅台".into(),
        pinyin: "gzmt".into(),
        org_id: None,
        industry: None,
        currency: "CNY".into(),
        accounting_standard: "CAS".into(),
        in_watchlist: true,
        latest_price: None,
        latest_pe_ttm: None,
        latest_pb_mrq: None,
        total_market_cap: None,
        updated_at: "2026-12-30T00:00:00Z".into(),
    };
    upsert_company(&conn, &comp).unwrap();
    conn.execute(
        "INSERT INTO reports (id, company_id, market, fiscal_year, title, sha256, file_path, page_count, is_revised, parse_status, created_at)
         VALUES ('r1', 'A_SH:600519', 'A_SH', 2024, '贵州茅台2024年年度报告', 'sha1', 'dummy.pdf', 100, 0, 'indexed', '2026-12-30T00:00:00Z')",
        [],
    ).unwrap();

    let samples = [
        "报告期内公司实现营业收入1708亿元，茅台酒毛利率保持在94%以上，直销渠道收入占比稳步提升。",
        "公司董事会建议每10股派发现金红利276.73元（含税），现金分红率持续维持高位。",
        "商誉减值准备余额为零，不存在重大未决诉讼或对外担保事项。",
    ];

    let embedder = LocalEmbedder::load_default().expect("load downloaded multilingual-e5-small ONNX");
    let vecs = embedder
        .embed_passages(&samples.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        .expect("embed passages");
    assert_eq!(vecs[0].len(), 384);

    // Check semantic similarity: dividend query should align closer to sample 1 than sample 2
    let q_div = embedder.embed_query("高股息股东回报派息方案").expect("embed query");
    let sim_div = dot_product(&q_div, &vecs[1]);
    let sim_other = dot_product(&q_div, &vecs[2]);
    assert!(
        sim_div > sim_other,
        "expected dividend similarity ({}) > goodwill ({})",
        sim_div,
        sim_other
    );

    for (i, text) in samples.iter().enumerate() {
        let seg = segment_text(text);
        conn.execute(
            "INSERT INTO report_chunks (report_id, page_number, chunk_index, section_id, chunk_type, content, segmented_content, bbox_json, token_count)
             VALUES ('r1', ?1, ?2, NULL, 'paragraph', ?3, ?4, '{\"x\":0.1,\"y\":0.2,\"w\":0.8,\"h\":0.1}', 20)",
            params![(i as i32) + 10, i as i32, *text, seg],
        ).unwrap();
        let cid = conn.last_insert_rowid();
        let blob = nbt_core::rag::embedder::encode_vec_f32(&vecs[i]);
        conn.execute(
            "INSERT INTO chunk_embeddings (chunk_id, model_id, dim, vector) VALUES (?1, 'e5', 384, ?2)",
            params![cid, blob],
        ).unwrap();
    }

    let hits = hybrid_search(&conn, Some(&embedder), "分红 股息 派现", Some(&comp.id), None, false, 3)
        .expect("hybrid search");
    assert!(!hits.is_empty());
    assert_eq!(hits[0].page_number, 11);
}

#[test]
fn test_pdfium_native_binding_available() {
    let status = nbt_core::check_native_status();
    assert!(status.pdfium_available, "pdfium.dll should exist: {:?}", status);
    assert!(status.available, "ONNX model should exist: {:?}", status);
    let _pdfium = nbt_core::pdf::pdfium::bind_pdfium().expect("bind pdfium.dll");
}

#[test]
fn test_cninfo_multi_period_filtering() {
    let raw = vec![
        ("10".into(), "招商银行2025年年度报告".into(), "finalpage/2026-03-26/10.PDF".into(), Some(1774483200000)),
        ("11".into(), "招商银行2025年年度报告（修订版）".into(), "finalpage/2026-04-02/11.PDF".into(), Some(1775088000000)),
        ("12".into(), "招商银行2025年年度报告摘要".into(), "finalpage/2026-03-26/12.PDF".into(), Some(1774483200000)),
        ("13".into(), "招商银行2025年年度报告（英文版）".into(), "finalpage/2026-03-26/13.PDF".into(), Some(1774483200000)),
        ("14".into(), "招商银行2025年半年度报告".into(), "finalpage/2025-08-29/14.PDF".into(), Some(1756425600000)),
        ("15".into(), "招商银行2025年半年度报告摘要".into(), "finalpage/2025-08-29/15.PDF".into(), Some(1756425600000)),
        ("16".into(), "招商银行2025年第一季度报告".into(), "finalpage/2025-04-29/16.PDF".into(), Some(1745884800000)),
        ("17".into(), "招商银行2025年第三季度报告".into(), "finalpage/2025-10-30/17.PDF".into(), Some(1761782400000)),
        ("18".into(), "招商银行2025年可持续发展报告（ESG）".into(), "finalpage/2026-03-26/18.PDF".into(), Some(1774483200000)),
    ];
    let all = filter_periodic_report_candidates(raw, &["annual", "semi_annual", "q1", "q3"]);
    assert_eq!(all.len(), 4);
    assert_eq!(all[0].report_type, "annual");
    assert_eq!(all[0].announcement_id, "11");
    assert!(all[0].is_revised);
    assert_eq!(all[1].report_type, "q3");
    assert_eq!(all[2].report_type, "semi_annual");
    assert_eq!(all[3].report_type, "q1");
}

#[test]
fn test_cmb_style_section_detection_and_no_false_core_fallback() {
    // CMB-style TOC without dot leaders + dual-line headings "第一章" / "第二章" / "第三章"
    let cmb_pages = vec![
        (
            2,
            vec![
                "目 录".to_string(),
                "第一章 释义 4".to_string(),
                "第二章 会计数据和财务指标摘要 8".to_string(),
                "第三章 董事会报告 18".to_string(),
                "第四章 公司治理 92".to_string(),
            ],
        ),
        (
            8,
            vec![
                "第二章".to_string(),
                "会计数据和财务指标摘要".to_string(),
                "营业收入 3374.88 亿元".to_string(),
            ],
        ),
        (
            18,
            vec![
                "第三章 董事会报告".to_string(),
                "一、总体经营情况分析".to_string(),
            ],
        ),
        (92, vec!["第四章 公司治理".to_string()]),
    ];
    let secs = detect_sections(&cmb_pages, 350);
    assert_eq!(secs.len(), 3);
    assert_eq!(secs[0].section_code, "第二章");
    assert_eq!(secs[0].start_page, 8);
    assert!(secs[0].is_core_chapter);
    assert_eq!(secs[1].section_code, "第三章");
    assert_eq!(secs[1].start_page, 18);
    assert!(secs[1].is_core_chapter);
    assert_eq!(secs[2].section_code, "第四章");
    assert!(!secs[2].is_core_chapter);

    // Chinese numeral headings 一、/二、/三、
    let num_pages = vec![
        (3, vec!["一、重要提示".to_string()]),
        (7, vec!["二、主要财务指标和会计数据".to_string()]),
        (15, vec!["三、管理层讨论与分析".to_string()]),
    ];
    let num_secs = detect_sections(&num_pages, 180);
    assert_eq!(num_secs.len(), 3);
    assert!(!num_secs[0].is_core_chapter);
    assert!(num_secs[1].is_core_chapter);
    assert!(num_secs[2].is_core_chapter);

    // Unrecognized 350-page report MUST NOT be marked as core chapter
    let unknown_pages = vec![(1, vec!["封面标题".to_string()]), (2, vec!["普通正文内容".to_string()])];
    let unknown_secs = detect_sections(&unknown_pages, 350);
    assert_eq!(unknown_secs.len(), 1);
    assert!(!unknown_secs[0].is_core_chapter);
}

#[test]
fn test_playbook_query_and_core_chapter_loading_with_metrics() {
    // Must NEVER search using the playbook title
    let sq = resolve_playbook_search_query(
        "前三章年报全景点评",
        Some("first_three_chapters"),
        Some("前三章年报全景点评"),
    );
    assert!(!sq.contains("全景点评"));
    assert!(sq.contains("营业收入"));

    let custom_sq = resolve_playbook_search_query("净息差变化趋势如何", Some("first_three_chapters"), Some("前三章年报全景点评"));
    assert_eq!(custom_sq, "净息差变化趋势如何");

    // Verify page-ordered loading of Chapter 2 + Chapter 3 and metrics markdown formatting
    let conn = open_in_memory().unwrap();
    let comp = Company {
        id: "A_SH:600036".into(),
        market: "A_SH".into(),
        code: "600036".into(),
        name: "招商银行".into(),
        pinyin: "zsyh".into(),
        org_id: Some("gssh0600036".into()),
        industry: Some("银行".into()),
        currency: "CNY".into(),
        accounting_standard: "CAS".into(),
        in_watchlist: true,
        latest_price: Some(40.0),
        latest_pe_ttm: Some(6.8),
        latest_pb_mrq: Some(0.95),
        total_market_cap: None,
        updated_at: "2026-12-30T00:00:00Z".into(),
    };
    upsert_company(&conn, &comp).unwrap();
    conn.execute(
        "INSERT INTO reports (id, company_id, market, fiscal_year, report_type, title, sha256, file_path, page_count, is_revised, parse_status, created_at)
         VALUES ('r-cmb', 'A_SH:600036', 'A_SH', 2025, 'annual', '招商银行2025年年度报告', 'sha-cmb', 'cmb.pdf', 350, 0, 'parsed', '2026-12-30T00:00:00Z')",
        [],
    ).unwrap();
    conn.execute(
        "INSERT INTO report_sections (id, report_id, section_code, title, level, start_page, end_page, is_core_chapter)
         VALUES ('s2', 'r-cmb', '第二章', '第二章 会计数据和财务指标摘要', 1, 8, 17, 1)",
        [],
    ).unwrap();
    conn.execute(
        "INSERT INTO report_sections (id, report_id, section_code, title, level, start_page, end_page, is_core_chapter)
         VALUES ('s3', 'r-cmb', '第三章', '第三章 董事会报告', 1, 18, 90, 1)",
        [],
    ).unwrap();
    conn.execute(
        "INSERT INTO report_sections (id, report_id, section_code, title, level, start_page, end_page, is_core_chapter)
         VALUES ('s4', 'r-cmb', '第四章', '第四章 公司治理', 1, 91, 200, 0)",
        [],
    ).unwrap();

    for (page, sec, text) in [
        (9, "s2", "第二章核心财务数据：2025年实现营业收入3374.88亿元，归母净利润1483.91亿元。"),
        (22, "s3", "第三章管理层讨论：零售金融业务保持优势，财富管理手续费收入企稳回升。"),
        (110, "s4", "第四章公司治理内容不应出现在前三章全景点评直读上下文中。"),
    ] {
        conn.execute(
            "INSERT INTO report_chunks (report_id, page_number, chunk_index, section_id, chunk_type, content, segmented_content, bbox_json, token_count)
             VALUES ('r-cmb', ?1, 0, ?2, 'paragraph', ?3, ?3, '{\"x\":0.1,\"y\":0.2,\"w\":0.8,\"h\":0.1}', 20)",
            params![page, sec, text],
        ).unwrap();
    }

    let core_hits = load_core_chapter_hits(&conn, Some(&comp.id), Some("r-cmb"), 48_000).unwrap();
    assert_eq!(core_hits.len(), 2);
    assert_eq!(core_hits[0].page_number, 9);
    assert_eq!(core_hits[1].page_number, 22);

    let met = FinancialMetric {
        id: "m-cmb-rev".into(),
        company_id: comp.id.clone(),
        metric_key: "revenue".into(),
        metric_label: "营业收入".into(),
        fiscal_year: 2025,
        report_year: 2025,
        accounting_standard: "CAS".into(),
        currency: "CNY".into(),
        unit_scale: "亿元".into(),
        value_num: Some(3374.88),
        value_text: Some("3374.88".into()),
        source_report_id: Some("r-cmb".into()),
        source_page: Some(9),
        source_bbox: Some(BBox::default()),
        check_status: "human_verified".into(),
        check_note: Some("人工核对".into()),
        human_verified: true,
        updated_at: "2026-12-30T00:00:00Z".into(),
    };
    let md = format_metrics_context_summary(&[met]).expect("metrics markdown");
    assert!(md.contains("营业收入"));
    assert!(md.contains("3374.88"));
    assert!(md.contains("已人工锁定"));
    assert!(md.contains("P9"));
}

#[test]
fn test_l1_noise_filtering_and_table_unit_antigluing() {
    assert!(is_noise_line(".............................."));
    assert!(is_noise_line("- 42 -"));
    assert!(is_noise_line("第 12 页 / 共 350 页"));
    assert!(is_noise_chunk("................................. 12"));
    assert!(is_noise_chunk("…… …… …… …… …… …… …… ……"));
    assert!(is_noise_chunk("—— 2025 ——"));
    assert!(!is_noise_chunk("营业收入 3374.88 亿元，归属于母公司股东净利润 1483.91 亿元。"));

    let normalized_unit = normalize_table_line_spacing("单位：亿元11789624");
    assert!(
        normalized_unit.contains("亿元  11789624"),
        "expected split between unit and number, got: {}",
        normalized_unit
    );

    let normalized_num_unit = normalize_table_line_spacing("营业收入11789624亿元");
    assert!(
        normalized_num_unit.contains("11789624 亿元"),
        "expected space between number and unit, got: {}",
        normalized_num_unit
    );

    let normalized_dec = normalize_table_line_spacing("123.45678.90");
    assert!(
        normalized_dec.contains("123.45  678.90"),
        "expected split between glued decimals, got: {}",
        normalized_dec
    );
}

#[test]
fn test_dev_env_local_parser_and_deepseek_flash_defaults() {
    let conn = open_in_memory().unwrap();
    let defaults = AppSettings::default();
    assert_eq!(defaults.llm_model, "deepseek-flash");
    assert_eq!(defaults.llm_fast_model, "deepseek-flash");

    // Migrate retired deepseek-chat stored in DB to deepseek-flash
    let mut old = AppSettings::default();
    old.llm_provider = "deepseek".into();
    old.llm_model = "deepseek-chat".into();
    old.llm_fast_model = "deepseek-chat".into();
    save_app_settings(&conn, &old).unwrap();
    let loaded = load_app_settings(&conn).unwrap();
    assert_eq!(loaded.llm_model, "deepseek-flash");
    assert_eq!(loaded.llm_fast_model, "deepseek-flash");

    // Parse .env.local content and apply fallback only when DB key is empty
    let env_vars = parse_env_local_content(
        "# comment\nexport DEEPSEEK_API_KEY=\"sk-dev-test-123\"\nDEEPSEEK_BASE_URL='https://api.deepseek.com/v1'\n",
    );
    assert_eq!(
        env_vars.get("DEEPSEEK_API_KEY").map(String::as_str),
        Some("sk-dev-test-123")
    );

    let mut empty_cfg = AppSettings::default();
    let applied = apply_dev_env_fallback_from_map(&mut empty_cfg, &env_vars);
    assert!(applied.is_some());
    assert_eq!(empty_cfg.llm_provider, "deepseek");
    assert_eq!(empty_cfg.llm_model, "deepseek-flash");
    assert!(empty_cfg.dev_env_fallback_active);

    // Must NOT override user-provided DB key
    let mut explicit_cfg = AppSettings::default();
    explicit_cfg.llm_provider = "gemini_api_key".into();
    explicit_cfg.llm_api_key = "AIza-user-key".into();
    let not_applied = apply_dev_env_fallback_from_map(&mut explicit_cfg, &env_vars);
    assert!(not_applied.is_none());
    assert_eq!(explicit_cfg.llm_api_key, "AIza-user-key");
}

#[test]
fn test_length_bucketed_embedder_and_stage2_core_first() {
    let emb = match LocalEmbedder::load_default() {
        Ok(e) => e,
        Err(_) => return,
    };

    // Mixed-length inputs: short, very long, medium — length-bucketing must preserve original index ordering
    let short_txt = "招商银行现金分红比例 35%".to_string();
    let long_txt = "2025年度公司实现营业收入3375.32亿元，归属于本行股东的净利润1501.81亿元，计息负债成本率显著下降，客户存款稳步增长，资产质量保持稳健，不良贷款率处于行业低位，拨备覆盖率维持高位，资本充足率充足，零售金融与财富管理业务持续巩固护城河。".repeat(3);
    let mid_txt = "长江电力乌东德白鹤滩溪洛渡向家坝梯级电站联合调度发电量增长".to_string();
    let batch = vec![short_txt.clone(), long_txt.clone(), mid_txt.clone()];

    let start = std::time::Instant::now();
    let mut progress_calls = Vec::new();
    let vecs = emb
        .embed_passages_with_progress(&batch, |done, total| progress_calls.push((done, total)))
        .expect("bucketed embedding should succeed");
    let elapsed_ms = start.elapsed().as_millis();
    println!(
        "[embedder] provider={} | 3 mixed passages elapsed={}ms",
        emb.execution_provider, elapsed_ms
    );

    assert_eq!(vecs.len(), 3);
    assert_eq!(progress_calls.last().copied(), Some((3, 3)));
    let q_div = emb.embed_query("招商银行现金分红").unwrap();
    let q_hydro = emb.embed_query("长江电力水电梯级发电量").unwrap();
    // Index 0 must match dividend query better than index 2; index 2 must match hydro query better than index 0
    assert!(
        nbt_core::rag::embedder::dot_product(&q_div, &vecs[0])
            > nbt_core::rag::embedder::dot_product(&q_div, &vecs[2])
    );
    assert!(
        nbt_core::rag::embedder::dot_product(&q_hydro, &vecs[2])
            > nbt_core::rag::embedder::dot_product(&q_hydro, &vecs[0])
    );

    // Verify Stage-2 embed_report_chunks transitions parse_status parsed -> indexed and embeds all chunks
    let conn = open_in_memory().unwrap();
    let now = chrono::Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO companies (id, market, code, name, pinyin, currency, accounting_standard, in_watchlist, updated_at)
         VALUES ('A_SH:600036', 'A_SH', '600036', '招商银行', 'zsyh', 'CNY', 'CAS', 1, ?1)",
        rusqlite::params![now],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO reports (id, company_id, market, fiscal_year, report_type, title, sha256, file_path, page_count, is_revised, parse_status, created_at)
         VALUES ('rep-stage2-test', 'A_SH:600036', 'A_SH', 2025, 'annual', '测试年报', 'deadbeef', 'dummy.pdf', 10, 0, 'parsed', ?1)",
        rusqlite::params![now],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO report_sections (id, report_id, section_code, title, level, start_page, end_page, is_core_chapter)
         VALUES ('sec-core', 'rep-stage2-test', '第三章', '管理层讨论与分析', 1, 2, 5, 1),
                ('sec-note', 'rep-stage2-test', '第十章', '财务附注', 1, 6, 10, 0)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO report_chunks (report_id, page_number, chunk_index, section_id, chunk_type, content, segmented_content, bbox_json, token_count)
         VALUES ('rep-stage2-test', 8, 0, 'sec-note', 'text', ?1, ?1, '{\"x\":0,\"y\":0,\"w\":1,\"h\":0.1}', 10),
                ('rep-stage2-test', 3, 0, 'sec-core', 'text', ?2, ?2, '{\"x\":0,\"y\":0,\"w\":1,\"h\":0.1}', 10)",
        rusqlite::params![mid_txt, short_txt],
    )
    .unwrap();

    let embedded = nbt_core::rag::hybrid::embed_report_chunks(&conn, &emb, "rep-stage2-test", |_, _| {})
        .expect("stage2 embed_report_chunks should succeed");
    assert_eq!(embedded, 2);
    let status: String = conn
        .query_row(
            "SELECT parse_status FROM reports WHERE id = 'rep-stage2-test'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(status, "indexed");

    // Re-running embed_report_chunks is idempotent (0 remaining pending chunks)
    let embedded_again =
        nbt_core::rag::hybrid::embed_report_chunks(&conn, &emb, "rep-stage2-test", |_, _| {})
            .unwrap();
    assert_eq!(embedded_again, 0);
}
