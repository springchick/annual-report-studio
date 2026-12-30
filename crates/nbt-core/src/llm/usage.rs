//! API Balance lookup (official DeepSeek `/user/balance` + OpenAI-compatible billing fallback)
//! and exact local Token/Cost accounting with DeepSeek Beijing-time peak/off-peak pricing.

use crate::db::open_database;
use crate::llm::{resolve_chat_endpoint, LlmUsageStats};
use crate::models::{
    ApiBalanceItem, ApiBalanceSnapshot, ApiUsageBucket, ApiUsageDashboard, ApiUsageLogItem,
    ApiUsageModuleBreakdown, AppSettings,
};
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Datelike, FixedOffset, Timelike, Utc, Weekday};
use reqwest::Client;
use rusqlite::{params, Connection};
use serde_json::Value;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

static USAGE_DB_PATH: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();

tokio::task_local! {
    static CURRENT_USAGE_MODULE: String;
}

/// Register the application's SQLite path so every paid LLM call is automatically logged.
pub fn set_usage_sink_db_path(path: PathBuf) {
    let lock = USAGE_DB_PATH.get_or_init(|| RwLock::new(None));
    if let Ok(mut guard) = lock.write() {
        *guard = Some(path);
    }
}

/// Run an async future tagged with a specific module name (e.g., `"agent"`, `"matrix"`, `"promise_audit"`, `"metrics_l2"`).
pub async fn with_usage_module<F, T>(module: impl Into<String>, fut: F) -> T
where
    F: Future<Output = T>,
{
    CURRENT_USAGE_MODULE.scope(module.into(), fut).await
}

pub fn current_usage_module() -> String {
    CURRENT_USAGE_MODULE
        .try_with(|m| m.clone())
        .unwrap_or_else(|_| "qa".to_string())
}

pub fn module_label_zh(module: &str) -> &'static str {
    match module {
        "agent" => "AI 投研智能体",
        "matrix" => "Matrix 矩阵研究",
        "promise_audit" => "管理层画饼核验",
        "metrics_l2" => "L2 财报指标抽取",
        "metrics_l3" => "L3 视觉兜底抽取",
        "compact" => "会话上下文压缩",
        "qa" => "研读与问答",
        _ => "其他 AI 调用",
    }
}

/// DeepSeek official peak/off-peak schedule (Beijing Time, UTC+8):
/// Peak: Monday–Friday 09:00–12:00 and 14:00–18:00 (excluding public holidays).
/// Off-peak (50% discount): All other hours (12:00–14:00, 18:00–09:00, weekends).
pub fn is_deepseek_off_peak_beijing(utc_time: DateTime<Utc>) -> bool {
    let cst = FixedOffset::east_opt(8 * 3600).expect("UTC+8 offset");
    let bj = utc_time.with_timezone(&cst);
    match bj.weekday() {
        Weekday::Sat | Weekday::Sun => true,
        _ => {
            let hour = bj.hour();
            let in_morning_peak = (9..12).contains(&hour);
            let in_afternoon_peak = (14..18).contains(&hour);
            !(in_morning_peak || in_afternoon_peak)
        }
    }
}

/// Official DeepSeek CNY per 1M tokens pricing table (peak prices; off-peak is 50%).
/// Returns `(cache_hit_cny_per_1m, cache_miss_cny_per_1m, output_cny_per_1m)`.
pub fn peak_rates_cny_per_1m(provider: &str, model: &str) -> (f64, f64, f64) {
    let m = model.trim().to_lowercase();
    if m.contains("v4-pro") || m.contains("reasoner") || m.contains("r1") {
        // deepseek-v4-pro: Peak ¥0.30 hit / ¥9.00 miss / ¥27.00 output (Off-peak 50%)
        (0.30, 9.00, 27.00)
    } else if provider == "deepseek" || m.contains("deepseek") {
        // deepseek-flash (DeepSeek-V4.1-Flash): Peak ¥0.04 hit / ¥2.00 miss / ¥8.00 output (Off-peak 50%)
        (0.04, 2.00, 8.00)
    } else if provider == "gemini_api_key" || m.contains("gemini") {
        // Approximate CNY equivalent for Flash-tier Gemini models
        (0.20, 1.00, 4.00)
    } else {
        // Conservative default for OpenAI-compatible Flash/mini tier
        (0.10, 1.50, 6.00)
    }
}

/// Calculate `(estimated_cost_cny, cache_saved_cny)` from exact token usage and peak/off-peak flag.
pub fn estimate_usage_cost_cny(
    provider: &str,
    model: &str,
    usage: &LlmUsageStats,
    is_off_peak: bool,
) -> (f64, f64) {
    let (hit_peak, miss_peak, out_peak) = peak_rates_cny_per_1m(provider, model);
    let discount = if (provider == "deepseek" || model.to_lowercase().contains("deepseek"))
        && is_off_peak
    {
        0.5
    } else {
        1.0
    };
    let hit_rate = hit_peak * discount;
    let miss_rate = miss_peak * discount;
    let out_rate = out_peak * discount;

    let cached = usage.cached_tokens.min(usage.prompt_tokens);
    let miss = usage.prompt_tokens.saturating_sub(cached);

    let cost = (cached as f64 * hit_rate
        + miss as f64 * miss_rate
        + usage.completion_tokens as f64 * out_rate)
        / 1_000_000.0;

    let saved = (cached as f64 * (miss_rate - hit_rate).max(0.0)) / 1_000_000.0;
    (cost, saved)
}

/// Record one LLM call's token usage & estimated CNY cost into SQLite `api_usage_logs`.
pub fn record_api_usage(
    conn: &Connection,
    module: &str,
    provider: &str,
    model: &str,
    usage: &LlmUsageStats,
) -> Result<()> {
    if usage.prompt_tokens == 0 && usage.completion_tokens == 0 {
        return Ok(());
    }
    let now_utc = Utc::now();
    let is_off_peak = is_deepseek_off_peak_beijing(now_utc);
    let (cost_cny, saved_cny) = estimate_usage_cost_cny(provider, model, usage, is_off_peak);
    let cached = usage.cached_tokens.min(usage.prompt_tokens);
    let miss = usage.prompt_tokens.saturating_sub(cached);
    let id = format!("use-{}", uuid::Uuid::new_v4());

    conn.execute(
        "INSERT INTO api_usage_logs (
            id, module, provider, model,
            prompt_tokens, cached_tokens, cache_miss_tokens, completion_tokens,
            is_off_peak, estimated_cost_cny, cache_saved_cny, created_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            id,
            module,
            provider,
            model,
            usage.prompt_tokens as i64,
            cached as i64,
            miss as i64,
            usage.completion_tokens as i64,
            if is_off_peak { 1 } else { 0 },
            cost_cny,
            saved_cny,
            now_utc.to_rfc3339()
        ],
    )?;
    Ok(())
}

/// Best-effort automatic recording from `llm/mod.rs` using the registered global DB path.
pub fn record_usage_auto(provider: &str, model: &str, usage: &LlmUsageStats) {
    if usage.prompt_tokens == 0 && usage.completion_tokens == 0 {
        return;
    }
    let Some(lock) = USAGE_DB_PATH.get() else {
        return;
    };
    let db_path = lock.read().ok().and_then(|g| g.clone());
    let Some(path) = db_path else {
        return;
    };
    let module = current_usage_module();
    if let Ok(conn) = open_database(&path) {
        let _ = record_api_usage(&conn, &module, provider, model, usage);
    }
}

fn query_bucket(conn: &Connection, since_iso: Option<&str>) -> Result<ApiUsageBucket> {
    let sql = if since_iso.is_some() {
        "SELECT COUNT(*),
                COALESCE(SUM(prompt_tokens), 0),
                COALESCE(SUM(cached_tokens), 0),
                COALESCE(SUM(cache_miss_tokens), 0),
                COALESCE(SUM(completion_tokens), 0),
                COALESCE(SUM(estimated_cost_cny), 0.0),
                COALESCE(SUM(cache_saved_cny), 0.0)
         FROM api_usage_logs
         WHERE created_at >= ?1"
    } else {
        "SELECT COUNT(*),
                COALESCE(SUM(prompt_tokens), 0),
                COALESCE(SUM(cached_tokens), 0),
                COALESCE(SUM(cache_miss_tokens), 0),
                COALESCE(SUM(completion_tokens), 0),
                COALESCE(SUM(estimated_cost_cny), 0.0),
                COALESCE(SUM(cache_saved_cny), 0.0)
         FROM api_usage_logs"
    };

    let mapper = |r: &rusqlite::Row<'_>| {
        Ok(ApiUsageBucket {
            call_count: r.get::<_, i64>(0)?.max(0) as u64,
            prompt_tokens: r.get::<_, i64>(1)?.max(0) as u64,
            cached_tokens: r.get::<_, i64>(2)?.max(0) as u64,
            cache_miss_tokens: r.get::<_, i64>(3)?.max(0) as u64,
            completion_tokens: r.get::<_, i64>(4)?.max(0) as u64,
            estimated_cost_cny: r.get::<_, f64>(5)?,
            cache_saved_cny: r.get::<_, f64>(6)?,
        })
    };

    let bucket = if let Some(since) = since_iso {
        conn.query_row(sql, params![since], mapper)?
    } else {
        conn.query_row(sql, [], mapper)?
    };
    Ok(bucket)
}

pub fn query_api_usage_dashboard(conn: &Connection) -> Result<ApiUsageDashboard> {
    let now_utc = Utc::now();
    let cst = FixedOffset::east_opt(8 * 3600).expect("UTC+8");
    let now_bj = now_utc.with_timezone(&cst);

    // Start of today & start of month in Beijing time, converted to UTC RFC3339 for string comparison
    let today_start_bj = now_bj
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_local_timezone(cst)
        .unwrap()
        .with_timezone(&Utc)
        .to_rfc3339();
    let month_start_bj = chrono::NaiveDate::from_ymd_opt(now_bj.year(), now_bj.month(), 1)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_local_timezone(cst)
        .unwrap()
        .with_timezone(&Utc)
        .to_rfc3339();

    let today = query_bucket(conn, Some(&today_start_bj))?;
    let month = query_bucket(conn, Some(&month_start_bj))?;
    let all_time = query_bucket(conn, None)?;

    let mut mod_stmt = conn.prepare(
        "SELECT module,
                COUNT(*) AS cnt,
                COALESCE(SUM(prompt_tokens + completion_tokens), 0) AS total_tok,
                COALESCE(SUM(cached_tokens), 0) AS cached_tok,
                COALESCE(SUM(estimated_cost_cny), 0.0) AS cost_cny,
                COALESCE(SUM(cache_saved_cny), 0.0) AS saved_cny
         FROM api_usage_logs
         GROUP BY module
         ORDER BY cost_cny DESC, cnt DESC",
    )?;
    let by_module: Vec<ApiUsageModuleBreakdown> = mod_stmt
        .query_map([], |r| {
            let m: String = r.get(0)?;
            Ok(ApiUsageModuleBreakdown {
                label: module_label_zh(&m).to_string(),
                module: m,
                call_count: r.get::<_, i64>(1)?.max(0) as u64,
                total_tokens: r.get::<_, i64>(2)?.max(0) as u64,
                cached_tokens: r.get::<_, i64>(3)?.max(0) as u64,
                estimated_cost_cny: r.get(4)?,
                cache_saved_cny: r.get(5)?,
            })
        })?
        .filter_map(Result::ok)
        .collect();

    let mut log_stmt = conn.prepare(
        "SELECT id, module, provider, model, prompt_tokens, cached_tokens, cache_miss_tokens,
                completion_tokens, is_off_peak, estimated_cost_cny, cache_saved_cny, created_at
         FROM api_usage_logs
         ORDER BY created_at DESC
         LIMIT 20",
    )?;
    let recent_logs: Vec<ApiUsageLogItem> = log_stmt
        .query_map([], |r| {
            let m: String = r.get(1)?;
            Ok(ApiUsageLogItem {
                id: r.get(0)?,
                module_label: module_label_zh(&m).to_string(),
                module: m,
                provider: r.get(2)?,
                model: r.get(3)?,
                prompt_tokens: r.get::<_, i64>(4)?.max(0) as u64,
                cached_tokens: r.get::<_, i64>(5)?.max(0) as u64,
                cache_miss_tokens: r.get::<_, i64>(6)?.max(0) as u64,
                completion_tokens: r.get::<_, i64>(7)?.max(0) as u64,
                is_off_peak: r.get::<_, i64>(8)? != 0,
                estimated_cost_cny: r.get(9)?,
                cache_saved_cny: r.get(10)?,
                created_at: r.get(11)?,
            })
        })?
        .filter_map(Result::ok)
        .collect();

    let off_peak = is_deepseek_off_peak_beijing(now_utc);
    let pricing_tier_label = if off_peak {
        "空闲时段（DeepSeek 5折优惠）".to_string()
    } else {
        "高峰时段（DeepSeek 标准价）".to_string()
    };

    Ok(ApiUsageDashboard {
        today,
        month,
        all_time,
        by_module,
        recent_logs,
        is_currently_off_peak: off_peak,
        pricing_tier_label,
        pricing_note: "按 DeepSeek 官方峰谷定价自动换算：deepseek-flash 高峰 ¥0.04/¥2.00/¥8.00（命中/未命中/输出，元/百万tok），闲时（12:00-14:00、18:00-次日09:00、周末全天）享 5 折。".to_string(),
    })
}

pub fn clear_api_usage_logs(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM api_usage_logs", [])?;
    Ok(())
}

/// Parse official DeepSeek `GET /user/balance` response payload.
pub fn parse_deepseek_balance_json(val: &Value, fetched_at: String) -> Result<ApiBalanceSnapshot> {
    let is_available = val.get("is_available").and_then(|v| v.as_bool());
    let arr = val
        .get("balance_infos")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow!("DeepSeek 余额响应缺少 balance_infos 字段"))?;

    let mut balances = Vec::new();
    for item in arr {
        let currency = item
            .get("currency")
            .and_then(|v| v.as_str())
            .unwrap_or("CNY")
            .to_string();
        let parse_num = |key: &str| -> f64 {
            item.get(key)
                .and_then(|v| {
                    v.as_f64()
                        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
                })
                .unwrap_or(0.0)
        };
        balances.push(ApiBalanceItem {
            currency,
            total_balance: parse_num("total_balance"),
            granted_balance: parse_num("granted_balance"),
            topped_up_balance: parse_num("topped_up_balance"),
        });
    }

    // Prefer CNY entry if present, otherwise first entry
    let primary = balances
        .iter()
        .find(|b| b.currency.eq_ignore_ascii_case("CNY"))
        .or_else(|| balances.first());

    Ok(ApiBalanceSnapshot {
        supported: true,
        provider: "deepseek".to_string(),
        source_label: "DeepSeek 官方 /user/balance".to_string(),
        is_available,
        currency: primary.map(|b| b.currency.clone()).unwrap_or_else(|| "CNY".to_string()),
        total_balance: primary.map(|b| b.total_balance),
        granted_balance: primary.map(|b| b.granted_balance),
        topped_up_balance: primary.map(|b| b.topped_up_balance),
        total_quota: None,
        used_quota: None,
        balances,
        fetched_at,
        note: Some("DeepSeek 官方接口提供实时剩余余额（充值+赠送），历史消耗由下方本地 SQLite 峰谷台账精准累计。".to_string()),
    })
}

fn derive_deepseek_balance_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return "https://api.deepseek.com/user/balance".to_string();
    }
    let root = trimmed
        .strip_suffix("/v1")
        .or_else(|| trimmed.strip_suffix("/beta"))
        .unwrap_or(trimmed);
    format!("{}/user/balance", root)
}

/// Fetch live remote API balance/quota from official DeepSeek (`GET /user/balance`)
/// or OpenAI-compatible billing endpoints (One-API / New-API).
pub async fn fetch_remote_api_balance(settings: &AppSettings) -> Result<ApiBalanceSnapshot> {
    let fetched_at = Utc::now().to_rfc3339();
    let Some(ep) = resolve_chat_endpoint(settings) else {
        return Ok(ApiBalanceSnapshot {
            supported: false,
            provider: settings.llm_provider.clone(),
            source_label: "未配置 API Key".to_string(),
            is_available: None,
            currency: "CNY".to_string(),
            total_balance: None,
            granted_balance: None,
            topped_up_balance: None,
            total_quota: None,
            used_quota: None,
            balances: Vec::new(),
            fetched_at,
            note: Some("请先填入有效 API Key 后再刷新余额。".to_string()),
        });
    };

    let client = Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap_or_else(|_| Client::new());

    if ep.provider == "deepseek" || ep.base_url.to_lowercase().contains("deepseek.com") {
        let url = derive_deepseek_balance_url(&ep.base_url);
        let resp = client
            .get(&url)
            .bearer_auth(&ep.api_key)
            .header("Accept", "application/json")
            .send()
            .await
            .with_context(|| format!("请求 DeepSeek 余额接口失败: {}", url))?;
        let status = resp.status();
        if !status.is_success() {
            let txt = resp.text().await.unwrap_or_default();
            return Err(anyhow!("DeepSeek 余额接口返回 {}: {}", status, txt));
        }
        let val: Value = resp.json().await.context("解析 DeepSeek 余额 JSON 失败")?;
        return parse_deepseek_balance_json(&val, fetched_at);
    }

    if ep.provider == "gemini_api_key" {
        return Ok(ApiBalanceSnapshot {
            supported: false,
            provider: ep.provider,
            source_label: "Google AI Studio / Cloud".to_string(),
            is_available: None,
            currency: "USD".to_string(),
            total_balance: None,
            granted_balance: None,
            topped_up_balance: None,
            total_quota: None,
            used_quota: None,
            balances: Vec::new(),
            fetched_at,
            note: Some("Gemini API 不支持通过 API Key 查询余额，请查看下方本地精准消耗统计。".to_string()),
        });
    }

    // Best-effort OpenAI-compatible relay billing probe (`/dashboard/billing/subscription` + `/usage`)
    let base = ep.base_url.trim().trim_end_matches('/');
    let sub_url = format!("{}/dashboard/billing/subscription", base);
    if let Ok(resp) = client.get(&sub_url).bearer_auth(&ep.api_key).send().await {
        if resp.status().is_success() {
            if let Ok(sub_json) = resp.json::<Value>().await {
                let hard_limit = sub_json
                    .get("hard_limit_usd")
                    .or_else(|| sub_json.get("system_hard_limit_usd"))
                    .and_then(|v| v.as_f64());
                let mut used_usd: Option<f64> = None;
                let usage_url = format!("{}/dashboard/billing/usage", base);
                if let Ok(u_resp) = client.get(&usage_url).bearer_auth(&ep.api_key).send().await {
                    if u_resp.status().is_success() {
                        if let Ok(u_json) = u_resp.json::<Value>().await {
                            used_usd = u_json
                                .get("total_usage")
                                .and_then(|v| v.as_f64())
                                .map(|cents| cents / 100.0);
                        }
                    }
                }
                let remaining = match (hard_limit, used_usd) {
                    (Some(t), Some(u)) => Some((t - u).max(0.0)),
                    (Some(t), None) => Some(t),
                    _ => None,
                };
                return Ok(ApiBalanceSnapshot {
                    supported: true,
                    provider: ep.provider,
                    source_label: "OpenAI 兼容聚合站 Billing".to_string(),
                    is_available: remaining.map(|r| r > 0.0),
                    currency: "USD".to_string(),
                    total_balance: remaining,
                    granted_balance: None,
                    topped_up_balance: None,
                    total_quota: hard_limit,
                    used_quota: used_usd,
                    balances: Vec::new(),
                    fetched_at,
                    note: Some("已从兼容中转接口获取总额度与已消耗额度。".to_string()),
                });
            }
        }
    }

    Ok(ApiBalanceSnapshot {
        supported: false,
        provider: ep.provider,
        source_label: "当前服务商未开放远程余额接口".to_string(),
        is_available: None,
        currency: "CNY".to_string(),
        total_balance: None,
        granted_balance: None,
        topped_up_balance: None,
        total_quota: None,
        used_quota: None,
        balances: Vec::new(),
        fetched_at,
        note: Some("该接口未开放远程余额查询，已由本地 SQLite 自动统计全部 Token 与估算费用。".to_string()),
    })
}
