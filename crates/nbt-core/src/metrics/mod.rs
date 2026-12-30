pub mod extractor;

use crate::db::parse_bbox;
use crate::models::{BBox, FinancialMetric, ReconciliationIssue, ReconciliationReport};
use anyhow::{anyhow, Result};
use chrono::Utc;
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Standardize unit scale strings to their multiplier relative to base currency unit (e.g. CNY 元).
/// Returns `None` for dimensionless/per-share units like `%`, `元/股`, `倍`.
pub fn unit_scale_multiplier(unit: &str) -> Option<f64> {
    let u = unit.trim().to_lowercase();
    match u.as_str() {
        "元" | "人民币元" | "cny" | "hkd" | "usd" | "港元" | "港币" | "美元" | "美元元" | "rmb"
        | "yuan" => Some(1.0),
        "千元" | "千港元" | "千港币" | "千美元" | "thousand" | "thousands" | "k" => Some(1e3),
        "万元" | "万港元" | "万美元" => Some(1e4),
        "百万元" | "百万港元" | "百万美元" | "million" | "millions" | "m" | "mn" => Some(1e6),
        "亿元" | "亿港元" | "亿美元" => Some(1e8),
        "十亿美元" | "十亿港元" | "billion" | "billions" | "b" | "bn" => Some(1e9),
        _ => None,
    }
}

fn normalized_money(m: &FinancialMetric) -> Option<(f64, f64)> {
    let val = m.value_num?;
    let mult = unit_scale_multiplier(&m.unit_scale).unwrap_or(1.0);
    Some((val * mult, mult))
}

fn format_display_scaled(base_val: f64, display_mult: f64, unit: &str) -> String {
    let v = base_val / display_mult.max(1.0);
    format!("{:.2}{}", v, unit)
}

/// Upsert a financial metric. Automated updates (`is_manual = false`) NEVER overwrite a row locked with `human_verified = 1`.
pub fn upsert_metric(conn: &Connection, m: &FinancialMetric, is_manual: bool) -> Result<bool> {
    let existing_verified: Option<i64> = conn
        .query_row(
            "SELECT human_verified FROM financial_metrics
             WHERE company_id = ?1 AND metric_key = ?2 AND fiscal_year = ?3 AND report_year = ?4",
            params![m.company_id, m.metric_key, m.fiscal_year, m.report_year],
            |r| r.get(0),
        )
        .optional()?;

    if !is_manual && existing_verified == Some(1) {
        return Ok(false);
    }

    let bbox_json = m
        .source_bbox
        .as_ref()
        .and_then(|b| serde_json::to_string(b).ok());
    let now = Utc::now().to_rfc3339();
    let verified_flag = if is_manual {
        if m.human_verified { 1 } else { 0 }
    } else {
        existing_verified.unwrap_or(0)
    };
    let status = if verified_flag == 1 {
        "human_verified".to_string()
    } else {
        m.check_status.clone()
    };

    conn.execute(
        "INSERT INTO financial_metrics (
            id, company_id, metric_key, metric_label, fiscal_year, report_year,
            accounting_standard, currency, unit_scale, value_num, value_text,
            source_report_id, source_page, source_bbox_json, check_status, check_note,
            human_verified, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
        ON CONFLICT(company_id, metric_key, fiscal_year, report_year) DO UPDATE SET
            metric_label = excluded.metric_label,
            accounting_standard = excluded.accounting_standard,
            currency = excluded.currency,
            unit_scale = excluded.unit_scale,
            value_num = excluded.value_num,
            value_text = excluded.value_text,
            source_report_id = COALESCE(excluded.source_report_id, financial_metrics.source_report_id),
            source_page = COALESCE(excluded.source_page, financial_metrics.source_page),
            source_bbox_json = COALESCE(excluded.source_bbox_json, financial_metrics.source_bbox_json),
            check_status = excluded.check_status,
            check_note = excluded.check_note,
            human_verified = excluded.human_verified,
            updated_at = excluded.updated_at",
        params![
            m.id,
            m.company_id,
            m.metric_key,
            m.metric_label,
            m.fiscal_year,
            m.report_year,
            m.accounting_standard,
            m.currency,
            m.unit_scale,
            m.value_num,
            m.value_text,
            m.source_report_id,
            m.source_page,
            bbox_json,
            status,
            m.check_note,
            verified_flag,
            now,
        ],
    )?;
    Ok(true)
}

pub fn manual_verify_metric(
    conn: &Connection,
    metric_id: &str,
    new_value: f64,
    unit_scale: Option<&str>,
    verified: bool,
    note: Option<&str>,
) -> Result<FinancialMetric> {
    let now = Utc::now().to_rfc3339();
    let company_id: String = conn
        .query_row(
            "SELECT company_id FROM financial_metrics WHERE id = ?1",
            params![metric_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| anyhow!("未找到指标记录: {}", metric_id))?;

    let status = if verified {
        "human_verified"
    } else {
        "auto_passed"
    };
    let effective_note = note
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if verified {
                "人工核对原表并锁定".to_string()
            } else {
                "已解除锁定，等待重新校验".to_string()
            }
        });

    let changed = conn.execute(
        "UPDATE financial_metrics
         SET value_num = ?1,
             value_text = ?2,
             unit_scale = COALESCE(?3, unit_scale),
             human_verified = ?4,
             check_status = ?5,
             check_note = ?6,
             updated_at = ?7
         WHERE id = ?8",
        params![
            new_value,
            format!("{:.2}", new_value),
            unit_scale.map(|u| u.trim()).filter(|u| !u.is_empty()),
            if verified { 1 } else { 0 },
            status,
            effective_note,
            now,
            metric_id,
        ],
    )?;
    if changed == 0 {
        return Err(anyhow!("未找到指标记录: {}", metric_id));
    }

    // Re-run accounting checks for other unlocked rows so linked identity alerts clear if resolved
    let _ = run_accounting_checks_detailed(conn, &company_id);

    conn.query_row(
        "SELECT id, company_id, metric_key, metric_label, fiscal_year, report_year,
                accounting_standard, currency, unit_scale, value_num, value_text,
                source_report_id, source_page, source_bbox_json, check_status, check_note,
                human_verified, updated_at
         FROM financial_metrics WHERE id = ?1",
        params![metric_id],
        row_to_metric,
    )
    .map_err(Into::into)
}

fn row_to_metric(r: &rusqlite::Row<'_>) -> rusqlite::Result<FinancialMetric> {
    let bbox_raw: Option<String> = r.get(13)?;
    Ok(FinancialMetric {
        id: r.get(0)?,
        company_id: r.get(1)?,
        metric_key: r.get(2)?,
        metric_label: r.get(3)?,
        fiscal_year: r.get(4)?,
        report_year: r.get(5)?,
        accounting_standard: r.get(6)?,
        currency: r.get(7)?,
        unit_scale: r.get(8)?,
        value_num: r.get(9)?,
        value_text: r.get(10)?,
        source_report_id: r.get(11)?,
        source_page: r.get(12)?,
        source_bbox: bbox_raw.map(|s| parse_bbox(Some(s))),
        check_status: r.get(14)?,
        check_note: r.get(15)?,
        human_verified: r.get::<_, i64>(16)? != 0,
        updated_at: r.get(17)?,
    })
}

pub fn list_all_metrics_for_company(
    conn: &Connection,
    company_id: &str,
) -> Result<Vec<FinancialMetric>> {
    let mut stmt = conn.prepare(
        "SELECT id, company_id, metric_key, metric_label, fiscal_year, report_year,
                accounting_standard, currency, unit_scale, value_num, value_text,
                source_report_id, source_page, source_bbox_json, check_status, check_note,
                human_verified, updated_at
         FROM financial_metrics
         WHERE company_id = ?1
         ORDER BY metric_key ASC, fiscal_year DESC, report_year ASC",
    )?;
    let all = stmt
        .query_map(params![company_id], row_to_metric)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(all)
}

/// Query financial metrics with restatement switching:
/// - `restated = true`: picks the latest `report_year` for each `(metric_key, fiscal_year)`
/// - `restated = false`: picks the original filing (`report_year == fiscal_year`), falling back to earliest `report_year`
pub fn query_metrics(
    conn: &Connection,
    company_id: &str,
    restated: bool,
) -> Result<Vec<FinancialMetric>> {
    let all = list_all_metrics_for_company(conn, company_id)?;

    let mut chosen: BTreeMap<(String, i32), FinancialMetric> = BTreeMap::new();
    for m in all {
        let key = (m.metric_key.clone(), m.fiscal_year);
        match chosen.get(&key) {
            None => {
                chosen.insert(key, m);
            }
            Some(existing) => {
                let replace = if restated {
                    m.report_year >= existing.report_year
                } else {
                    let m_is_orig = m.report_year == m.fiscal_year;
                    let ex_is_orig = existing.report_year == existing.fiscal_year;
                    if m_is_orig && !ex_is_orig {
                        true
                    } else if m_is_orig == ex_is_orig {
                        m.report_year < existing.report_year
                    } else {
                        false
                    }
                };
                if replace {
                    chosen.insert(key, m);
                }
            }
        }
    }

    let mut list: Vec<FinancialMetric> = chosen.into_values().collect();
    list.sort_by(|a, b| {
        metric_sort_order(&a.metric_key)
            .cmp(&metric_sort_order(&b.metric_key))
            .then_with(|| a.metric_key.cmp(&b.metric_key))
            .then_with(|| b.fiscal_year.cmp(&a.fiscal_year))
    });
    Ok(list)
}

pub fn metric_sort_order(key: &str) -> usize {
    match key {
        "revenue" => 1,
        "operating_cost" => 2,
        "gross_profit" => 3,
        "gross_margin" => 4,
        "operating_profit" => 5,
        "net_income_parent" => 6,
        "net_income_deducted" => 7,
        "net_income" => 8,
        "operating_cash_flow" => 9,
        "investing_cash_flow" => 10,
        "financing_cash_flow" => 11,
        "capex" => 12,
        "free_cash_flow" => 13,
        "total_assets" => 14,
        "current_assets" => 15,
        "cash_and_equivalents" => 16,
        "total_liabilities" => 17,
        "current_liabilities" => 18,
        "total_equity" => 19,
        "equity_parent" => 20,
        "cash_dividend_total" => 21,
        "dividend_per_share" => 22,
        "dividend_payout_ratio" => 23,
        "eps_basic" => 24,
        "eps_diluted" => 25,
        "roe" => 26,
        _ => 50,
    }
}

fn is_magnitude_checked_key(key: &str) -> bool {
    matches!(
        key,
        "revenue"
            | "net_income_parent"
            | "net_income"
            | "net_income_deducted"
            | "operating_cash_flow"
            | "total_assets"
            | "total_liabilities"
            | "total_equity"
            | "equity_parent"
    )
}

/// Strip previous automatic reconciliation prefix while keeping short provenance tag (e.g. L1/L2/L3).
fn strip_old_check_note(note: Option<&str>) -> Option<String> {
    let raw = note?.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.starts_with("资产负债表勾稽异常")
        || raw.starts_with("会计恒等式偏差")
        || raw.starts_with("跨年数量级突变")
        || raw.starts_with("数量级突变")
        || raw.starts_with("同年度量级异常")
        || raw.starts_with("分红与现金流预警")
        || raw.starts_with("股利支付率异常")
        || raw.starts_with("异常负值")
        || raw == "自动勾稽校验通过"
    {
        return None;
    }
    Some(raw.to_string())
}

/// Run full accounting reconciliation checks on stored metrics for a company:
/// 1. Balance sheet identity: `total_assets ≈ total_liabilities + total_equity` (within rounding tolerance)
/// 2. YoY magnitude jump (>=10x across consecutive years, catching unit scale mismatch)
/// 3. Same-year revenue vs net income scale sanity
/// 4. Dividend vs operating cash flow / net income / payout ratio sanity
/// 5. Basic sign sanity (`revenue < 0`, `total_assets <= 0`)
///
/// NEVER modifies any row locked with `human_verified = 1`.
pub fn run_accounting_checks_detailed(
    conn: &Connection,
    company_id: &str,
) -> Result<ReconciliationReport> {
    let all_metrics = list_all_metrics_for_company(conn, company_id)?;
    let human_verified_count = all_metrics.iter().filter(|m| m.human_verified).count();

    let mut issue_notes_by_id: HashMap<String, Vec<String>> = HashMap::new();
    let mut issues: Vec<ReconciliationIssue> = Vec::new();
    let mut severe_failed_pages_set: BTreeSet<i32> = BTreeSet::new();

    let mut add_issue = |m: &FinancialMetric, rule: &str, severity: &str, msg: String| {
        if m.human_verified {
            return;
        }
        if severity == "severe" {
            if let Some(p) = m.source_page {
                if p >= 1 {
                    severe_failed_pages_set.insert(p);
                }
            }
        }
        let notes = issue_notes_by_id.entry(m.id.clone()).or_default();
        if !notes.contains(&msg) {
            notes.push(msg.clone());
            issues.push(ReconciliationIssue {
                metric_id: m.id.clone(),
                metric_key: m.metric_key.clone(),
                metric_label: m.metric_label.clone(),
                fiscal_year: m.fiscal_year,
                report_year: m.report_year,
                source_page: m.source_page,
                rule: rule.to_string(),
                severity: severity.to_string(),
                message: msg,
            });
        }
    };

    // Rule 1: Balance sheet identity per (fiscal_year, report_year) snapshot
    let mut by_snapshot: BTreeMap<(i32, i32), BTreeMap<String, &FinancialMetric>> = BTreeMap::new();
    for m in &all_metrics {
        by_snapshot
            .entry((m.fiscal_year, m.report_year))
            .or_default()
            .insert(m.metric_key.clone(), m);
    }

    for ((fy, ry), map) in &by_snapshot {
        let eq_opt = map.get("total_equity").or_else(|| map.get("equity_parent"));
        if let (Some(assets), Some(liab), Some(eq)) =
            (map.get("total_assets"), map.get("total_liabilities"), eq_opt)
        {
            if let (Some((a_base, a_mult)), Some((l_base, _)), Some((e_base, _))) = (
                normalized_money(assets),
                normalized_money(liab),
                normalized_money(eq),
            ) {
                let sum_base = l_base + e_base;
                let diff = (a_base - sum_base).abs();
                let pct = if a_base.abs() > 1e-6 {
                    diff / a_base.abs() * 100.0
                } else {
                    100.0
                };
                // Allow rounding tolerance: max(0.5% of total assets, 2 units in the reported scale)
                let tol = (a_base.abs() * 0.005).max(a_mult * 2.0);
                if diff > tol {
                    let msg = format!(
                        "资产负债表勾稽异常({}年/报告期{}): 资产总计({}) ≠ 负债合计({}) + 所有者权益合计({})，差额 {}（偏差 {:.2}%）",
                        fy,
                        ry,
                        format_display_scaled(a_base, a_mult, &assets.unit_scale),
                        format_display_scaled(l_base, a_mult, &assets.unit_scale),
                        format_display_scaled(e_base, a_mult, &assets.unit_scale),
                        format_display_scaled(diff, a_mult, &assets.unit_scale),
                        pct
                    );
                    add_issue(assets, "balance_sheet_identity", "severe", msg.clone());
                    add_issue(liab, "balance_sheet_identity", "severe", msg.clone());
                    add_issue(eq, "balance_sheet_identity", "severe", msg);
                }
            }
        }
    }

    // Build latest-restated map for cross-year and cross-statement checks
    let restated = query_metrics(conn, company_id, true)?;
    let mut by_year: BTreeMap<i32, BTreeMap<String, &FinancialMetric>> = BTreeMap::new();
    for m in &restated {
        by_year
            .entry(m.fiscal_year)
            .or_default()
            .insert(m.metric_key.clone(), m);
    }
    let years: Vec<i32> = by_year.keys().copied().collect();

    // Rule 2: Balance sheet identity also checked on restated latest view (in case A/L/E came from different report_years)
    for &fy in &years {
        if let Some(map) = by_year.get(&fy) {
            let eq_opt = map.get("total_equity").or_else(|| map.get("equity_parent"));
            if let (Some(assets), Some(liab), Some(eq)) =
                (map.get("total_assets"), map.get("total_liabilities"), eq_opt)
            {
                if !(assets.report_year == liab.report_year && liab.report_year == eq.report_year) {
                    if let (Some((a_base, a_mult)), Some((l_base, _)), Some((e_base, _))) = (
                        normalized_money(assets),
                        normalized_money(liab),
                        normalized_money(eq),
                    ) {
                        let diff = (a_base - (l_base + e_base)).abs();
                        let pct = if a_base.abs() > 1e-6 {
                            diff / a_base.abs() * 100.0
                        } else {
                            100.0
                        };
                        let tol = (a_base.abs() * 0.005).max(a_mult * 2.0);
                        if diff > tol {
                            let msg = format!(
                                "资产负债表勾稽异常({}年重述口径): 资产总计({}) ≠ 负债合计({}) + 所有者权益合计({})，差额 {}（偏差 {:.2}%）",
                                fy,
                                format_display_scaled(a_base, a_mult, &assets.unit_scale),
                                format_display_scaled(l_base, a_mult, &assets.unit_scale),
                                format_display_scaled(e_base, a_mult, &assets.unit_scale),
                                format_display_scaled(diff, a_mult, &assets.unit_scale),
                                pct
                            );
                            add_issue(assets, "balance_sheet_identity", "severe", msg);
                        }
                    }
                }
            }
        }
    }

    // Rule 3: YoY magnitude jump (>=10x) catching unit mismatches (元/千元/万元/百万元/亿元)
    for w in years.windows(2) {
        let prev_fy = w[0];
        let curr_fy = w[1];
        if curr_fy != prev_fy + 1 {
            continue;
        }
        let (Some(prev_map), Some(curr_map)) = (by_year.get(&prev_fy), by_year.get(&curr_fy)) else {
            continue;
        };
        for (key, curr_m) in curr_map {
            if !is_magnitude_checked_key(key) {
                continue;
            }
            let Some(prev_m) = prev_map.get(key) else {
                continue;
            };
            if let (Some((c_base, _)), Some((p_base, _))) =
                (normalized_money(curr_m), normalized_money(prev_m))
            {
                if p_base.abs() > 1e-6 && c_base.abs() > 1e-6 {
                    let ratio = (c_base.abs() / p_base.abs()).max(p_base.abs() / c_base.abs());
                    if ratio >= 10.0 {
                        let msg = format!(
                            "跨年数量级突变（{}年与{}年相差 {:.1} 倍），疑似元/千元/万元/百万元/亿元单位错位，请核对原表",
                            curr_fy, prev_fy, ratio
                        );
                        add_issue(curr_m, "yoy_magnitude_jump", "severe", msg);
                    }
                }
            }
        }
    }

    // Rule 4 & 5: Same-year sanity, dividend vs operating cash flow / net income, and sign checks
    for (&fy, map) in &by_year {
        if let Some(rev) = map.get("revenue") {
            if let Some(v) = rev.value_num {
                if v < 0.0 {
                    add_issue(
                        rev,
                        "sign_sanity",
                        "warning",
                        format!("异常负值: {}年营业收入为 {:.2}{}，请核对原表符号", fy, v, rev.unit_scale),
                    );
                }
            }
        }
        if let Some(assets) = map.get("total_assets") {
            if let Some(v) = assets.value_num {
                if v <= 0.0 {
                    add_issue(
                        assets,
                        "sign_sanity",
                        "severe",
                        format!("异常负值: {}年总资产为 {:.2}{}，请核对原表", fy, v, assets.unit_scale),
                    );
                }
            }
        }

        if let (Some(rev), Some(ni)) = (
            map.get("revenue"),
            map.get("net_income_parent").or_else(|| map.get("net_income")),
        ) {
            if let (Some((r_base, _)), Some((n_base, _))) =
                (normalized_money(rev), normalized_money(ni))
            {
                if r_base > 0.0 && n_base.abs() > r_base * 5.0 {
                    add_issue(
                        ni,
                        "profit_revenue_scale",
                        "severe",
                        format!(
                            "同年度量级异常: {}年净利润绝对值显著超过营业收入的5倍，疑似单位错位",
                            fy
                        ),
                    );
                }
            }
        }

        if let Some(div) = map.get("cash_dividend_total") {
            if let Some((d_base, d_mult)) = normalized_money(div) {
                if d_base > 0.0 {
                    if let Some(ocf) = map.get("operating_cash_flow") {
                        if let Some((o_base, _)) = normalized_money(ocf) {
                            if o_base <= 0.0 {
                                add_issue(
                                    div,
                                    "dividend_cashflow_sanity",
                                    "warning",
                                    format!(
                                        "分红与现金流预警: {}年经营现金流为负({})，但现金分红达 {}，请核对分红可持续性",
                                        fy,
                                        format_display_scaled(o_base, d_mult, &div.unit_scale),
                                        format_display_scaled(d_base, d_mult, &div.unit_scale)
                                    ),
                                );
                            } else if d_base > o_base * 2.5 {
                                add_issue(
                                    div,
                                    "dividend_cashflow_sanity",
                                    "warning",
                                    format!(
                                        "分红与现金流预警: {}年现金分红总额({})超过经营现金流净额({})的2.5倍，请核对单位或特别分红",
                                        fy,
                                        format_display_scaled(d_base, d_mult, &div.unit_scale),
                                        format_display_scaled(o_base, d_mult, &div.unit_scale)
                                    ),
                                );
                            }
                        }
                    }
                    if let Some(ni) = map.get("net_income_parent").or_else(|| map.get("net_income"))
                    {
                        if let Some((n_base, _)) = normalized_money(ni) {
                            if n_base > 0.0 && d_base > n_base * 2.5 {
                                add_issue(
                                    div,
                                    "dividend_payout_sanity",
                                    "warning",
                                    format!(
                                        "分红与现金流预警: {}年现金分红总额({})超过归母净利润({})的2.5倍，请核对原表",
                                        fy,
                                        format_display_scaled(d_base, d_mult, &div.unit_scale),
                                        format_display_scaled(n_base, d_mult, &div.unit_scale)
                                    ),
                                );
                            }
                        }
                    }
                }
            }
        }

        if let Some(payout) = map.get("dividend_payout_ratio") {
            if let Some(v) = payout.value_num {
                if v < 0.0 || v > 200.0 {
                    add_issue(
                        payout,
                        "dividend_payout_sanity",
                        "warning",
                        format!(
                            "股利支付率异常: {}年股利支付率({:.1}%)超出合理区间(0%-200%)，请核对原表",
                            fy, v
                        ),
                    );
                }
            }
        }
    }

    // Persist updated check statuses ONLY for unlocked rows (`human_verified = 0`)
    let mut auto_passed_count = 0usize;
    let mut warning_count = 0usize;
    let tx = conn.unchecked_transaction()?;
    for m in &all_metrics {
        if m.human_verified {
            continue;
        }
        if let Some(notes) = issue_notes_by_id.get(&m.id) {
            let joined = notes.join("；");
            tx.execute(
                "UPDATE financial_metrics
                 SET check_status = 'warning_reconcile',
                     check_note = ?1
                 WHERE id = ?2 AND human_verified = 0",
                params![joined, m.id],
            )?;
            warning_count += 1;
        } else {
            let preserved_note =
                strip_old_check_note(m.check_note.as_deref()).unwrap_or_else(|| "自动勾稽校验通过".to_string());
            tx.execute(
                "UPDATE financial_metrics
                 SET check_status = 'auto_passed',
                     check_note = ?1
                 WHERE id = ?2 AND human_verified = 0",
                params![preserved_note, m.id],
            )?;
            auto_passed_count += 1;
        }
    }
    tx.commit()?;

    Ok(ReconciliationReport {
        checked_count: all_metrics.len(),
        auto_passed_count,
        warning_count,
        human_verified_count,
        severe_failed_pages: severe_failed_pages_set.into_iter().collect(),
        issues,
    })
}

/// Backward-compatible wrapper returning the number of flagged warnings.
pub fn run_accounting_checks(conn: &Connection, company_id: &str) -> Result<usize> {
    let report = run_accounting_checks_detailed(conn, company_id)?;
    Ok(report.warning_count)
}

/// Deterministic L1 regex extractor for core Section 2 A-share summary tables.
/// Works 100% offline with no API key required.
pub fn extract_basic_metrics_from_chunks(
    conn: &Connection,
    company_id: &str,
    report_id: &str,
    report_year: i32,
    chunks: &[(i32, String, BBox)],
) -> Result<usize> {
    let patterns = [
        ("revenue", "营业收入", "元", r"营业收入\s+([\d,]+\.\d{2})"),
        (
            "net_income_parent",
            "归母净利润",
            "元",
            r"归属于上市公司股东的净利润\s+(-?[\d,]+\.\d{2})",
        ),
        (
            "net_income_deducted",
            "扣非归母净利润",
            "元",
            r"归属于上市公司股东的扣除非经常性损益的净利润\s+(-?[\d,]+\.\d{2})",
        ),
        (
            "operating_cash_flow",
            "经营现金流净额",
            "元",
            r"经营活动产生的现金流量净额\s+(-?[\d,]+\.\d{2})",
        ),
        (
            "total_equity",
            "归母净资产",
            "元",
            r"归属于上市公司股东的净资产\s+(-?[\d,]+\.\d{2})",
        ),
        ("total_assets", "总资产", "元", r"总资产\s+([\d,]+\.\d{2})"),
        (
            "eps_basic",
            "基本每股收益",
            "元/股",
            r"基本每股收益（元／股）\s+(-?[\d,]+\.\d{2})",
        ),
    ];

    let mut saved = 0usize;
    let now = Utc::now().to_rfc3339();
    for (key, label, unit, pat) in patterns {
        let Ok(re) = Regex::new(pat) else { continue };
        for (page, content, bbox) in chunks {
            let compact = content.replace('\n', " ");
            if let Some(caps) = re.captures(&compact) {
                let raw = caps.get(1).unwrap().as_str().replace(',', "");
                let Ok(val) = raw.parse::<f64>() else { continue };
                let m = FinancialMetric {
                    id: format!("met-{}-{}-{}-{}", company_id, key, report_year, report_year),
                    company_id: company_id.to_string(),
                    metric_key: key.to_string(),
                    metric_label: label.to_string(),
                    fiscal_year: report_year,
                    report_year,
                    accounting_standard: "CAS".to_string(),
                    currency: "CNY".to_string(),
                    unit_scale: unit.to_string(),
                    value_num: Some(val),
                    value_text: Some(format!("{:.2}", val)),
                    source_report_id: Some(report_id.to_string()),
                    source_page: Some(*page),
                    source_bbox: Some(bbox.clone()),
                    check_status: "auto_passed".to_string(),
                    check_note: Some("L1 规则自动抽取，建议点击页码核对原表".to_string()),
                    human_verified: false,
                    updated_at: now.clone(),
                };
                if upsert_metric(conn, &m, false)? {
                    saved += 1;
                }
                break;
            }
        }
    }
    let _ = run_accounting_checks_detailed(conn, company_id);
    Ok(saved)
}
