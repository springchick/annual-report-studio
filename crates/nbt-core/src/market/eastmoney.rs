use crate::models::{DividendEvent, ValuationPoint};
use anyhow::{anyhow, Context, Result};
use reqwest::Client;
use rusqlite::{params, Connection};
use serde_json::Value;

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

fn client() -> Result<Client> {
    Client::builder()
        .user_agent(USER_AGENT)
        .http1_only()
        .timeout(std::time::Duration::from_secs(18))
        .build()
        .context("build eastmoney client")
}

fn eastmoney_secid(code: &str) -> String {
    let c = code.trim();
    if c.starts_with('6') || c.starts_with('9') && !c.starts_with("92") {
        format!("1.{}", c)
    } else {
        format!("0.{}", c)
    }
}

fn parse_opt_f64(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() || t == "-" {
                None
            } else {
                t.parse::<f64>().ok()
            }
        }
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct RealtimeQuote {
    pub code: String,
    pub name: Option<String>,
    pub price: Option<f64>,
    pub pe_ttm: Option<f64>,
    pub pb_mrq: Option<f64>,
    pub total_market_cap: Option<f64>,
}

pub async fn fetch_realtime_quote(code: &str) -> Result<RealtimeQuote> {
    let secid = eastmoney_secid(code);
    let url = format!(
        "https://push2.eastmoney.com/api/qt/stock/get?secid={}&fields=f57,f58,f43,f44,f45,f46,f60,f116,f117,f162,f167,f173,f84,f85",
        secid
    );
    let http = client()?;
    let mut last_err = None;
    let mut json_opt = None;
    for attempt in 0..3 {
        match http
            .get(&url)
            .header("Connection", "close")
            .header("Referer", "https://quote.eastmoney.com/")
            .send()
            .await
        {
            Ok(resp) => match resp.error_for_status() {
                Ok(ok) => match ok.json::<Value>().await {
                    Ok(v) => {
                        json_opt = Some(v);
                        break;
                    }
                    Err(e) => last_err = Some(anyhow!("parse eastmoney quote json: {}", e)),
                },
                Err(e) => last_err = Some(anyhow!("eastmoney quote status: {}", e)),
            },
            Err(e) => last_err = Some(anyhow!("fetch eastmoney realtime quote: {}", e)),
        }
        if attempt < 2 {
            tokio::time::sleep(std::time::Duration::from_millis(500 * (attempt as u64 + 1))).await;
        }
    }
    let json = json_opt.ok_or_else(|| last_err.unwrap_or_else(|| anyhow!("eastmoney quote failed")))?;

    let data = json
        .get("data")
        .filter(|v| !v.is_null())
        .ok_or_else(|| anyhow!("东方财富实时行情返回空数据: {}", code))?;

    let price = parse_opt_f64(data.get("f43")).map(|p| p / 100.0).filter(|p| *p > 0.0);
    let pe_ttm = parse_opt_f64(data.get("f162")).map(|p| p / 100.0);
    let pb_mrq = parse_opt_f64(data.get("f167")).map(|p| p / 100.0);
    let total_market_cap = parse_opt_f64(data.get("f116"));
    let name = data.get("f58").and_then(|v| v.as_str()).map(|s| s.to_string());

    Ok(RealtimeQuote {
        code: code.to_string(),
        name,
        price,
        pe_ttm,
        pb_mrq,
        total_market_cap,
    })
}

pub async fn fetch_valuation_history(code: &str, max_pages: usize) -> Result<Vec<ValuationPoint>> {
    let http = client()?;
    let mut all = Vec::new();
    for page in 1..=max_pages {
        let url = format!(
            "https://datacenter-web.eastmoney.com/api/data/v1/get?reportName=RPT_VALUEANALYSIS_DET&columns=SECURITY_CODE,TRADE_DATE,PE_TTM,PB_MRQ,CLOSE_PRICE,TOTAL_MARKET_CAP&filter=(SECURITY_CODE%3D%22{}%22)&pageNumber={}&pageSize=500&sortTypes=-1&sortColumns=TRADE_DATE",
            code.trim(),
            page
        );
        let json: Value = http
            .get(&url)
            .send()
            .await
            .context("fetch eastmoney valuation history")?
            .error_for_status()?
            .json()
            .await
            .context("parse eastmoney valuation history json")?;

        let Some(rows) = json
            .pointer("/result/data")
            .and_then(|v| v.as_array())
        else {
            break;
        };
        if rows.is_empty() {
            break;
        }
        let len = rows.len();
        for row in rows {
            let Some(date_raw) = row.get("TRADE_DATE").and_then(|v| v.as_str()) else {
                continue;
            };
            let trade_date = date_raw.chars().take(10).collect::<String>();
            if trade_date.len() != 10 {
                continue;
            }
            all.push(ValuationPoint {
                trade_date,
                close_price: parse_opt_f64(row.get("CLOSE_PRICE")),
                pe_ttm: parse_opt_f64(row.get("PE_TTM")),
                pb_mrq: parse_opt_f64(row.get("PB_MRQ")),
                total_market_cap: parse_opt_f64(row.get("TOTAL_MARKET_CAP")),
            });
        }
        if len < 500 {
            break;
        }
    }
    all.sort_by(|a, b| a.trade_date.cmp(&b.trade_date));
    Ok(all)
}

pub fn save_valuation_history(
    conn: &Connection,
    company_id: &str,
    rows: &[ValuationPoint],
) -> Result<usize> {
    let tx = conn.unchecked_transaction()?;
    for row in rows {
        tx.execute(
            "INSERT INTO valuation_daily (company_id, trade_date, close_price, pe_ttm, pb_mrq, total_market_cap)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(company_id, trade_date) DO UPDATE SET
                close_price = excluded.close_price,
                pe_ttm = excluded.pe_ttm,
                pb_mrq = excluded.pb_mrq,
                total_market_cap = excluded.total_market_cap",
            params![
                company_id,
                row.trade_date,
                row.close_price,
                row.pe_ttm,
                row.pb_mrq,
                row.total_market_cap,
            ],
        )?;
    }
    tx.commit()?;
    Ok(rows.len())
}

fn take_date_prefix(v: Option<&Value>) -> Option<String> {
    v.and_then(|x| x.as_str())
        .map(|s| s.chars().take(10).collect::<String>())
        .filter(|s| s.len() == 10)
}

pub async fn fetch_dividend_history(company_id: &str, code: &str) -> Result<Vec<DividendEvent>> {
    let url = format!(
        "https://datacenter-web.eastmoney.com/api/data/v1/get?reportName=RPT_SHAREBONUS_DET&columns=SECURITY_CODE,SECURITY_NAME_ABBR,REPORT_DATE,IMPL_PLAN_PROFILE,PRETAX_BONUS_RMB,EX_DIVIDEND_DATE,EQUITY_RECORD_DATE,PLAN_NOTICE_DATE,ASSIGN_PROGRESS&filter=(SECURITY_CODE%3D%22{}%22)&pageNumber=1&pageSize=100&sortTypes=-1&sortColumns=REPORT_DATE",
        code.trim()
    );
    let json: Value = client()?
        .get(&url)
        .send()
        .await
        .context("fetch eastmoney dividends")?
        .error_for_status()?
        .json()
        .await
        .context("parse eastmoney dividends json")?;

    let rows = json
        .pointer("/result/data")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut out = Vec::new();
    for (idx, row) in rows.into_iter().enumerate() {
        let Some(report_date) = take_date_prefix(row.get("REPORT_DATE")) else {
            continue;
        };
        let fiscal_year = report_date[..4].parse::<i32>().unwrap_or(0);
        let plan_profile = row
            .get("IMPL_PLAN_PROFILE")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if plan_profile.is_empty() {
            continue;
        }
        let pretax_bonus_per_10 = parse_opt_f64(row.get("PRETAX_BONUS_RMB"));
        let per_share_rmb = pretax_bonus_per_10.map(|v| v / 10.0);
        let assign_progress = row
            .get("ASSIGN_PROGRESS")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        out.push(DividendEvent {
            id: format!("div-{}-{}-{}", code, report_date, idx),
            company_id: company_id.to_string(),
            report_date,
            fiscal_year,
            plan_profile,
            pretax_bonus_per_10,
            per_share_rmb,
            ex_dividend_date: take_date_prefix(row.get("EX_DIVIDEND_DATE")),
            equity_record_date: take_date_prefix(row.get("EQUITY_RECORD_DATE")),
            plan_notice_date: take_date_prefix(row.get("PLAN_NOTICE_DATE")),
            assign_progress,
        });
    }
    Ok(out)
}

pub fn save_dividend_history(
    conn: &Connection,
    company_id: &str,
    events: &[DividendEvent],
) -> Result<usize> {
    let tx = conn.unchecked_transaction()?;
    for ev in events {
        tx.execute(
            "INSERT INTO dividend_events (
                id, company_id, report_date, fiscal_year, plan_profile,
                pretax_bonus_per_10, per_share_rmb, ex_dividend_date,
                equity_record_date, plan_notice_date, assign_progress
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
            ON CONFLICT(company_id, report_date, plan_profile) DO UPDATE SET
                pretax_bonus_per_10 = excluded.pretax_bonus_per_10,
                per_share_rmb = excluded.per_share_rmb,
                ex_dividend_date = excluded.ex_dividend_date,
                equity_record_date = excluded.equity_record_date,
                plan_notice_date = excluded.plan_notice_date,
                assign_progress = excluded.assign_progress",
            params![
                ev.id,
                company_id,
                ev.report_date,
                ev.fiscal_year,
                ev.plan_profile,
                ev.pretax_bonus_per_10,
                ev.per_share_rmb,
                ev.ex_dividend_date,
                ev.equity_record_date,
                ev.plan_notice_date,
                ev.assign_progress,
            ],
        )?;
    }
    tx.commit()?;
    Ok(events.len())
}
