use crate::db::{get_company_by_id, load_effective_app_settings, open_database, parse_bbox};
use crate::llm::{
    call_llm_json_extraction, call_vision_page_extraction, CircuitBreaker, L2ExtractionPayload,
    RetryPolicy,
};
use crate::metrics::{run_accounting_checks_detailed, upsert_metric};
use crate::models::{
    AppSettings, BBox, ExtractionProgressEvent, FinancialMetric, ReportExtractionResult,
};
use crate::pdf::locator::{locate_statement_pages_for_report, LocatedPage};
use crate::pdf::pdfium::render_page_png;
use crate::pdf::sections::union_bbox;
use anyhow::{anyhow, Result};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const L2_SYSTEM_PROMPT: &str = r#"你是严谨的上市公司财务报表结构化抽取引擎，支持 A 股（简体/CAS）、港股（繁体/HKFRS）、美股 10-K（英文/US_GAAP）。
请严格输出合法 JSON 对象，不要输出任何额外说明或 Markdown 解释。

JSON Schema:
{
  "accounting_standard": "CAS | HKFRS | US_GAAP | IFRS",
  "currency": "CNY | HKD | USD",
  "default_unit_scale": "元 | 千元 | 万元 | 百万元 | 亿元 | % | 元/股",
  "metrics": [
    {
      "metric_key": "标准英文下划线键名",
      "metric_label": "简洁中文指标名",
      "fiscal_year": 2024,
      "report_year": 2024,
      "value_num": 170899123456.78,
      "value_text": "原始文本数字",
      "unit_scale": "元 | 千元 | 万元 | 百万元 | 亿元 | % | 元/股",
      "currency": "CNY | HKD | USD",
      "accounting_standard": "CAS | HKFRS | US_GAAP",
      "source_page": 42,
      "source_quote": "原文中该指标所在的短行摘录（用于 bbox 定位）",
      "category": "balance_sheet | income_statement | cash_flow | summary | dividend | operating"
    }
  ]
}

标准 metric_key 清单（务必优先使用以下键名）：
- 利润表：revenue, operating_cost, gross_profit, gross_margin, operating_profit, net_income_parent, net_income_deducted, net_income, eps_basic, eps_diluted
- 资产负债表：total_assets, current_assets, cash_and_equivalents, total_liabilities, current_liabilities, total_equity, equity_parent
- 现金流量表：operating_cash_flow, investing_cash_flow, financing_cash_flow, capex, free_cash_flow
- 指标与分红：roe, cash_dividend_total, dividend_per_share, dividend_payout_ratio
如有重要行业核心经营指标，可使用清晰英文 snake_case 键名补充。

重要规则：
1. 必须同时提取当前报告年度与表格中可比/追溯重述的往年列。可比往年的 `report_year` 设为当前年报所属年度（如 2024 年报中的 2023 年对比列，写 `fiscal_year: 2023, report_year: 2024`），以支持追溯重述版本留痕。
2. 严禁擅自换算单位：表格表头写「单位：千元」或「in millions」，则 `unit_scale` 必须如实填写「千元」或「百万元」，`value_num` 保持表格原值（去除千分位逗号）。
3. 找不到或无法确认的数字直接省略，严禁编造。
4. `source_page` 必须填写输入文本标记中的 `[第 Pxx 页]` 对应页码整数。"#;

const L3_VISION_SYSTEM_PROMPT: &str = r#"你是多模态财务报表图像识别与核对引擎。你将收到上市公司年报单页 PNG 图像（可能是扫描件、复杂排版表格或先前勾稽校验失败页）。
请仔细核对表头单位（元/千元/万元/百万元/亿元）、币种、正负号及数字小数点，严格输出与以下 Schema 一致的合法 JSON 对象（不要输出额外说明）：
{
  "accounting_standard": "CAS | HKFRS | US_GAAP | IFRS",
  "currency": "CNY | HKD | USD",
  "default_unit_scale": "元 | 千元 | 万元 | 百万元 | 亿元 | % | 元/股",
  "metrics": [
    {
      "metric_key": "revenue | net_income_parent | operating_cash_flow | total_assets | total_liabilities | total_equity | ...",
      "metric_label": "简洁中文指标名",
      "fiscal_year": 2024,
      "report_year": 2024,
      "value_num": 12345.67,
      "value_text": "原始文本数字",
      "unit_scale": "元 | 千元 | 万元 | 百万元 | 亿元",
      "currency": "CNY | HKD | USD",
      "accounting_standard": "CAS | HKFRS | US_GAAP",
      "source_page": 42,
      "source_quote": "行名与数字",
      "category": "balance_sheet | income_statement | cash_flow | summary | dividend | operating"
    }
  ]
}
严禁编造数据，看不清的条目请省略。"#;

fn normalize_metric_key(raw: &str) -> String {
    let s: String = raw
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let collapsed = s
        .split('_')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("_");
    match collapsed.as_str() {
        "total_revenue" | "operating_revenue" | "net_sales" => "revenue".to_string(),
        "net_profit_parent" | "net_income_attributable_to_parent" => "net_income_parent".to_string(),
        "ocf" | "net_cash_from_operating_activities" => "operating_cash_flow".to_string(),
        "total_shareholders_equity" | "total_stockholders_equity" => "total_equity".to_string(),
        _ => collapsed,
    }
}

fn digits_fragment(val_text: Option<&str>, val_num: Option<f64>) -> Option<String> {
    if let Some(t) = val_text {
        let cleaned: String = t
            .chars()
            .filter(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        if cleaned.len() >= 3 {
            return Some(cleaned.chars().take(7).collect());
        }
    }
    if let Some(v) = val_num {
        let s = format!("{:.0}", v.abs());
        if s.len() >= 3 {
            return Some(s.chars().take(6).collect());
        }
    }
    None
}

/// Match a financial metric back to its most likely chunk bounding box on `source_page`.
pub fn match_metric_bbox(
    conn: &Connection,
    report_id: &str,
    source_page: i32,
    source_quote: Option<&str>,
    metric_label: &str,
    value_text: Option<&str>,
    value_num: Option<f64>,
) -> Option<BBox> {
    let mut stmt = conn
        .prepare(
            "SELECT chunk_type, content, bbox_json
             FROM report_chunks
             WHERE report_id = ?1 AND page_number = ?2
             ORDER BY chunk_index ASC",
        )
        .ok()?;
    let rows = stmt
        .query_map(params![report_id, source_page], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                parse_bbox(r.get::<_, Option<String>>(2)?),
            ))
        })
        .ok()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .ok()?;

    if rows.is_empty() {
        return None;
    }

    let num_frag = digits_fragment(value_text, value_num);
    let label_trim = metric_label.trim();
    let quote_trim = source_quote.map(|q| q.trim()).filter(|q| q.len() >= 2);

    // 1. Both label/quote AND numeric fragment match
    if let Some(ref nf) = num_frag {
        for (_, content, bbox) in &rows {
            let compact = content.replace(',', "").replace(' ', "");
            let has_num = compact.contains(nf);
            let has_label = (!label_trim.is_empty() && content.contains(label_trim))
                || quote_trim.is_some_and(|q| content.contains(q.chars().take(8).collect::<String>().as_str()));
            if has_num && has_label {
                return Some(bbox.clone());
            }
        }
    }

    // 2. Source quote prefix or metric label match
    for (_, content, bbox) in &rows {
        if let Some(q) = quote_trim {
            let q_prefix: String = q.chars().take(10).collect();
            if q_prefix.len() >= 2 && content.contains(&q_prefix) {
                return Some(bbox.clone());
            }
        }
        if !label_trim.is_empty() && content.contains(label_trim) {
            return Some(bbox.clone());
        }
    }

    // 3. First table chunk on that page
    if let Some((_, _, bbox)) = rows.iter().find(|(t, _, _)| t == "table") {
        return Some(bbox.clone());
    }

    // 4. Union bbox of all chunks on that page
    let all_boxes: Vec<BBox> = rows.into_iter().map(|(_, _, b)| b).collect();
    Some(union_bbox(&all_boxes))
}

/// Persist extracted metrics from L2 or L3 payload.
/// Returns `(saved_count, skipped_locked_count)`. NEVER overwrites `human_verified = 1`.
pub fn persist_extracted_payload(
    conn: &Connection,
    company_id: &str,
    report_id: &str,
    report_fiscal_year: i32,
    default_std: &str,
    default_ccy: &str,
    payload: &L2ExtractionPayload,
    origin_tag: &str,
    fallback_page: Option<i32>,
) -> Result<(usize, usize)> {
    let mut saved = 0usize;
    let mut skipped_locked = 0usize;
    let now = Utc::now().to_rfc3339();

    let payload_std = payload
        .accounting_standard
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(default_std);
    let payload_ccy = payload
        .currency
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(default_ccy);
    let payload_unit = payload
        .default_unit_scale
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("元");

    for item in &payload.metrics {
        let key = normalize_metric_key(&item.metric_key);
        if key.is_empty() || item.fiscal_year < 1990 || item.fiscal_year > 2100 {
            continue;
        }
        if item.value_num.is_none() && item.value_text.as_deref().unwrap_or("").trim().is_empty() {
            continue;
        }

        let report_year = item.report_year.unwrap_or(report_fiscal_year);
        let source_page = item.source_page.filter(|&p| p >= 1).or(fallback_page);
        let unit = item
            .unit_scale
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(payload_unit);
        let currency = item
            .currency
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(payload_ccy);
        let std_name = item
            .accounting_standard
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(payload_std);

        let value_text = item
            .value_text
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| item.value_num.map(|v| format!("{:.2}", v)));

        let bbox = source_page.and_then(|p| {
            match_metric_bbox(
                conn,
                report_id,
                p,
                item.source_quote.as_deref(),
                &item.metric_label,
                value_text.as_deref(),
                item.value_num,
            )
        });

        let metric = FinancialMetric {
            id: format!("met-{}-{}-{}-{}", company_id, key, item.fiscal_year, report_year),
            company_id: company_id.to_string(),
            metric_key: key,
            metric_label: if item.metric_label.trim().is_empty() {
                item.metric_key.clone()
            } else {
                item.metric_label.trim().to_string()
            },
            fiscal_year: item.fiscal_year,
            report_year,
            accounting_standard: std_name.to_string(),
            currency: currency.to_string(),
            unit_scale: unit.to_string(),
            value_num: item.value_num,
            value_text,
            source_report_id: Some(report_id.to_string()),
            source_page,
            source_bbox: bbox,
            check_status: "auto_passed".to_string(),
            check_note: Some(origin_tag.to_string()),
            human_verified: false,
            updated_at: now.clone(),
        };

        if upsert_metric(conn, &metric, false)? {
            saved += 1;
        } else {
            skipped_locked += 1;
        }
    }

    Ok((saved, skipped_locked))
}

struct ReportMeta {
    company_id: String,
    fiscal_year: i32,
    title: String,
    file_path: PathBuf,
    page_count: i32,
    accounting_standard: String,
    currency: String,
    company_name: String,
}

fn load_report_meta(conn: &Connection, report_id: &str) -> Result<ReportMeta> {
    let (company_id, fiscal_year, title, file_path, page_count): (String, i32, String, String, i32) =
        conn.query_row(
            "SELECT company_id, fiscal_year, title, file_path, page_count FROM reports WHERE id = ?1",
            params![report_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow!("年报记录不存在: {}", report_id))?;

    let comp = get_company_by_id(conn, &company_id)?;
    let (company_name, accounting_standard, currency) = match comp {
        Some(c) => (c.name, c.accounting_standard, c.currency),
        None => (company_id.clone(), "CAS".to_string(), "CNY".to_string()),
    };

    Ok(ReportMeta {
        company_id,
        fiscal_year,
        title,
        file_path: PathBuf::from(file_path),
        page_count,
        accounting_standard,
        currency,
        company_name,
    })
}

fn build_l2_user_prompt(
    conn: &Connection,
    meta: &ReportMeta,
    report_id: &str,
    pages: &[LocatedPage],
) -> Result<String> {
    let mut prompt = format!(
        "公司：{}\n年报标题：{}\n报告财年（report_year）：{}\n默认会计准则：{}\n默认币种：{}\n\n请从以下已定位的财务报表及主要指标页中抽取结构化 JSON 指标：\n",
        meta.company_name, meta.title, meta.fiscal_year, meta.accounting_standard, meta.currency
    );

    const MAX_TOTAL_CHARS: usize = 28_000;
    let mut used = prompt.chars().count();

    for lp in pages {
        if lp.is_low_density {
            continue;
        }
        let mut stmt = conn.prepare(
            "SELECT content FROM report_chunks
             WHERE report_id = ?1 AND page_number = ?2
             ORDER BY chunk_index ASC",
        )?;
        let texts = stmt
            .query_map(params![report_id, lp.page_number], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let page_body = texts.join("\n");
        if page_body.trim().is_empty() {
            continue;
        }
        let header = format!(
            "\n--- [第 P{} 页 · {}] ---\n",
            lp.page_number,
            lp.kind.label_zh()
        );
        let remaining = MAX_TOTAL_CHARS.saturating_sub(used);
        if remaining < 200 {
            break;
        }
        prompt.push_str(&header);
        used += header.chars().count();
        let take_len = remaining.saturating_sub(header.chars().count());
        let clipped: String = page_body.chars().take(take_len).collect();
        used += clipped.chars().count();
        prompt.push_str(&clipped);
        prompt.push('\n');
    }

    Ok(prompt)
}

#[allow(clippy::too_many_arguments)]
fn make_progress(
    job_id: &str,
    meta: &ReportMeta,
    report_id: &str,
    current_index: usize,
    total_reports: usize,
    stage: &str,
    progress_pct: u8,
    message: String,
    located_pages: &[i32],
    metrics_saved: usize,
    warnings_count: usize,
    l3_pages_triggered: &[i32],
    l3_degraded_notice: Option<String>,
) -> ExtractionProgressEvent {
    ExtractionProgressEvent {
        job_id: job_id.to_string(),
        company_id: meta.company_id.clone(),
        report_id: report_id.to_string(),
        report_title: meta.title.clone(),
        fiscal_year: meta.fiscal_year,
        current_index,
        total_reports,
        stage: stage.to_string(),
        progress_pct,
        message,
        located_pages: located_pages.to_vec(),
        metrics_saved,
        warnings_count,
        l3_pages_triggered: l3_pages_triggered.to_vec(),
        l3_degraded_notice,
    }
}

/// Core L2 -> Reconciliation -> L3 Vision fallback pipeline operating on a borrowed SQLite connection.
/// Ideal for synchronous/in-memory unit & E2E tests.
#[allow(clippy::too_many_arguments)]
pub async fn run_report_extraction_on_conn<F>(
    conn: &Connection,
    report_id: &str,
    settings: &AppSettings,
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
    job_id: &str,
    current_index: usize,
    total_reports: usize,
    mut on_progress: F,
) -> Result<ReportExtractionResult>
where
    F: FnMut(ExtractionProgressEvent),
{
    let meta = load_report_meta(conn, report_id)?;

    // Stage 1: Locate core financial statement pages
    on_progress(make_progress(
        job_id,
        &meta,
        report_id,
        current_index,
        total_reports,
        "locating_pages",
        15,
        format!("正在定位 {} 年报三张核心报表与分红页...", meta.fiscal_year),
        &[],
        0,
        0,
        &[],
        None,
    ));

    let located = locate_statement_pages_for_report(conn, report_id)?;
    let located_page_nums: Vec<i32> = located.iter().map(|p| p.page_number).collect();
    let low_density_pages: Vec<i32> = located
        .iter()
        .filter(|p| p.is_low_density)
        .map(|p| p.page_number)
        .collect();
    let has_readable_pages = located.iter().any(|p| !p.is_low_density);

    // Stage 2: L2 Structured JSON extraction via user-configured paid API
    let mut metrics_saved = 0usize;
    let mut skipped_locked = 0usize;

    if has_readable_pages {
        if let Some(endpoint) = settings.resolve_extraction_endpoint() {
            on_progress(make_progress(
                job_id,
                &meta,
                report_id,
                current_index,
                total_reports,
                "l2_extracting",
                40,
                format!(
                    "L2 正在抽取 {} 年报（{} 个定位页）...",
                    meta.fiscal_year,
                    located_page_nums.len()
                ),
                &located_page_nums,
                0,
                0,
                &[],
                None,
            ));

            let user_prompt = build_l2_user_prompt(conn, &meta, report_id, &located)?;
            let payload = call_llm_json_extraction(
                &endpoint,
                L2_SYSTEM_PROMPT,
                &user_prompt,
                retry,
                breaker,
            )
            .await?;
            let (s, l) = persist_extracted_payload(
                conn,
                &meta.company_id,
                report_id,
                meta.fiscal_year,
                &meta.accounting_standard,
                &meta.currency,
                &payload,
                "L2 AI 抽取",
                located_page_nums.first().copied(),
            )?;
            metrics_saved += s;
            skipped_locked += l;
        }
    }

    // Stage 3: Accounting reconciliation checks
    on_progress(make_progress(
        job_id,
        &meta,
        report_id,
        current_index,
        total_reports,
        "reconciling",
        65,
        format!("正在执行 {} 年报会计恒等式、数量级与分红勾稽校验...", meta.fiscal_year),
        &located_page_nums,
        metrics_saved,
        0,
        &[],
        None,
    ));

    let mut recon = run_accounting_checks_detailed(conn, &meta.company_id)?;

    // Determine L3 Vision fallback candidate pages (low-density scanned pages + severe reconciliation failures)
    let mut l3_set: BTreeSet<i32> = BTreeSet::new();
    for p in &low_density_pages {
        if *p >= 1 && (meta.page_count <= 0 || *p <= meta.page_count) {
            l3_set.insert(*p);
        }
    }
    for p in &recon.severe_failed_pages {
        // Only include pages belonging to this report
        let belongs = conn
            .query_row(
                "SELECT COUNT(*) FROM financial_metrics WHERE source_report_id = ?1 AND source_page = ?2",
                params![report_id, p],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
            > 0;
        if belongs && *p >= 1 && (meta.page_count <= 0 || *p <= meta.page_count) {
            l3_set.insert(*p);
        }
    }
    let l3_candidate_pages: Vec<i32> = l3_set.into_iter().take(4).collect();
    let mut l3_vision_pages: Vec<i32> = Vec::new();
    let mut l3_degraded_notice: Option<String> = None;

    // Stage 4: L3 single-page PNG Vision fallback or graceful degradation
    if !l3_candidate_pages.is_empty() {
        let pages_str = l3_candidate_pages
            .iter()
            .map(|p| format!("P{}", p))
            .collect::<Vec<_>>()
            .join("、");

        if let Some(vision_ep) = settings.resolve_vision_endpoint() {
            if !meta.file_path.exists() {
                l3_degraded_notice = Some(format!(
                    "检测到疑似扫描页或严重勾稽异常页（{}），但本地 PDF 文件缺失，已安全跳过 L3 视觉重抽。",
                    pages_str
                ));
            } else {
                on_progress(make_progress(
                    job_id,
                    &meta,
                    report_id,
                    current_index,
                    total_reports,
                    "l3_vision",
                    80,
                    format!("L3 视觉兜底：正在渲染 {} 单页 PNG 并调用多模态模型重抽...", pages_str),
                    &located_page_nums,
                    metrics_saved,
                    recon.warning_count,
                    &l3_candidate_pages,
                    None,
                ));

                for page_num in &l3_candidate_pages {
                    let pdf_path = meta.file_path.clone();
                    let p = *page_num;
                    let png_bytes = match render_page_png(&pdf_path, p, 1400) {
                        Ok(b) => b,
                        Err(e) => {
                            l3_degraded_notice = Some(format!(
                                "L3 渲染 P{} 失败（{}），已保留现有结果。",
                                p, e
                            ));
                            continue;
                        }
                    };
                    let user_prompt = format!(
                        "公司：{}\n年报：{}\n当前图像页码（source_page）：{}\n报告财年（report_year）：{}\n默认准则：{}\n默认币种：{}\n请精准识别本页财务报表数字、表头单位与正负号并输出 JSON。",
                        meta.company_name,
                        meta.title,
                        p,
                        meta.fiscal_year,
                        meta.accounting_standard,
                        meta.currency
                    );
                    match call_vision_page_extraction(
                        &vision_ep,
                        &png_bytes,
                        L3_VISION_SYSTEM_PROMPT,
                        &user_prompt,
                        retry,
                        breaker,
                    )
                    .await
                    {
                        Ok(payload) => {
                            let (s, l) = persist_extracted_payload(
                                conn,
                                &meta.company_id,
                                report_id,
                                meta.fiscal_year,
                                &meta.accounting_standard,
                                &meta.currency,
                                &payload,
                                &format!("L3 视觉兜底重抽(P{})", p),
                                Some(p),
                            )?;
                            metrics_saved += s;
                            skipped_locked += l;
                            l3_vision_pages.push(p);
                        }
                        Err(e) => {
                            l3_degraded_notice = Some(format!(
                                "L3 视觉模型重抽 P{} 失败（{}），已安全降级保留 L2/L1 结果。",
                                p, e
                            ));
                        }
                    }
                }

                if !l3_vision_pages.is_empty() {
                    recon = run_accounting_checks_detailed(conn, &meta.company_id)?;
                }
            }
        } else {
            l3_degraded_notice = Some(format!(
                "检测到低文本密度或严重勾稽异常页（{}），因未在「设置与 MCP」启用视觉模型，已安全降级保留 L2/L1 结果，请点击页码人工核对原表。",
                pages_str
            ));
        }
    }

    // Stage 5: Completed
    on_progress(make_progress(
        job_id,
        &meta,
        report_id,
        current_index,
        total_reports,
        "completed",
        100,
        format!(
            "完成 {} 年报：写入 {} 条，待复核 {} 条{}",
            meta.fiscal_year,
            metrics_saved,
            recon.warning_count,
            if !l3_vision_pages.is_empty() {
                format!("（L3 视觉重抽 {} 页）", l3_vision_pages.len())
            } else {
                String::new()
            }
        ),
        &located_page_nums,
        metrics_saved,
        recon.warning_count,
        &l3_vision_pages,
        l3_degraded_notice.clone(),
    ));

    Ok(ReportExtractionResult {
        report_id: report_id.to_string(),
        fiscal_year: meta.fiscal_year,
        located_pages: located_page_nums,
        metrics_extracted: metrics_saved,
        metrics_skipped_locked: skipped_locked,
        auto_passed_count: recon.auto_passed_count,
        warning_count: recon.warning_count,
        l3_vision_pages,
        l3_degraded_notice,
        error: None,
    })
}

/// Async-safe wrapper for Tauri background queue worker: NEVER holds a `rusqlite::Connection` across `.await`.
#[allow(clippy::too_many_arguments)]
pub async fn run_report_extraction_for_db_path<F>(
    db_path: &Path,
    report_id: &str,
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
    job_id: &str,
    current_index: usize,
    total_reports: usize,
    mut on_progress: F,
) -> Result<ReportExtractionResult>
where
    F: FnMut(ExtractionProgressEvent),
{
    let (meta, settings, located, user_prompt_opt) = {
        let conn = open_database(db_path)?;
        let meta = load_report_meta(&conn, report_id)?;
        let settings = load_effective_app_settings(&conn)?;
        on_progress(make_progress(
            job_id,
            &meta,
            report_id,
            current_index,
            total_reports,
            "locating_pages",
            15,
            format!("正在定位 {} 年报三张核心报表与分红页...", meta.fiscal_year),
            &[],
            0,
            0,
            &[],
            None,
        ));
        let located = locate_statement_pages_for_report(&conn, report_id)?;
        let has_readable = located.iter().any(|p| !p.is_low_density);
        let prompt = if has_readable {
            Some(build_l2_user_prompt(&conn, &meta, report_id, &located)?)
        } else {
            None
        };
        (meta, settings, located, prompt)
    };

    let located_page_nums: Vec<i32> = located.iter().map(|p| p.page_number).collect();
    let low_density_pages: Vec<i32> = located
        .iter()
        .filter(|p| p.is_low_density)
        .map(|p| p.page_number)
        .collect();

    let mut metrics_saved = 0usize;
    let mut skipped_locked = 0usize;

    // Stage 2: L2 API call (no DB connection held across .await)
    if let (Some(user_prompt), Some(endpoint)) =
        (user_prompt_opt, settings.resolve_extraction_endpoint())
    {
        on_progress(make_progress(
            job_id,
            &meta,
            report_id,
            current_index,
            total_reports,
            "l2_extracting",
            40,
            format!(
                "L2 正在抽取 {} 年报（{} 个定位页）...",
                meta.fiscal_year,
                located_page_nums.len()
            ),
            &located_page_nums,
            0,
            0,
            &[],
            None,
        ));

        let payload =
            call_llm_json_extraction(&endpoint, L2_SYSTEM_PROMPT, &user_prompt, retry, breaker)
                .await?;
        let conn = open_database(db_path)?;
        let (s, l) = persist_extracted_payload(
            &conn,
            &meta.company_id,
            report_id,
            meta.fiscal_year,
            &meta.accounting_standard,
            &meta.currency,
            &payload,
            "L2 AI 抽取",
            located_page_nums.first().copied(),
        )?;
        metrics_saved += s;
        skipped_locked += l;
    }

    // Stage 3: Reconciliation
    on_progress(make_progress(
        job_id,
        &meta,
        report_id,
        current_index,
        total_reports,
        "reconciling",
        65,
        format!("正在执行 {} 年报会计恒等式、数量级与分红勾稽校验...", meta.fiscal_year),
        &located_page_nums,
        metrics_saved,
        0,
        &[],
        None,
    ));

    let (mut recon, l3_candidate_pages) = {
        let conn = open_database(db_path)?;
        let recon = run_accounting_checks_detailed(&conn, &meta.company_id)?;
        let mut l3_set: BTreeSet<i32> = BTreeSet::new();
        for p in &low_density_pages {
            if *p >= 1 && (meta.page_count <= 0 || *p <= meta.page_count) {
                l3_set.insert(*p);
            }
        }
        for p in &recon.severe_failed_pages {
            let belongs = conn
                .query_row(
                    "SELECT COUNT(*) FROM financial_metrics WHERE source_report_id = ?1 AND source_page = ?2",
                    params![report_id, p],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap_or(0)
                > 0;
            if belongs && *p >= 1 && (meta.page_count <= 0 || *p <= meta.page_count) {
                l3_set.insert(*p);
            }
        }
        (recon, l3_set.into_iter().take(4).collect::<Vec<i32>>())
    };

    let mut l3_vision_pages: Vec<i32> = Vec::new();
    let mut l3_degraded_notice: Option<String> = None;

    // Stage 4: L3 Vision single-page PNG fallback
    if !l3_candidate_pages.is_empty() {
        let pages_str = l3_candidate_pages
            .iter()
            .map(|p| format!("P{}", p))
            .collect::<Vec<_>>()
            .join("、");
        if let Some(vision_ep) = settings.resolve_vision_endpoint() {
            if !meta.file_path.exists() {
                l3_degraded_notice = Some(format!(
                    "检测到疑似扫描页或严重勾稽异常页（{}），但本地 PDF 文件缺失，已安全跳过 L3 视觉重抽。",
                    pages_str
                ));
            } else {
                on_progress(make_progress(
                    job_id,
                    &meta,
                    report_id,
                    current_index,
                    total_reports,
                    "l3_vision",
                    80,
                    format!("L3 视觉兜底：正在渲染 {} 单页 PNG 并调用多模态模型重抽...", pages_str),
                    &located_page_nums,
                    metrics_saved,
                    recon.warning_count,
                    &l3_candidate_pages,
                    None,
                ));

                for page_num in &l3_candidate_pages {
                    let pdf_path = meta.file_path.clone();
                    let p = *page_num;
                    let rendered = tokio::task::spawn_blocking(move || {
                        render_page_png(&pdf_path, p, 1400)
                    })
                    .await;
                    let png_bytes = match rendered {
                        Ok(Ok(b)) => b,
                        Ok(Err(e)) => {
                            l3_degraded_notice = Some(format!(
                                "L3 渲染 P{} 失败（{}），已保留现有结果。",
                                p, e
                            ));
                            continue;
                        }
                        Err(e) => {
                            l3_degraded_notice = Some(format!(
                                "L3 渲染线程异常 P{}（{}），已保留现有结果。",
                                p, e
                            ));
                            continue;
                        }
                    };
                    let user_prompt = format!(
                        "公司：{}\n年报：{}\n当前图像页码（source_page）：{}\n报告财年（report_year）：{}\n默认准则：{}\n默认币种：{}\n请精准识别本页财务报表数字、表头单位与正负号并输出 JSON。",
                        meta.company_name,
                        meta.title,
                        p,
                        meta.fiscal_year,
                        meta.accounting_standard,
                        meta.currency
                    );
                    match call_vision_page_extraction(
                        &vision_ep,
                        &png_bytes,
                        L3_VISION_SYSTEM_PROMPT,
                        &user_prompt,
                        retry,
                        breaker,
                    )
                    .await
                    {
                        Ok(payload) => {
                            let conn = open_database(db_path)?;
                            let (s, l) = persist_extracted_payload(
                                &conn,
                                &meta.company_id,
                                report_id,
                                meta.fiscal_year,
                                &meta.accounting_standard,
                                &meta.currency,
                                &payload,
                                &format!("L3 视觉兜底重抽(P{})", p),
                                Some(p),
                            )?;
                            metrics_saved += s;
                            skipped_locked += l;
                            l3_vision_pages.push(p);
                        }
                        Err(e) => {
                            l3_degraded_notice = Some(format!(
                                "L3 视觉模型重抽 P{} 失败（{}），已安全降级保留 L2/L1 结果。",
                                p, e
                            ));
                        }
                    }
                }

                if !l3_vision_pages.is_empty() {
                    let conn = open_database(db_path)?;
                    recon = run_accounting_checks_detailed(&conn, &meta.company_id)?;
                }
            }
        } else {
            l3_degraded_notice = Some(format!(
                "检测到低文本密度或严重勾稽异常页（{}），因未在「设置与 MCP」启用视觉模型，已安全降级保留 L2/L1 结果，请点击页码人工核对原表。",
                pages_str
            ));
        }
    }

    on_progress(make_progress(
        job_id,
        &meta,
        report_id,
        current_index,
        total_reports,
        "completed",
        100,
        format!(
            "完成 {} 年报：写入 {} 条，待复核 {} 条{}",
            meta.fiscal_year,
            metrics_saved,
            recon.warning_count,
            if !l3_vision_pages.is_empty() {
                format!("（L3 视觉重抽 {} 页）", l3_vision_pages.len())
            } else {
                String::new()
            }
        ),
        &located_page_nums,
        metrics_saved,
        recon.warning_count,
        &l3_vision_pages,
        l3_degraded_notice.clone(),
    ));

    Ok(ReportExtractionResult {
        report_id: report_id.to_string(),
        fiscal_year: meta.fiscal_year,
        located_pages: located_page_nums,
        metrics_extracted: metrics_saved,
        metrics_skipped_locked: skipped_locked,
        auto_passed_count: recon.auto_passed_count,
        warning_count: recon.warning_count,
        l3_vision_pages,
        l3_degraded_notice,
        error: None,
    })
}
