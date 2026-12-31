use crate::db::{get_company_by_code, infer_a_market, make_company_id, upsert_company};
use crate::models::{CninfoReportCandidate, Company, MajorEvent};
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use futures_util::StreamExt;
use regex::Regex;
use reqwest::Client;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;
use tokio::io::AsyncWriteExt;

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

pub fn http_client() -> Result<Client> {
    Client::builder()
        .user_agent(USER_AGENT)
        .timeout(std::time::Duration::from_secs(25))
        .build()
        .context("build reqwest client")
}

#[derive(Debug, Deserialize)]
struct StockListResp {
    #[serde(rename = "stockList")]
    stock_list: Vec<StockListItem>,
}

#[derive(Debug, Deserialize)]
struct StockListItem {
    code: String,
    pinyin: Option<String>,
    #[serde(rename = "orgId")]
    org_id: Option<String>,
    zwjc: Option<String>,
    category: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CninfoQueryResp {
    announcements: Option<Vec<CninfoAnnouncement>>,
}

#[derive(Debug, Deserialize)]
struct CninfoAnnouncement {
    #[serde(rename = "announcementId")]
    announcement_id: String,
    #[serde(rename = "announcementTitle")]
    announcement_title: String,
    #[serde(rename = "adjunctUrl")]
    adjunct_url: Option<String>,
    #[serde(rename = "announcementTime")]
    announcement_time: Option<i64>,
}

pub fn builtin_popular_stocks() -> Vec<(&'static str, &'static str, &'static str, &'static str)> {
    vec![
        ("600519", "贵州茅台", "gzmt", "gssh0600519"),
        ("000858", "五粮液", "wly", "gssz0000858"),
        ("600036", "招商银行", "zsyh", "gssh0600036"),
        ("601318", "中国平安", "zgpa", "9900002221"),
        ("600900", "长江电力", "cjdl", "gssh0600900"),
        ("000333", "美的集团", "mdjt", "9900005965"),
        ("601088", "中国神华", "zgsh", "9900003701"),
        ("300750", "宁德时代", "ndsd", "GD165627"),
        ("002594", "比亚迪", "byd", "gshk0001211"),
        ("600887", "伊利股份", "ylgf", "gssh0600887"),
        ("601899", "紫金矿业", "zjky", "9900004143"),
        ("000651", "格力电器", "gldq", "gssz0000651"),
        ("600276", "恒瑞医药", "hryy", "gssh0600276"),
        ("603288", "海天味业", "htwy", "9900023228"),
        ("601398", "工商银行", "gsyh", "jjxt0000019"),
        ("601288", "农业银行", "nyyh", "jjxt0000020"),
        ("000001", "平安银行", "payh", "gssz0000001"),
        ("600030", "中信证券", "zxzq", "gssh0600030"),
        ("601888", "中国中免", "zgzm", "9900008313"),
        ("002415", "海康威视", "hkws", "9900012688"),
    ]
}

/// Repair any previously seeded popular stocks that carried guessed `gssh/gssz` orgIds
/// (e.g. Zijin Mining 601899 had `gssh0601899` instead of CNINFO's real `9900004143`).
pub fn repair_builtin_org_ids(conn: &Connection) -> Result<usize> {
    let mut repaired = 0usize;
    for (code, _name, _pinyin, real_org_id) in builtin_popular_stocks() {
        let changed = conn.execute(
            "UPDATE companies SET org_id = ?1 WHERE code = ?2 AND (org_id IS NULL OR org_id != ?1)",
            params![real_org_id, code],
        )?;
        repaired += changed;
    }
    Ok(repaired)
}

pub fn seed_popular_stocks_if_empty(conn: &Connection) -> Result<()> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM companies", [], |r| r.get(0))?;
    if count > 0 {
        let _ = repair_builtin_org_ids(conn);
        return Ok(());
    }
    let now = Utc::now().to_rfc3339();
    for (code, name, pinyin, org_id) in builtin_popular_stocks() {
        let market = infer_a_market(code);
        let c = Company {
            id: make_company_id(market, code),
            market: market.to_string(),
            code: code.to_string(),
            name: name.to_string(),
            pinyin: pinyin.to_string(),
            org_id: Some(org_id.to_string()),
            industry: None,
            currency: "CNY".to_string(),
            accounting_standard: "CAS".to_string(),
            in_watchlist: false,
            latest_price: None,
            latest_pe_ttm: None,
            latest_pb_mrq: None,
            total_market_cap: None,
            updated_at: now.clone(),
        };
        upsert_company(conn, &c)?;
    }
    Ok(())
}

pub async fn fetch_cninfo_stock_list_online() -> Result<Vec<(String, String, String, Option<String>)>> {
    let client = http_client()?;
    let resp: StockListResp = client
        .get("https://www.cninfo.com.cn/new/data/szse_stock.json")
        .send()
        .await
        .context("fetch cninfo szse_stock.json")?
        .error_for_status()?
        .json()
        .await
        .context("parse cninfo stock list json")?;

    let mut items = Vec::new();
    for item in resp.stock_list {
        if let Some(cat) = &item.category {
            if !cat.contains("A股") {
                continue;
            }
        }
        let code = item.code.trim().to_string();
        let Some(name) = item.zwjc.map(|s| s.trim().to_string()) else {
            continue;
        };
        if code.is_empty() || name.is_empty() {
            continue;
        }
        let pinyin = item.pinyin.unwrap_or_default().to_lowercase();
        items.push((code, name, pinyin, item.org_id));
    }
    Ok(items)
}

pub fn save_cninfo_stock_list(
    conn: &Connection,
    items: &[(String, String, String, Option<String>)],
) -> Result<usize> {
    let now = Utc::now().to_rfc3339();
    let tx = conn.unchecked_transaction()?;
    for (code, name, pinyin, org_id) in items {
        let market = infer_a_market(code);
        let id = make_company_id(market, code);
        tx.execute(
            "INSERT INTO companies (
                id, market, code, name, pinyin, org_id, currency, accounting_standard,
                in_watchlist, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'CNY', 'CAS', 0, ?7)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                pinyin = excluded.pinyin,
                org_id = COALESCE(excluded.org_id, companies.org_id)",
            params![id, market, code, name, pinyin, org_id, now],
        )?;
    }
    tx.commit()?;
    Ok(items.len())
}

pub async fn sync_cninfo_stock_list(conn: &Connection) -> Result<usize> {
    let items = fetch_cninfo_stock_list_online().await?;
    save_cninfo_stock_list(conn, &items)
}

pub fn search_stocks_local(conn: &Connection, query: &str, limit: usize) -> Result<Vec<Company>> {
    seed_popular_stocks_if_empty(conn)?;
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        let mut stmt = conn.prepare(
            "SELECT id, market, code, name, pinyin, org_id, industry, currency, accounting_standard,
                    in_watchlist, latest_price, latest_pe_ttm, latest_pb_mrq, total_market_cap, updated_at
             FROM companies
             ORDER BY in_watchlist DESC, code ASC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(Company {
                id: r.get(0)?,
                market: r.get(1)?,
                code: r.get(2)?,
                name: r.get(3)?,
                pinyin: r.get(4)?,
                org_id: r.get(5)?,
                industry: r.get(6)?,
                currency: r.get(7)?,
                accounting_standard: r.get(8)?,
                in_watchlist: r.get::<_, i64>(9)? != 0,
                latest_price: r.get(10)?,
                latest_pe_ttm: r.get(11)?,
                latest_pb_mrq: r.get(12)?,
                total_market_cap: r.get(13)?,
                updated_at: r.get(14)?,
            })
        })?;
        return Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?);
    }

    let like = format!("%{}%", q);
    let prefix = format!("{}%", q);
    let mut stmt = conn.prepare(
        "SELECT id, market, code, name, pinyin, org_id, industry, currency, accounting_standard,
                in_watchlist, latest_price, latest_pe_ttm, latest_pb_mrq, total_market_cap, updated_at
         FROM companies
         WHERE LOWER(code) LIKE ?1 OR LOWER(name) LIKE ?1 OR LOWER(pinyin) LIKE ?1
         ORDER BY
            CASE
                WHEN LOWER(code) = ?2 THEN 0
                WHEN LOWER(code) LIKE ?3 THEN 1
                WHEN LOWER(pinyin) LIKE ?3 THEN 2
                WHEN LOWER(name) LIKE ?3 THEN 3
                ELSE 4
            END,
            in_watchlist DESC,
            code ASC
         LIMIT ?4",
    )?;
    let rows = stmt.query_map(params![like, q, prefix, limit as i64], |r| {
        Ok(Company {
            id: r.get(0)?,
            market: r.get(1)?,
            code: r.get(2)?,
            name: r.get(3)?,
            pinyin: r.get(4)?,
            org_id: r.get(5)?,
            industry: r.get(6)?,
            currency: r.get(7)?,
            accounting_standard: r.get(8)?,
            in_watchlist: r.get::<_, i64>(9)? != 0,
            latest_price: r.get(10)?,
            latest_pe_ttm: r.get(11)?,
            latest_pb_mrq: r.get(12)?,
            total_market_cap: r.get(13)?,
            updated_at: r.get(14)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn cninfo_column_for_code(code: &str) -> &'static str {
    let c = code.trim();
    if c.starts_with("92") || c.starts_with('8') || c.starts_with('4') {
        "bj"
    } else if c.starts_with('6') || c.starts_with('9') {
        "sse"
    } else {
        "szse"
    }
}

fn strip_html_tags(s: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"<[^>]+>").unwrap());
    re.replace_all(s, "").trim().to_string()
}

pub fn extract_fiscal_year(title: &str) -> Option<i32> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(20\d{2})\s*年?(?:年度报告|年报报告|年报)").unwrap());
    re.captures(title)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<i32>().ok())
}

fn is_noise_announcement_title(title: &str) -> bool {
    const EXCLUDE: &[&str] = &[
        "摘要",
        "英文版",
        "英文",
        "H股市场公告",
        "海外监管公告",
        "取消",
        "更正公告",
        "更正说明",
        "补充公告",
        "提示性公告",
        "审议",
        "决议",
        "关于",
        "审核意见",
        "鉴证报告",
        "说明会",
        "社会责任",
        "可持续发展",
        "ESG",
        "内部控制",
        "审计报告",
        "财务报表",
        "业绩快报",
        "业绩预告",
        "主要经营数据",
        "问询函",
        "核查意见",
        "专项说明",
        "承诺函",
        "声明",
        "委托书",
        "议案",
    ];
    EXCLUDE.iter().any(|k| title.contains(k))
}

fn is_excluded_report_title(title: &str) -> bool {
    if is_noise_announcement_title(title) {
        return true;
    }
    const NON_ANNUAL: &[&str] = &["半年度", "中期报告", "季度报告", "第一季度", "一季度", "第三季度", "三季度"];
    NON_ANNUAL.iter().any(|k| title.contains(k))
}

/// Detect periodic report type (`annual` | `semi_annual` | `q1` | `q3`) and fiscal year from title.
/// Filters out summaries, English versions, notices, ESG reports, and non-report announcements.
pub fn detect_report_type_and_year(title: &str) -> Option<(&'static str, i32)> {
    let clean = strip_html_tags(title);
    if is_noise_announcement_title(&clean) {
        return None;
    }
    static Q1_RE: OnceLock<Regex> = OnceLock::new();
    static Q3_RE: OnceLock<Regex> = OnceLock::new();
    static SEMI_RE: OnceLock<Regex> = OnceLock::new();
    static ANN_RE: OnceLock<Regex> = OnceLock::new();

    let q1_re = Q1_RE.get_or_init(|| Regex::new(r"(20\d{2})\s*年?(?:第一季度|一季度|第1季度)报告").unwrap());
    if let Some(c) = q1_re.captures(&clean) {
        let y = c.get(1)?.as_str().parse::<i32>().ok()?;
        return Some(("q1", y));
    }

    let q3_re = Q3_RE.get_or_init(|| Regex::new(r"(20\d{2})\s*年?(?:第三季度|三季度|第3季度)报告").unwrap());
    if let Some(c) = q3_re.captures(&clean) {
        let y = c.get(1)?.as_str().parse::<i32>().ok()?;
        return Some(("q3", y));
    }

    let semi_re = SEMI_RE.get_or_init(|| Regex::new(r"(20\d{2})\s*年?(?:半年度|中期)报告").unwrap());
    if let Some(c) = semi_re.captures(&clean) {
        let y = c.get(1)?.as_str().parse::<i32>().ok()?;
        return Some(("semi_annual", y));
    }

    let ann_re = ANN_RE
        .get_or_init(|| Regex::new(r"(20\d{2})\s*年?(?:年度报告|年报报告|年报)").unwrap());
    if let Some(c) = ann_re.captures(&clean) {
        if clean.contains("半年度") || clean.contains("季度") {
            return None;
        }
        let y = c.get(1)?.as_str().parse::<i32>().ok()?;
        return Some(("annual", y));
    }

    None
}

fn report_type_sort_rank(report_type: &str) -> u8 {
    match report_type {
        "annual" => 4,
        "q3" => 3,
        "semi_annual" => 2,
        "q1" => 1,
        _ => 0,
    }
}

fn report_type_to_cninfo_category(report_type: &str) -> Option<&'static str> {
    match report_type {
        "annual" => Some("category_ndbg_szsh"),
        "semi_annual" => Some("category_bndbg_szsh"),
        "q1" => Some("category_yjdbg_szsh"),
        "q3" => Some("category_sjdbg_szsh"),
        _ => None,
    }
}

fn is_revised_title(title: &str) -> bool {
    title.contains("修订") || title.contains("更新后") || title.contains("更正后")
}

fn format_cninfo_time(ms: Option<i64>) -> String {
    ms.and_then(DateTime::from_timestamp_millis)
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| Utc::now().format("%Y-%m-%d").to_string())
}

/// Pure function to filter and deduplicate CNINFO periodic reports:
/// - Excludes summaries, English versions, cancellations, ESG, and notices
/// - Keeps only requested `allowed_types` (`annual`, `semi_annual`, `q1`, `q3`)
/// - Prefers revised versions (`修订`/`更新后`/`更正后`) for the same `(fiscal_year, report_type)`
/// - Sorts by `fiscal_year DESC`, then `annual > q3 > semi_annual > q1`
pub fn filter_periodic_report_candidates(
    raw_items: Vec<(String, String, String, Option<i64>)>,
    allowed_types: &[&str],
) -> Vec<CninfoReportCandidate> {
    let mut best_by_key: HashMap<(i32, &'static str), (bool, i64, CninfoReportCandidate)> =
        HashMap::new();

    for (ann_id, raw_title, adjunct_url, ts_ms) in raw_items {
        let title = strip_html_tags(&raw_title);
        let Some((report_type, fiscal_year)) = detect_report_type_and_year(&title) else {
            continue;
        };
        if !allowed_types.is_empty() && !allowed_types.contains(&report_type) {
            continue;
        }
        if adjunct_url.trim().is_empty() {
            continue;
        }
        let revised = is_revised_title(&title);
        let ts = ts_ms.unwrap_or(0);
        let candidate = CninfoReportCandidate {
            announcement_id: ann_id,
            title,
            fiscal_year,
            report_type: report_type.to_string(),
            download_url: format!(
                "https://static.cninfo.com.cn/{}",
                adjunct_url.trim_start_matches('/')
            ),
            adjunct_url,
            announced_at: format_cninfo_time(ts_ms),
            is_revised: revised,
            already_downloaded: false,
            local_report_id: None,
        };

        let key = (fiscal_year, report_type);
        let replace = match best_by_key.get(&key) {
            None => true,
            Some((prev_rev, prev_ts, _)) => {
                if revised && !*prev_rev {
                    true
                } else if revised == *prev_rev && ts >= *prev_ts {
                    true
                } else {
                    false
                }
            }
        };
        if replace {
            best_by_key.insert(key, (revised, ts, candidate));
        }
    }

    let mut list: Vec<CninfoReportCandidate> = best_by_key
        .into_values()
        .map(|(_, _, cand)| cand)
        .collect();
    list.sort_by(|a, b| {
        b.fiscal_year
            .cmp(&a.fiscal_year)
            .then_with(|| report_type_sort_rank(&b.report_type).cmp(&report_type_sort_rank(&a.report_type)))
    });
    list
}

/// Pure function to filter and deduplicate CNINFO annual reports (wrapper over periodic filter).
pub fn filter_annual_report_candidates(
    raw_items: Vec<(String, String, String, Option<i64>)>,
) -> Vec<CninfoReportCandidate> {
    filter_periodic_report_candidates(raw_items, &["annual"])
}

#[derive(Debug, Deserialize)]
struct TopSearchItem {
    code: Option<String>,
    #[serde(rename = "orgId")]
    org_id: Option<String>,
    category: Option<String>,
}

/// Authoritatively resolve a stock's CNINFO `orgId` online:
/// 1) `szse_stock.json` full A-share directory
/// 2) fallback to `topSearch/query` (handles newly listed stocks & edge cases)
pub async fn resolve_org_id_online(code: &str) -> Result<String> {
    let clean = code.trim();
    let client = http_client()?;

    if let Ok(resp) = client
        .get("https://www.cninfo.com.cn/new/data/szse_stock.json")
        .send()
        .await
    {
        if let Ok(ok_resp) = resp.error_for_status() {
            if let Ok(parsed) = ok_resp.json::<StockListResp>().await {
                if let Some(id) = parsed
                    .stock_list
                    .into_iter()
                    .find(|s| s.code.trim() == clean)
                    .and_then(|s| s.org_id)
                    .filter(|id| !id.trim().is_empty())
                {
                    return Ok(id);
                }
            }
        }
    }

    if let Ok(resp) = client
        .post("https://www.cninfo.com.cn/new/information/topSearch/query")
        .header("Origin", "https://www.cninfo.com.cn")
        .header(
            "Referer",
            "https://www.cninfo.com.cn/new/commonUrl/pageOfSearch?url=disclosure/list/search",
        )
        .form(&[("keyWord", clean), ("maxNum", "10")])
        .send()
        .await
    {
        if let Ok(ok_resp) = resp.error_for_status() {
            if let Ok(items) = ok_resp.json::<Vec<TopSearchItem>>().await {
                if let Some(id) = items
                    .iter()
                    .find(|s| {
                        s.code.as_deref().map(str::trim) == Some(clean)
                            && s.category.as_deref().map(|c| c.contains("A股")).unwrap_or(true)
                    })
                    .or_else(|| items.iter().find(|s| s.code.as_deref().map(str::trim) == Some(clean)))
                    .and_then(|s| s.org_id.clone())
                    .filter(|id| !id.trim().is_empty())
                {
                    return Ok(id);
                }
            }
        }
    }

    Err(anyhow!("无法在巨潮资讯找到股票代码 {} 的 orgId", clean))
}

pub async fn resolve_org_id(code: &str, known_org_id: Option<&str>) -> Result<String> {
    if let Some(id) = known_org_id {
        if !id.trim().is_empty() {
            return Ok(id.to_string());
        }
    }
    resolve_org_id_online(code).await
}

async fn query_cninfo_periodic_raw(
    client: &Client,
    code: &str,
    org_id: &str,
    column: &str,
    category_param: &str,
) -> Result<Vec<(String, String, String, Option<i64>)>> {
    let stock_param = format!("{},{}", code, org_id);
    let mut raw_items = Vec::new();

    for page_num in 1..=5 {
        let page_str = page_num.to_string();
        let form = [
            ("stock", stock_param.as_str()),
            ("tabName", "fulltext"),
            ("pageSize", "30"),
            ("pageNum", page_str.as_str()),
            ("column", column),
            ("category", category_param),
            ("plate", ""),
            ("seDate", ""),
            ("searchkey", ""),
            ("secid", ""),
            ("sortName", ""),
            ("sortType", ""),
            ("isHLtitle", "false"),
        ];
        let resp: CninfoQueryResp = client
            .post("https://www.cninfo.com.cn/new/hisAnnouncement/query")
            .header("Origin", "https://www.cninfo.com.cn")
            .header(
                "Referer",
                "https://www.cninfo.com.cn/new/commonUrl/pageOfSearch?url=disclosure/list/search",
            )
            .form(&form)
            .send()
            .await
            .context("query cninfo periodic reports")?
            .error_for_status()?
            .json()
            .await
            .context("parse cninfo periodic reports json")?;

        let Some(list) = resp.announcements else {
            break;
        };
        if list.is_empty() {
            break;
        }
        let len = list.len();
        for ann in list {
            if let Some(url) = ann.adjunct_url {
                raw_items.push((
                    ann.announcement_id,
                    ann.announcement_title,
                    url,
                    ann.announcement_time,
                ));
            }
        }
        if len < 30 {
            break;
        }
    }

    Ok(raw_items)
}

/// Fetch periodic reports from CNINFO, returning `(candidates, verified_org_id)`.
/// Automatically self-heals stale/wrong cached `org_id` values when the initial query returns 0 rows.
pub async fn fetch_periodic_reports_online_with_org(
    code: &str,
    org_id: Option<&str>,
    report_types: &[String],
) -> Result<(Vec<CninfoReportCandidate>, String)> {
    let mut resolved_org = resolve_org_id(code, org_id).await?;
    let column = cninfo_column_for_code(code);
    let client = http_client()?;

    let mut allowed: Vec<&'static str> = Vec::new();
    let mut cats: Vec<&'static str> = Vec::new();
    for rt in report_types {
        match rt.trim() {
            "annual" => {
                if !allowed.contains(&"annual") {
                    allowed.push("annual");
                    if let Some(c) = report_type_to_cninfo_category("annual") {
                        cats.push(c);
                    }
                }
            }
            "semi_annual" => {
                if !allowed.contains(&"semi_annual") {
                    allowed.push("semi_annual");
                    if let Some(c) = report_type_to_cninfo_category("semi_annual") {
                        cats.push(c);
                    }
                }
            }
            "q1" => {
                if !allowed.contains(&"q1") {
                    allowed.push("q1");
                    if let Some(c) = report_type_to_cninfo_category("q1") {
                        cats.push(c);
                    }
                }
            }
            "q3" => {
                if !allowed.contains(&"q3") {
                    allowed.push("q3");
                    if let Some(c) = report_type_to_cninfo_category("q3") {
                        cats.push(c);
                    }
                }
            }
            _ => {}
        }
    }
    if allowed.is_empty() {
        allowed.push("annual");
        cats.push("category_ndbg_szsh");
    }
    let category_param = format!("{};", cats.join(";"));

    let mut raw_items =
        query_cninfo_periodic_raw(&client, code, &resolved_org, column, &category_param).await?;

    // Self-heal stale/wrong cached org_id by authoritatively re-resolving online
    if raw_items.is_empty() && org_id.map(|s| !s.trim().is_empty()).unwrap_or(false) {
        if let Ok(fresh_org) = resolve_org_id_online(code).await {
            if fresh_org != resolved_org {
                resolved_org = fresh_org;
                raw_items = query_cninfo_periodic_raw(
                    &client,
                    code,
                    &resolved_org,
                    column,
                    &category_param,
                )
                .await?;
            }
        }
    }

    Ok((
        filter_periodic_report_candidates(raw_items, &allowed),
        resolved_org,
    ))
}

pub async fn fetch_periodic_reports_online(
    code: &str,
    org_id: Option<&str>,
    report_types: &[String],
) -> Result<Vec<CninfoReportCandidate>> {
    let (candidates, _) = fetch_periodic_reports_online_with_org(code, org_id, report_types).await?;
    Ok(candidates)
}

pub async fn fetch_annual_reports_online(
    code: &str,
    org_id: Option<&str>,
) -> Result<Vec<CninfoReportCandidate>> {
    fetch_periodic_reports_online(code, org_id, &["annual".to_string()]).await
}

pub async fn fetch_annual_reports(
    conn: Option<&Connection>,
    code: &str,
    org_id: Option<&str>,
) -> Result<Vec<CninfoReportCandidate>> {
    let known_org = org_id
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| {
            conn.and_then(|c| get_company_by_code(c, code).ok().flatten())
                .and_then(|comp| comp.org_id)
        });
    let mut candidates = fetch_annual_reports_online(code, known_org.as_deref()).await?;

    if let Some(c) = conn {
        for cand in &mut candidates {
            let existing: Option<String> = c
                .query_row(
                    "SELECT id FROM reports WHERE announcement_id = ?1 LIMIT 1",
                    params![cand.announcement_id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(rid) = existing {
                cand.already_downloaded = true;
                cand.local_report_id = Some(rid);
            }
        }
    }

    Ok(candidates)
}

async fn query_major_events_once(
    client: &Client,
    company_id: &str,
    code: &str,
    org_id: &str,
    column: &str,
) -> Vec<MajorEvent> {
    let stock_param = format!("{},{}", code, org_id);
    let categories = [
        ("category_ndbg_szsh;", "annual_report"),
        ("category_yjygjxz_szsh;", "earnings_forecast"),
        ("category_qyfpxzcs_szsh;", "dividend"),
    ];

    let mut out = Vec::new();
    for (cat, event_type) in categories {
        let form = [
            ("stock", stock_param.as_str()),
            ("tabName", "fulltext"),
            ("pageSize", "8"),
            ("pageNum", "1"),
            ("column", column),
            ("category", cat),
            ("plate", ""),
            ("seDate", ""),
            ("searchkey", ""),
            ("secid", ""),
            ("sortName", ""),
            ("sortType", ""),
            ("isHLtitle", "false"),
        ];
        let resp = client
            .post("https://www.cninfo.com.cn/new/hisAnnouncement/query")
            .header("Origin", "https://www.cninfo.com.cn")
            .header(
                "Referer",
                "https://www.cninfo.com.cn/new/commonUrl/pageOfSearch?url=disclosure/list/search",
            )
            .form(&form)
            .send()
            .await;

        let Ok(r) = resp else { continue };
        let Ok(parsed) = r.json::<CninfoQueryResp>().await else { continue };
        for ann in parsed.announcements.unwrap_or_default() {
            let title = strip_html_tags(&ann.announcement_title);
            if event_type == "annual_report" && is_excluded_report_title(&title) {
                continue;
            }
            let fy = extract_fiscal_year(&title);
            let url = ann
                .adjunct_url
                .map(|u| format!("https://static.cninfo.com.cn/{}", u.trim_start_matches('/')));
            out.push(MajorEvent {
                id: format!("ev-{}", ann.announcement_id),
                company_id: company_id.to_string(),
                company_code: Some(code.to_string()),
                company_name: None,
                announcement_id: ann.announcement_id,
                event_type: event_type.to_string(),
                title,
                adjunct_url: url,
                announced_at: format_cninfo_time(ann.announcement_time),
                fiscal_year: fy,
                is_read: false,
            });
        }
    }
    out
}

pub async fn fetch_major_events_for_company(
    company_id: &str,
    code: &str,
    org_id: Option<&str>,
) -> Result<Vec<MajorEvent>> {
    let mut resolved_org = resolve_org_id(code, org_id).await?;
    let column = cninfo_column_for_code(code);
    let client = http_client()?;

    let mut out = query_major_events_once(&client, company_id, code, &resolved_org, column).await;
    if out.is_empty() && org_id.map(|s| !s.trim().is_empty()).unwrap_or(false) {
        if let Ok(fresh_org) = resolve_org_id_online(code).await {
            if fresh_org != resolved_org {
                resolved_org = fresh_org;
                out = query_major_events_once(&client, company_id, code, &resolved_org, column).await;
            }
        }
    }

    out.sort_by(|a, b| b.announced_at.cmp(&a.announced_at));
    Ok(out)
}

pub fn save_major_events(conn: &Connection, events: &[MajorEvent]) -> Result<usize> {
    let mut inserted = 0usize;
    for ev in events {
        let changed = conn.execute(
            "INSERT INTO major_events (
                id, company_id, announcement_id, event_type, title, adjunct_url,
                announced_at, fiscal_year, is_read
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)
            ON CONFLICT(announcement_id) DO NOTHING",
            params![
                ev.id,
                ev.company_id,
                ev.announcement_id,
                ev.event_type,
                ev.title,
                ev.adjunct_url,
                ev.announced_at,
                ev.fiscal_year,
            ],
        )?;
        inserted += changed;
    }
    Ok(inserted)
}

pub fn list_major_events(
    conn: &Connection,
    company_id: Option<&str>,
    limit: usize,
) -> Result<Vec<MajorEvent>> {
    let sql = if company_id.is_some() {
        "SELECT e.id, e.company_id, c.code, c.name, e.announcement_id, e.event_type,
                e.title, e.adjunct_url, e.announced_at, e.fiscal_year, e.is_read
         FROM major_events e
         LEFT JOIN companies c ON c.id = e.company_id
         WHERE e.company_id = ?1
         ORDER BY e.announced_at DESC, e.id DESC
         LIMIT ?2"
    } else {
        "SELECT e.id, e.company_id, c.code, c.name, e.announcement_id, e.event_type,
                e.title, e.adjunct_url, e.announced_at, e.fiscal_year, e.is_read
         FROM major_events e
         LEFT JOIN companies c ON c.id = e.company_id
         ORDER BY e.announced_at DESC, e.id DESC
         LIMIT ?1"
    };

    let mut stmt = conn.prepare(sql)?;
    let mapper = |r: &rusqlite::Row<'_>| {
        Ok(MajorEvent {
            id: r.get(0)?,
            company_id: r.get(1)?,
            company_code: r.get(2)?,
            company_name: r.get(3)?,
            announcement_id: r.get(4)?,
            event_type: r.get(5)?,
            title: r.get(6)?,
            adjunct_url: r.get(7)?,
            announced_at: r.get(8)?,
            fiscal_year: r.get(9)?,
            is_read: r.get::<_, i64>(10)? != 0,
        })
    };

    if let Some(cid) = company_id {
        Ok(stmt
            .query_map(params![cid, limit as i64], mapper)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    } else {
        Ok(stmt
            .query_map(params![limit as i64], mapper)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

pub async fn download_pdf_to_dir(
    url: &str,
    code: &str,
    fiscal_year: i32,
    pdfs_dir: &Path,
) -> Result<(String, String)> {
    tokio::fs::create_dir_all(pdfs_dir).await?;
    let client = http_client()?;
    let resp = client
        .get(url)
        .header("Referer", "https://www.cninfo.com.cn/")
        .send()
        .await
        .with_context(|| format!("download pdf {}", url))?
        .error_for_status()?;

    let tmp_path = pdfs_dir.join(format!("tmp_{}_{}.part", code, uuid::Uuid::new_v4()));
    let mut file = tokio::fs::File::create(&tmp_path).await?;
    let mut hasher = Sha256::new();
    let mut stream = resp.bytes_stream();
    let mut total_bytes = 0usize;

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.context("read pdf stream chunk")?;
        hasher.update(&bytes);
        file.write_all(&bytes).await?;
        total_bytes += bytes.len();
    }
    file.flush().await?;
    drop(file);

    if total_bytes < 1024 {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(anyhow!("下载的 PDF 文件过小 ({} bytes)", total_bytes));
    }

    let sha256 = hex::encode(hasher.finalize());
    let final_name = format!("{}_{}_{}.pdf", code, fiscal_year, &sha256[..8]);
    let final_path = pdfs_dir.join(final_name);
    if final_path.exists() {
        let _ = tokio::fs::remove_file(&tmp_path).await;
    } else {
        tokio::fs::rename(&tmp_path, &final_path).await?;
    }

    Ok((final_path.to_string_lossy().to_string(), sha256))
}
