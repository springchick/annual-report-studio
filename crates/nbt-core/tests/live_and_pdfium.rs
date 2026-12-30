use nbt_core::db::open_in_memory;
use nbt_core::market::cninfo::{fetch_annual_reports, seed_popular_stocks_if_empty};
use nbt_core::market::eastmoney::{
    fetch_dividend_history, fetch_realtime_quote, fetch_valuation_history, save_dividend_history,
    save_valuation_history,
};
use nbt_core::market::valuation::build_valuation_dashboard;
use nbt_core::models::Company;
use nbt_core::pdf::pdfium::{parse_pdf_document, render_page_png};
use std::path::PathBuf;

/// Generate a tiny valid PDF with text via raw PDF bytes and verify PDFium parses text + bbox + renders PNG.
#[test]
fn test_pdfium_parse_and_render_roundtrip() {
    let pdf_path = std::env::temp_dir().join(format!("nbt_sample_{}.pdf", uuid::Uuid::new_v4()));
    let content = b"BT /F1 18 Tf 72 720 Td (Annual Report 2024 Revenue 170800) Tj ET";
    let pdf = format!(
        "%PDF-1.4\n\
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >> endobj\n\
4 0 obj << /Length {} >> stream\n{}\nendstream endobj\n\
5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n\
xref\n0 6\n0000000000 65535 f \ntrailer << /Size 6 /Root 1 0 R >>\nstartxref\n0\n%%EOF\n",
        content.len(),
        std::str::from_utf8(content).unwrap()
    );
    std::fs::write(&pdf_path, pdf.as_bytes()).unwrap();

    let parsed = parse_pdf_document(&pdf_path).expect("pdfium parse sample pdf");
    assert_eq!(parsed.page_count, 1);
    assert!(!parsed.chunks.is_empty(), "should extract text chunk");
    println!("EXTRACTED CONTENT: {:?}", parsed.chunks[0].content);
    println!("EXTRACTED BBOX: {:?}", parsed.chunks[0].bbox);
    let normalized = parsed.chunks[0].content.replace("  ", " ");
    assert!(
        normalized.contains("Annual Report 2024") && normalized.contains("170800"),
        "got: {:?}",
        parsed.chunks[0].content
    );
    assert!(parsed.chunks[0].bbox.w > 0.0 && parsed.chunks[0].bbox.h > 0.0);

    let png = render_page_png(&pdf_path, 1, 600).expect("render page to png");
    assert!(png.starts_with(&[137, 80, 78, 71]), "valid PNG header");
    let _ = std::fs::remove_file(&pdf_path);
}

#[tokio::test]
async fn test_live_market_and_cninfo_smoke() {
    let conn = open_in_memory().unwrap();
    seed_popular_stocks_if_empty(&conn).unwrap();

    let quote = fetch_realtime_quote("600519").await.expect("live quote");
    assert!(quote.price.unwrap_or(0.0) > 100.0);

    let hist = fetch_valuation_history("600519", 1).await.expect("live valuation history");
    assert!(!hist.is_empty());
    save_valuation_history(&conn, "A_SH:600519", &hist).unwrap();

    let divs = fetch_dividend_history("A_SH:600519", "600519").await.expect("live dividends");
    assert!(!divs.is_empty());
    save_dividend_history(&conn, "A_SH:600519", &divs).unwrap();

    conn.execute(
        "UPDATE companies SET latest_price = ?1, latest_pe_ttm = ?2, latest_pb_mrq = ?3, total_market_cap = ?4 WHERE id = 'A_SH:600519'",
        rusqlite::params![quote.price, quote.pe_ttm, quote.pb_mrq, quote.total_market_cap],
    ).unwrap();

    let dash = build_valuation_dashboard(&conn, "A_SH:600519", "5y", "month", false, None).unwrap();
    assert!(dash.pe_summary.percentile.is_some());
    assert!(dash.static_dividend.yield_pct.unwrap_or(0.0) > 0.5);
    assert!(!dash.ttm_dividend.formula_text.is_empty());

    let reports = fetch_annual_reports(None, "600519", Some("gssh0600519"))
        .await
        .expect("live cninfo annual reports");
    assert!(!reports.is_empty());
    assert!(reports.iter().any(|r| r.fiscal_year >= 2024));
    assert!(!reports.iter().any(|r| r.title.contains("摘要")));

    let _ = PathBuf::new();
    let _ = std::mem::size_of::<Company>();
}
