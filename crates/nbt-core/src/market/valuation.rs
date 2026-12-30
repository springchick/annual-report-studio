use crate::db::get_company_by_id;
use crate::models::{
    DividendEvent, DividendFormulaBreakdown, MetricValuationSummary, QuantileBands,
    ValuationDashboard, ValuationLight, ValuationPoint,
};
use anyhow::{anyhow, Result};
use chrono::{Datelike, Duration, NaiveDate, Utc};
use rusqlite::{params, Connection};
use std::collections::BTreeMap;

fn quantile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let pos = q.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

pub fn compute_metric_summary(values: &[f64], current: Option<f64>) -> MetricValuationSummary {
    let mut pos: Vec<f64> = values
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .collect();
    pos.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    if pos.is_empty() {
        let light = ValuationLight::Unknown;
        return MetricValuationSummary {
            current,
            percentile: None,
            light,
            light_label: light.label_zh().to_string(),
            bands: None,
        };
    }

    let bands = QuantileBands {
        p10: quantile(&pos, 0.10),
        p30: quantile(&pos, 0.30),
        p50: quantile(&pos, 0.50),
        p70: quantile(&pos, 0.70),
        p90: quantile(&pos, 0.90),
        min: pos[0],
        max: pos[pos.len() - 1],
        sample_count: pos.len(),
    };

    let percentile = current
        .filter(|c| c.is_finite() && *c > 0.0)
        .map(|c| {
            let le = pos.iter().filter(|&&v| v <= c).count();
            ((le as f64 / pos.len() as f64) * 100.0).clamp(0.0, 100.0)
        });
    let light = ValuationLight::from_percentile(percentile);

    MetricValuationSummary {
        current,
        percentile,
        light,
        light_label: light.label_zh().to_string(),
        bands: Some(bands),
    }
}

pub fn resample_series(points: &[ValuationPoint], period: &str) -> Vec<ValuationPoint> {
    if period == "day" || points.is_empty() {
        return points.to_vec();
    }
    let mut buckets: BTreeMap<String, ValuationPoint> = BTreeMap::new();
    for p in points {
        let key = if let Ok(d) = NaiveDate::parse_from_str(&p.trade_date, "%Y-%m-%d") {
            match period {
                "week" => {
                    let iso = d.iso_week();
                    format!("{}-W{:02}", iso.year(), iso.week())
                }
                "month" => format!("{}-{:02}", d.year(), d.month()),
                "quarter" => format!("{}-Q{}", d.year(), (d.month() - 1) / 3 + 1),
                "year" => format!("{}", d.year()),
                _ => p.trade_date.clone(),
            }
        } else {
            p.trade_date.clone()
        };
        buckets.insert(key, p.clone());
    }
    buckets.into_values().collect()
}

pub fn is_implemented_dividend(ev: &DividendEvent) -> bool {
    let valid_dps = ev.per_share_rmb.unwrap_or(0.0) > 0.0;
    let implemented = ev.assign_progress.contains("实施") || ev.ex_dividend_date.is_some();
    valid_dps && implemented
}

/// Static dividend yield = sum of implemented cash DPS for the latest complete fiscal year / current price.
pub fn compute_static_dividend_yield(
    events: &[DividendEvent],
    current_price: Option<f64>,
) -> DividendFormulaBreakdown {
    let mut full_year_candidates: Vec<i32> = events
        .iter()
        .filter(|e| is_implemented_dividend(e) && e.report_date.ends_with("-12-31"))
        .map(|e| e.fiscal_year)
        .collect();
    full_year_candidates.sort_unstable();
    full_year_candidates.dedup();
    let latest_fy = full_year_candidates.into_iter().last();

    let included: Vec<DividendEvent> = match latest_fy {
        Some(fy) => events
            .iter()
            .filter(|e| is_implemented_dividend(e) && e.fiscal_year == fy)
            .cloned()
            .collect(),
        None => Vec::new(),
    };
    let numerator_dps: f64 = included.iter().filter_map(|e| e.per_share_rmb).sum();

    let yield_pct = current_price
        .filter(|p| *p > 0.0 && numerator_dps > 0.0)
        .map(|p| (numerator_dps / p) * 100.0);

    let formula_text = match (latest_fy, current_price) {
        (Some(fy), Some(price)) if price > 0.0 && numerator_dps > 0.0 => format!(
            "{}年已实施每股分红合计 {:.4} 元 ÷ 当前股价 {:.2} 元 = {:.2}%",
            fy,
            numerator_dps,
            price,
            (numerator_dps / price) * 100.0
        ),
        (Some(fy), _) => format!("{}年已实施每股分红合计 {:.4} 元（待获取最新股价）", fy, numerator_dps),
        _ => "暂无已实施的完整财年现金分红记录".to_string(),
    };

    DividendFormulaBreakdown {
        yield_type: "static".to_string(),
        yield_pct,
        numerator_dps,
        denominator_price: current_price,
        formula_text,
        window_label: latest_fy
            .map(|fy| format!("{} 完整财年", fy))
            .unwrap_or_else(|| "无完整财年".to_string()),
        fiscal_year: latest_fy,
        included_events: included,
    }
}

/// TTM dividend yield = sum of implemented cash DPS with ex-dividend date in (as_of - 365d, as_of] / current price.
pub fn compute_ttm_dividend_yield(
    events: &[DividendEvent],
    current_price: Option<f64>,
    as_of: NaiveDate,
) -> DividendFormulaBreakdown {
    let start = as_of - Duration::days(365);
    let included: Vec<DividendEvent> = events
        .iter()
        .filter(|e| {
            if !is_implemented_dividend(e) {
                return false;
            }
            let Some(ex_str) = e.ex_dividend_date.as_deref() else {
                return false;
            };
            let Ok(ex_date) = NaiveDate::parse_from_str(ex_str, "%Y-%m-%d") else {
                return false;
            };
            ex_date > start && ex_date <= as_of
        })
        .cloned()
        .collect();

    let numerator_dps: f64 = included.iter().filter_map(|e| e.per_share_rmb).sum();
    let yield_pct = current_price
        .filter(|p| *p > 0.0 && numerator_dps > 0.0)
        .map(|p| (numerator_dps / p) * 100.0);

    let formula_text = match current_price {
        Some(price) if price > 0.0 && numerator_dps > 0.0 => format!(
            "近12个月已除权每股分红合计 {:.4} 元（{}笔）÷ 当前股价 {:.2} 元 = {:.2}%",
            numerator_dps,
            included.len(),
            price,
            (numerator_dps / price) * 100.0
        ),
        Some(price) if price > 0.0 => format!("近12个月（{} 至 {}）无已除权现金分红", start, as_of),
        _ => "待获取最新股价以计算 TTM 股息率".to_string(),
    };

    DividendFormulaBreakdown {
        yield_type: "ttm".to_string(),
        yield_pct,
        numerator_dps,
        denominator_price: current_price,
        formula_text,
        window_label: format!("{} ~ {}", start, as_of),
        fiscal_year: None,
        included_events: included,
    }
}

pub fn load_valuation_points(conn: &Connection, company_id: &str) -> Result<Vec<ValuationPoint>> {
    let mut stmt = conn.prepare(
        "SELECT trade_date, close_price, pe_ttm, pb_mrq, total_market_cap
         FROM valuation_daily
         WHERE company_id = ?1
         ORDER BY trade_date ASC",
    )?;
    let rows = stmt.query_map(params![company_id], |r| {
        Ok(ValuationPoint {
            trade_date: r.get(0)?,
            close_price: r.get(1)?,
            pe_ttm: r.get(2)?,
            pb_mrq: r.get(3)?,
            total_market_cap: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn load_dividend_events(conn: &Connection, company_id: &str) -> Result<Vec<DividendEvent>> {
    let mut stmt = conn.prepare(
        "SELECT id, company_id, report_date, fiscal_year, plan_profile,
                pretax_bonus_per_10, per_share_rmb, ex_dividend_date,
                equity_record_date, plan_notice_date, assign_progress
         FROM dividend_events
         WHERE company_id = ?1
         ORDER BY report_date DESC, ex_dividend_date DESC",
    )?;
    let rows = stmt.query_map(params![company_id], |r| {
        Ok(DividendEvent {
            id: r.get(0)?,
            company_id: r.get(1)?,
            report_date: r.get(2)?,
            fiscal_year: r.get(3)?,
            plan_profile: r.get(4)?,
            pretax_bonus_per_10: r.get(5)?,
            per_share_rmb: r.get(6)?,
            ex_dividend_date: r.get(7)?,
            equity_record_date: r.get(8)?,
            plan_notice_date: r.get(9)?,
            assign_progress: r.get(10)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn filter_window(points: &[ValuationPoint], window: &str, as_of: NaiveDate) -> Vec<ValuationPoint> {
    let cutoff = match window {
        "3y" => Some(as_of - Duration::days(365 * 3)),
        "5y" => Some(as_of - Duration::days(365 * 5)),
        "10y" => Some(as_of - Duration::days(365 * 10)),
        _ => None,
    };
    let Some(c) = cutoff else {
        return points.to_vec();
    };
    let cutoff_str = c.format("%Y-%m-%d").to_string();
    points
        .iter()
        .filter(|p| p.trade_date >= cutoff_str)
        .cloned()
        .collect()
}

pub fn build_valuation_dashboard(
    conn: &Connection,
    company_id: &str,
    window: &str,
    period: &str,
    from_cache: bool,
    warning: Option<String>,
) -> Result<ValuationDashboard> {
    let company = get_company_by_id(conn, company_id)?
        .ok_or_else(|| anyhow!("公司不存在: {}", company_id))?;
    let all_points = load_valuation_points(conn, company_id)?;
    let dividends = load_dividend_events(conn, company_id)?;

    let as_of = all_points
        .last()
        .and_then(|p| NaiveDate::parse_from_str(&p.trade_date, "%Y-%m-%d").ok())
        .unwrap_or_else(|| Utc::now().date_naive());

    let windowed = filter_window(&all_points, window, as_of);
    let pe_vals: Vec<f64> = windowed.iter().filter_map(|p| p.pe_ttm).collect();
    let pb_vals: Vec<f64> = windowed.iter().filter_map(|p| p.pb_mrq).collect();

    let cur_price = company
        .latest_price
        .or_else(|| all_points.last().and_then(|p| p.close_price));
    let cur_pe = company
        .latest_pe_ttm
        .or_else(|| all_points.last().and_then(|p| p.pe_ttm));
    let cur_pb = company
        .latest_pb_mrq
        .or_else(|| all_points.last().and_then(|p| p.pb_mrq));

    let pe_summary = compute_metric_summary(&pe_vals, cur_pe);
    let pb_summary = compute_metric_summary(&pb_vals, cur_pb);
    let static_dividend = compute_static_dividend_yield(&dividends, cur_price);
    let ttm_dividend = compute_ttm_dividend_yield(&dividends, cur_price, as_of);
    let series = resample_series(&windowed, period);

    Ok(ValuationDashboard {
        company,
        window: window.to_string(),
        period: period.to_string(),
        as_of_date: as_of.format("%Y-%m-%d").to_string(),
        from_cache,
        warning,
        pe_summary,
        pb_summary,
        static_dividend,
        ttm_dividend,
        series,
        dividends,
    })
}
