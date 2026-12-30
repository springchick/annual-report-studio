use crate::db::get_company_by_id;
use crate::market::valuation::load_dividend_events;
use crate::metrics::query_metrics;
use anyhow::{anyhow, Context, Result};
use rusqlite::Connection;
use rust_xlsxwriter::{Format, FormatAlign, FormatBorder, Workbook};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

fn col_letter(idx: u16) -> String {
    let mut n = idx as u32;
    let mut out = String::new();
    loop {
        let rem = n % 26;
        out.insert(0, (b'A' + rem as u8) as char);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    out
}

/// Exports a multi-year financial model workbook `.xlsx` containing real Excel formulas
/// (YoY growth, net profit margin, balance sheet check, and dividend totals).
pub fn export_company_xlsx(
    conn: &Connection,
    company_id: &str,
    restated: bool,
    out_path: &Path,
) -> Result<String> {
    let company = get_company_by_id(conn, company_id)?
        .ok_or_else(|| anyhow!("公司不存在: {}", company_id))?;
    let metrics = query_metrics(conn, company_id, restated)?;
    let dividends = load_dividend_events(conn, company_id)?;

    let mut years_set = BTreeSet::new();
    let mut grid: BTreeMap<String, (String, String, BTreeMap<i32, f64>)> = BTreeMap::new();
    for m in &metrics {
        years_set.insert(m.fiscal_year);
        if let Some(val) = m.value_num {
            let entry = grid
                .entry(m.metric_key.clone())
                .or_insert_with(|| (m.metric_label.clone(), m.unit_scale.clone(), BTreeMap::new()));
            entry.2.insert(m.fiscal_year, val);
        }
    }
    let years: Vec<i32> = years_set.into_iter().collect();

    let mut wb = Workbook::new();
    let header_fmt = Format::new()
        .set_bold()
        .set_align(FormatAlign::Center)
        .set_background_color("#18181B")
        .set_font_color("#FFFFFF")
        .set_border(FormatBorder::Thin);
    let label_fmt = Format::new()
        .set_bold()
        .set_border(FormatBorder::Thin);
    let num_fmt = Format::new()
        .set_num_format("#,##0.00")
        .set_border(FormatBorder::Thin);
    let pct_fmt = Format::new()
        .set_num_format("0.00%")
        .set_border(FormatBorder::Thin);
    let formula_fmt = Format::new()
        .set_num_format("0.00%")
        .set_background_color("#ECFDF5")
        .set_border(FormatBorder::Thin);
    let text_fmt = Format::new().set_border(FormatBorder::Thin);

    // Sheet 1: 核心财务指标
    let ws = wb.add_worksheet();
    ws.set_name("核心财务指标")?;
    ws.write_with_format(0, 0, format!("{} ({}) 核心财务指标底稿", company.name, company.code), &label_fmt)?;
    ws.write_with_format(0, 1, if restated { "口径: 最新重述" } else { "口径: 当年初报" }, &text_fmt)?;

    ws.write_with_format(2, 0, "指标名称", &header_fmt)?;
    ws.write_with_format(2, 1, "单位", &header_fmt)?;
    for (i, fy) in years.iter().enumerate() {
        ws.write_with_format(2, (i + 2) as u16, format!("{}年", fy), &header_fmt)?;
    }

    let ordered_keys = [
        "revenue",
        "operating_cost",
        "gross_profit",
        "gross_margin",
        "operating_profit",
        "net_income_parent",
        "net_income_deducted",
        "net_income",
        "operating_cash_flow",
        "investing_cash_flow",
        "financing_cash_flow",
        "capex",
        "free_cash_flow",
        "total_assets",
        "current_assets",
        "cash_and_equivalents",
        "total_liabilities",
        "current_liabilities",
        "total_equity",
        "equity_parent",
        "cash_dividend_total",
        "dividend_per_share",
        "dividend_payout_ratio",
        "eps_basic",
        "eps_diluted",
        "roe",
    ];
    let mut row_idx = 3u32;
    let mut key_to_excel_row: BTreeMap<String, u32> = BTreeMap::new();
    let mut written_keys: BTreeSet<String> = BTreeSet::new();

    for key in ordered_keys {
        if let Some((label, unit, vals)) = grid.get(key) {
            ws.write_with_format(row_idx, 0, label, &label_fmt)?;
            ws.write_with_format(row_idx, 1, unit, &text_fmt)?;
            for (i, fy) in years.iter().enumerate() {
                if let Some(&v) = vals.get(fy) {
                    ws.write_number_with_format(row_idx, (i + 2) as u16, v, &num_fmt)?;
                } else {
                    ws.write_blank(row_idx, (i + 2) as u16, &num_fmt)?;
                }
            }
            key_to_excel_row.insert(key.to_string(), row_idx + 1); // 1-based Excel row
            written_keys.insert(key.to_string());
            row_idx += 1;
        }
    }

    // Append any additional industry/custom metrics extracted by L2/L3
    for (key, (label, unit, vals)) in &grid {
        if written_keys.contains(key) {
            continue;
        }
        ws.write_with_format(row_idx, 0, label, &label_fmt)?;
        ws.write_with_format(row_idx, 1, unit, &text_fmt)?;
        for (i, fy) in years.iter().enumerate() {
            if let Some(&v) = vals.get(fy) {
                ws.write_number_with_format(row_idx, (i + 2) as u16, v, &num_fmt)?;
            } else {
                ws.write_blank(row_idx, (i + 2) as u16, &num_fmt)?;
            }
        }
        row_idx += 1;
    }

    // Extra dynamic formula rows
    if let Some(&rev_row) = key_to_excel_row.get("revenue") {
        row_idx += 1;
        ws.write_with_format(row_idx, 0, "【公式】营业收入同比增速", &label_fmt)?;
        ws.write_with_format(row_idx, 1, "%", &text_fmt)?;
        for i in 1..years.len() {
            let prev_col = col_letter((i + 1) as u16);
            let curr_col = col_letter((i + 2) as u16);
            let formula = format!(
                "=IFERROR(({}{} - {}{})/ABS({}{}), 0)",
                curr_col, rev_row, prev_col, rev_row, prev_col, rev_row
            );
            ws.write_formula_with_format(row_idx, (i + 2) as u16, formula.as_str(), &formula_fmt)?;
        }
        row_idx += 1;

        if let Some(&ni_row) = key_to_excel_row.get("net_income_parent") {
            ws.write_with_format(row_idx, 0, "【公式】归母净利率", &label_fmt)?;
            ws.write_with_format(row_idx, 1, "%", &text_fmt)?;
            for i in 0..years.len() {
                let col = col_letter((i + 2) as u16);
                let formula = format!("=IFERROR({}{}/{}{}, 0)", col, ni_row, col, rev_row);
                ws.write_formula_with_format(row_idx, (i + 2) as u16, formula.as_str(), &pct_fmt)?;
            }
            row_idx += 1;
        }
    }

    if let (Some(&ni_row), Some(&ocf_row)) = (
        key_to_excel_row.get("net_income_parent"),
        key_to_excel_row.get("operating_cash_flow"),
    ) {
        ws.write_with_format(row_idx, 0, "【公式】净现比 (OCF/净利润)", &label_fmt)?;
        ws.write_with_format(row_idx, 1, "倍", &text_fmt)?;
        for i in 0..years.len() {
            let col = col_letter((i + 2) as u16);
            let formula = format!("=IFERROR({}{}/{}{}, 0)", col, ocf_row, col, ni_row);
            ws.write_formula_with_format(row_idx, (i + 2) as u16, formula.as_str(), &num_fmt)?;
        }
        row_idx += 1;
    }

    if let (Some(&a_row), Some(&l_row), Some(&e_row)) = (
        key_to_excel_row.get("total_assets"),
        key_to_excel_row.get("total_liabilities"),
        key_to_excel_row.get("total_equity"),
    ) {
        ws.write_with_format(row_idx, 0, "【勾稽】资产 - (负债 + 权益)", &label_fmt)?;
        ws.write_with_format(row_idx, 1, "元", &text_fmt)?;
        for i in 0..years.len() {
            let col = col_letter((i + 2) as u16);
            let formula = format!("={}{}-({}{}+{}{})", col, a_row, col, l_row, col, e_row);
            ws.write_formula_with_format(row_idx, (i + 2) as u16, formula.as_str(), &num_fmt)?;
        }
    }

    ws.set_column_width(0, 28.0)?;
    ws.set_column_width(1, 10.0)?;
    for i in 0..years.len() {
        ws.set_column_width((i + 2) as u16, 18.0)?;
    }

    // Sheet 2: 分红与股息记录
    let ws2 = wb.add_worksheet();
    ws2.set_name("分红与股息记录")?;
    let div_headers = ["报告期", "财年", "分红方案", "每股分红(元)", "股权登记日", "除权除息日", "进度"];
    for (c, h) in div_headers.iter().enumerate() {
        ws2.write_with_format(0, c as u16, *h, &header_fmt)?;
    }
    for (i, d) in dividends.iter().enumerate() {
        let r = (i + 1) as u32;
        ws2.write_with_format(r, 0, &d.report_date, &text_fmt)?;
        ws2.write_number_with_format(r, 1, d.fiscal_year as f64, &text_fmt)?;
        ws2.write_with_format(r, 2, &d.plan_profile, &text_fmt)?;
        if let Some(dps) = d.per_share_rmb {
            ws2.write_number_with_format(r, 3, dps, &num_fmt)?;
        } else {
            ws2.write_blank(r, 3, &num_fmt)?;
        }
        ws2.write_with_format(r, 4, d.equity_record_date.as_deref().unwrap_or(""), &text_fmt)?;
        ws2.write_with_format(r, 5, d.ex_dividend_date.as_deref().unwrap_or(""), &text_fmt)?;
        ws2.write_with_format(r, 6, &d.assign_progress, &text_fmt)?;
    }
    if !dividends.is_empty() {
        let sum_row = (dividends.len() + 1) as u32;
        ws2.write_with_format(sum_row, 2, "【公式】累计每股分红合计", &label_fmt)?;
        let formula = format!("=SUM(D2:D{})", dividends.len() + 1);
        ws2.write_formula_with_format(sum_row, 3, formula.as_str(), &num_fmt)?;
    }
    ws2.set_column_width(0, 14.0)?;
    ws2.set_column_width(2, 42.0)?;
    ws2.set_column_width(3, 15.0)?;
    ws2.set_column_width(4, 14.0)?;
    ws2.set_column_width(5, 14.0)?;
    ws2.set_column_width(6, 14.0)?;

    // Sheet 3: 复核与溯源台账
    let ws3 = wb.add_worksheet();
    ws3.set_name("复核与溯源台账")?;
    let audit_headers = [
        "指标名称",
        "指标键",
        "财年",
        "报告年",
        "准则",
        "币种",
        "单位",
        "数值",
        "原文页码",
        "校验状态",
        "人工锁定",
        "校验说明",
    ];
    for (c, h) in audit_headers.iter().enumerate() {
        ws3.write_with_format(0, c as u16, *h, &header_fmt)?;
    }
    for (i, m) in metrics.iter().enumerate() {
        let r = (i + 1) as u32;
        ws3.write_with_format(r, 0, &m.metric_label, &text_fmt)?;
        ws3.write_with_format(r, 1, &m.metric_key, &text_fmt)?;
        ws3.write_number_with_format(r, 2, m.fiscal_year as f64, &text_fmt)?;
        ws3.write_number_with_format(r, 3, m.report_year as f64, &text_fmt)?;
        ws3.write_with_format(r, 4, &m.accounting_standard, &text_fmt)?;
        ws3.write_with_format(r, 5, &m.currency, &text_fmt)?;
        ws3.write_with_format(r, 6, &m.unit_scale, &text_fmt)?;
        if let Some(v) = m.value_num {
            ws3.write_number_with_format(r, 7, v, &num_fmt)?;
        } else {
            ws3.write_blank(r, 7, &num_fmt)?;
        }
        if let Some(p) = m.source_page {
            ws3.write_with_format(r, 8, format!("P{}", p), &text_fmt)?;
        } else {
            ws3.write_blank(r, 8, &text_fmt)?;
        }
        let status_zh = if m.human_verified {
            "human_verified (已核对锁定)"
        } else if m.check_status == "warning_reconcile" || m.check_status == "warning" {
            "warning_reconcile (待复核)"
        } else {
            "auto_passed (自动通过)"
        };
        ws3.write_with_format(r, 9, status_zh, &text_fmt)?;
        ws3.write_with_format(r, 10, if m.human_verified { "是" } else { "否" }, &text_fmt)?;
        ws3.write_with_format(r, 11, m.check_note.as_deref().unwrap_or(""), &text_fmt)?;
    }
    ws3.set_column_width(0, 20.0)?;
    ws3.set_column_width(1, 22.0)?;
    ws3.set_column_width(2, 8.0)?;
    ws3.set_column_width(3, 8.0)?;
    ws3.set_column_width(4, 10.0)?;
    ws3.set_column_width(5, 8.0)?;
    ws3.set_column_width(6, 10.0)?;
    ws3.set_column_width(7, 18.0)?;
    ws3.set_column_width(8, 10.0)?;
    ws3.set_column_width(9, 24.0)?;
    ws3.set_column_width(10, 10.0)?;
    ws3.set_column_width(11, 48.0)?;

    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    wb.save(out_path)
        .with_context(|| format!("save xlsx {}", out_path.display()))?;
    Ok(out_path.to_string_lossy().to_string())
}
