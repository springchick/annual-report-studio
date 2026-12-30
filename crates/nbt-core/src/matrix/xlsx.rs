use crate::matrix::get_matrix_run_detail;
use crate::models::MatrixCell;
use anyhow::{anyhow, Context, Result};
use rusqlite::Connection;
use rust_xlsxwriter::{Format, FormatAlign, FormatBorder, Workbook};
use std::collections::HashMap;
use std::path::Path;

fn report_type_zh(rt: &str) -> &'static str {
    match rt {
        "semi_annual" => "半年报",
        "q1" => "一季报",
        "q3" => "三季报",
        _ => "年报",
    }
}

fn cell_status_zh(status: &str) -> &'static str {
    match status {
        "done" => "已完成",
        "empty" => "无匹配原文",
        "failed" => "执行失败",
        "running" => "抽取中",
        _ => "排队中",
    }
}

fn scope_zh(scope: &str) -> &'static str {
    match scope {
        "narrative" => "正文前七节 (Narrative)",
        "core_chapters" => "核心章节 (CoreChapters)",
        "financial_report" => "财务报告与附注 (FinancialReport)",
        "all" => "全文含附注 (All)",
        _ => "正文前七节 (Narrative)",
    }
}

fn format_citation_tag(fiscal_year: i32, report_type: &str, page: Option<i32>) -> String {
    match page {
        Some(p) => format!("[{}{} P{}]", fiscal_year, report_type_zh(report_type), p),
        None => String::new(),
    }
}

fn estimate_row_height(texts: &[String], col_chars: usize) -> f64 {
    let mut max_lines = 2usize;
    for t in texts {
        let mut lines = 0usize;
        for part in t.split('\n') {
            let char_count = part.chars().count();
            // Chinese characters are roughly 1.7x ASCII width; use conservative divisor
            let wrapped = (char_count.max(1) + col_chars - 1) / col_chars;
            lines += wrapped.max(1);
        }
        if lines > max_lines {
            max_lines = lines;
        }
    }
    ((max_lines as f64) * 16.5 + 10.0).clamp(32.0, 220.0)
}

/// Export a Matrix run to a styled dual-sheet Excel workbook (`.xlsx`):
/// - Sheet 1「矩阵结论总览」: dark bold headers, wrapped cells, frozen row 1 & col 1, summary + `[YYYY年报 Pxx]`
/// - Sheet 2「溯源明细与证据」: full details, scope used, page number, source snippet, and model/provider
pub fn export_matrix_run_xlsx(
    conn: &Connection,
    run_id: &str,
    out_path: &Path,
) -> Result<String> {
    let detail = get_matrix_run_detail(conn, run_id)?
        .ok_or_else(|| anyhow!("Matrix 运行记录不存在: {}", run_id))?;
    let run = &detail.run;

    let mut cell_map: HashMap<(&str, &str), &MatrixCell> = HashMap::new();
    for cell in &detail.cells {
        cell_map.insert((cell.row_key.as_str(), cell.col_key.as_str()), cell);
    }

    let mut wb = Workbook::new();

    let header_fmt = Format::new()
        .set_bold()
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_background_color("#18181B")
        .set_font_color("#FFFFFF")
        .set_text_wrap()
        .set_border(FormatBorder::Thin);

    let row_header_fmt = Format::new()
        .set_bold()
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::Top)
        .set_background_color("#F4F4F5")
        .set_text_wrap()
        .set_border(FormatBorder::Thin);

    let cell_fmt = Format::new()
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::Top)
        .set_text_wrap()
        .set_border(FormatBorder::Thin);

    let empty_cell_fmt = Format::new()
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::Top)
        .set_font_color("#71717A")
        .set_text_wrap()
        .set_border(FormatBorder::Thin);

    let center_fmt = Format::new()
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::Top)
        .set_text_wrap()
        .set_border(FormatBorder::Thin);

    // =========================================================================
    // Sheet 1: 矩阵结论总览
    // =========================================================================
    let ws1 = wb.add_worksheet();
    ws1.set_name("矩阵结论总览")?;
    ws1.set_freeze_panes(1, 1)?;
    ws1.set_row_height(0, 32.0)?;

    ws1.write_with_format(0, 0, "标的 / 定期报告", &header_fmt)?;
    ws1.set_column_width(0, 28.0)?;

    for (c_idx, col) in run.columns.iter().enumerate() {
        let col_u16 = (c_idx + 1) as u16;
        ws1.write_with_format(0, col_u16, &col.label, &header_fmt)?;
        ws1.set_column_width(col_u16, 40.0)?;
    }

    for (r_idx, row_desc) in run.rows.iter().enumerate() {
        let excel_row = (r_idx + 1) as u32;
        let row_label = format!(
            "{} ({})\n{}{}",
            row_desc.company_name,
            row_desc.company_code,
            row_desc.fiscal_year,
            report_type_zh(&row_desc.report_type)
        );
        ws1.write_with_format(excel_row, 0, &row_label, &row_header_fmt)?;

        let mut row_texts = vec![row_label];
        for (c_idx, col) in run.columns.iter().enumerate() {
            let col_u16 = (c_idx + 1) as u16;
            if let Some(cell) = cell_map.get(&(row_desc.row_key.as_str(), col.col_key.as_str())) {
                let cite =
                    format_citation_tag(row_desc.fiscal_year, &row_desc.report_type, cell.source_page);
                let text = if !cell.answer_summary.trim().is_empty() {
                    if cite.is_empty() {
                        cell.answer_summary.trim().to_string()
                    } else {
                        format!("{}\n{}", cell.answer_summary.trim(), cite)
                    }
                } else if let Some(err) = &cell.error_message {
                    format!("[{}] {}", cell_status_zh(&cell.status), err)
                } else {
                    format!("[{}]", cell_status_zh(&cell.status))
                };
                let fmt = if cell.status == "done" {
                    &cell_fmt
                } else {
                    &empty_cell_fmt
                };
                ws1.write_with_format(excel_row, col_u16, &text, fmt)?;
                row_texts.push(text);
            } else {
                ws1.write_with_format(excel_row, col_u16, "--", &empty_cell_fmt)?;
            }
        }
        ws1.set_row_height(excel_row, estimate_row_height(&row_texts, 22))?;
    }

    // =========================================================================
    // Sheet 2: 溯源明细与证据
    // =========================================================================
    let ws2 = wb.add_worksheet();
    ws2.set_name("溯源明细与证据")?;
    ws2.set_freeze_panes(1, 0)?;
    ws2.set_row_height(0, 28.0)?;

    let detail_headers = [
        ("公司代码", 12.0),
        ("公司名称", 16.0),
        ("财年", 8.0),
        ("报告类型", 10.0),
        ("研究维度", 20.0),
        ("问题定义", 34.0),
        ("状态", 12.0),
        ("检索范围", 22.0),
        ("主溯源页码", 16.0),
        ("精炼结论", 36.0),
        ("完整详情", 52.0),
        ("原文摘录", 46.0),
        ("模型/来源", 18.0),
        ("更新时间", 22.0),
    ];
    for (idx, (title, width)) in detail_headers.iter().enumerate() {
        ws2.write_with_format(0, idx as u16, *title, &header_fmt)?;
        ws2.set_column_width(idx as u16, *width)?;
    }

    let mut d_row = 1u32;
    for row_desc in &run.rows {
        for col in &run.columns {
            let Some(cell) = cell_map.get(&(row_desc.row_key.as_str(), col.col_key.as_str())) else {
                continue;
            };
            let page_str = format_citation_tag(
                row_desc.fiscal_year,
                &row_desc.report_type,
                cell.source_page,
            );
            let snippet = cell.source_snippet.as_deref().unwrap_or("");
            let provider = cell.provider_used.as_deref().unwrap_or("--");

            ws2.write_with_format(d_row, 0, &row_desc.company_code, &center_fmt)?;
            ws2.write_with_format(d_row, 1, &row_desc.company_name, &cell_fmt)?;
            ws2.write_number_with_format(d_row, 2, row_desc.fiscal_year as f64, &center_fmt)?;
            ws2.write_with_format(d_row, 3, report_type_zh(&row_desc.report_type), &center_fmt)?;
            ws2.write_with_format(d_row, 4, &col.label, &cell_fmt)?;
            ws2.write_with_format(d_row, 5, &col.question, &cell_fmt)?;
            ws2.write_with_format(d_row, 6, cell_status_zh(&cell.status), &center_fmt)?;
            ws2.write_with_format(d_row, 7, scope_zh(&cell.scope_used), &cell_fmt)?;
            ws2.write_with_format(
                d_row,
                8,
                if page_str.is_empty() { "--" } else { &page_str },
                &center_fmt,
            )?;
            ws2.write_with_format(d_row, 9, &cell.answer_summary, &cell_fmt)?;
            ws2.write_with_format(d_row, 10, &cell.answer_detail, &cell_fmt)?;
            ws2.write_with_format(d_row, 11, snippet, &cell_fmt)?;
            ws2.write_with_format(d_row, 12, provider, &center_fmt)?;
            ws2.write_with_format(d_row, 13, &cell.updated_at, &center_fmt)?;

            let height = estimate_row_height(
                &[
                    cell.answer_summary.clone(),
                    cell.answer_detail.clone(),
                    snippet.to_string(),
                ],
                28,
            );
            ws2.set_row_height(d_row, height)?;
            d_row += 1;
        }
    }

    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    wb.save(out_path)
        .with_context(|| format!("save matrix xlsx {}", out_path.display()))?;
    Ok(out_path.to_string_lossy().to_string())
}
