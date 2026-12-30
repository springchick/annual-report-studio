use crate::models::{AppSettings, BBox, Company, Playbook};
use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::Path;

const SCHEMA_SQL: &str = include_str!("schema.sql");

pub fn open_database(db_path: &Path) -> Result<Connection> {
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create db parent dir {}", parent.display()))?;
    }
    let conn = Connection::open(db_path)
        .with_context(|| format!("open sqlite db {}", db_path.display()))?;
    init_schema(&conn)?;
    Ok(conn)
}

pub fn open_in_memory() -> Result<Connection> {
    let conn = Connection::open_in_memory().context("open in-memory sqlite db")?;
    init_schema(&conn)?;
    Ok(conn)
}

pub fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(SCHEMA_SQL).context("init sqlite schema")?;
    // Idempotent migration for pre-Phase 1.5 SQLite databases lacking report_type
    let _ = conn.execute(
        "ALTER TABLE reports ADD COLUMN report_type TEXT NOT NULL DEFAULT 'annual'",
        [],
    );
    // Idempotent migrations for v0.3.1 Agent prefix caching & compaction metadata
    let _ = conn.execute(
        "ALTER TABLE agent_sessions ADD COLUMN compacted_summary TEXT NOT NULL DEFAULT ''",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE agent_sessions ADD COLUMN compacted_before_rowid INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE agent_messages ADD COLUMN prompt_tokens INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE agent_messages ADD COLUMN cached_tokens INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE agent_messages ADD COLUMN completion_tokens INTEGER NOT NULL DEFAULT 0",
        [],
    );
    seed_builtin_playbooks(conn)?;
    crate::matrix::seed_builtin_matrix_templates(conn)?;
    Ok(())
}

pub fn seed_builtin_playbooks(conn: &Connection) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let builtins = [
        (
            "pb-first-three-chapters",
            "first_three_chapters",
            "前三章年报全景点评",
            "极速精读",
            "专攻第二节核心财务指标与第三节管理层讨论与分析（MD&A），低 Token 数秒输出业务拆解、毛利率归因与风险变化。",
            "你是资深 A 股基本面投研分析师。请严格基于提供的年报原文切片（尤其是第二节核心财务指标和第三节 MD&A），输出结构化全景点评：\n1. 核心业绩快照（营收、归母净利润、扣非净利润、经营现金流及同比）\n2. 业务板块拆解与收入/毛利率变动归因\n3. 行业竞争格局与公司核心壁垒变化\n4. 管理层提及的关键风险与应对\n5. 值得继续深挖附注的 3 个问题\n每个关键数字必须附带 [YYYY年报 Pxx] 引用标记。",
        ),
        (
            "pb-three-statements-cashflow",
            "three_statements_cashflow",
            "三表联动与现金流排雷",
            "财务质量",
            "核对利润表与现金流量表、应收账款、存货、在建工程及有息负债联动关系，识别盈利质量风险。",
            "请基于检索到的年报三表与相关附注，完成现金流与资产负债表排雷分析：\n1. 净现比（经营现金流净额/归母净利润）与收现比变化\n2. 应收账款/票据/合同资产占营收比例及账龄异动\n3. 存货周转与跌价准备计提充分性\n4. 有息负债结构、现金短债比与资本开支强度\n5. 综合红/黄/绿灯评估。\n每个数据点必须标注 [YYYY年报 Pxx]。",
        ),
        (
            "pb-dividend-fcf-coverage",
            "dividend_fcf_coverage",
            "分红与自由现金流覆盖评估",
            "红利估值",
            "结合现金分红方案、资本开支与自由现金流，判断高股息可持续性与未来分红提升空间。",
            "请评估该公司的股东回报与分红可持续性：\n1. 近三年分红方案、股利支付率与分红承诺政策\n2. 自由现金流（经营现金流 - 购建固定资产等资本开支）对现金分红的覆盖倍数\n3. 账面货币资金/理财 vs 分红与偿债需求\n4. 回购注销与中期分红节奏变化\n5. 结论：红利确定性评级与关键监测指标。\n引用页码格式：[YYYY年报 Pxx]。",
        ),
        (
            "pb-footnotes-red-flags",
            "footnotes_red_flags",
            "附注异动与暗雷扫描",
            "风险扫描",
            "定向扫描商誉减值、前五大客户集中度、关联交易、对外担保、诉讼仲裁与会计政策变更。",
            "请基于年报附注检索结果，进行全面暗雷扫描：\n1. 商誉余额、占净资产比例及减值测试假设\n2. 前五大客户与供应商集中度及关联方占比\n3. 重大未决诉讼、对外担保、股权质押与受限资产\n4. 非经常性损益、政府补助与一次性投资收益依赖度\n5. 会计政策/估计变更及审计意见保留/强调事项\n明确列出发现的风险点及对应页码 [YYYY年报 Pxx]。",
        ),
    ];

    for (id, slug, name, category, desc, prompt) in builtins {
        conn.execute(
            "INSERT INTO playbooks (id, slug, name, category, description, prompt_template, is_builtin, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7)
             ON CONFLICT(slug) DO NOTHING",
            params![id, slug, name, category, desc, prompt, now],
        )?;
    }
    Ok(())
}

pub fn list_playbooks(conn: &Connection) -> Result<Vec<Playbook>> {
    let mut stmt = conn.prepare(
        "SELECT id, slug, name, category, description, prompt_template, is_builtin, updated_at
         FROM playbooks ORDER BY is_builtin DESC, id ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Playbook {
            id: r.get(0)?,
            slug: r.get(1)?,
            name: r.get(2)?,
            category: r.get(3)?,
            description: r.get(4)?,
            prompt_template: r.get(5)?,
            is_builtin: r.get::<_, i64>(6)? != 0,
            updated_at: r.get(7)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn get_setting(conn: &Connection, key: &str) -> Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM app_settings WHERE key = ?1",
        params![key],
        |r| r.get(0),
    )
    .optional()
    .map_err(Into::into)
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO app_settings (key, value, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, now],
    )?;
    Ok(())
}

pub fn load_app_settings(conn: &Connection) -> Result<AppSettings> {
    let raw = get_setting(conn, "app_settings_json")?;
    let mut settings = if let Some(json) = raw {
        serde_json::from_str::<AppSettings>(&json).unwrap_or_default()
    } else {
        AppSettings::default()
    };

    // Migrate retired deepseek-chat defaults to deepseek-flash
    if settings.llm_model.trim().eq_ignore_ascii_case("deepseek-chat")
        || (settings.llm_provider == "deepseek" && settings.llm_model.trim().is_empty())
    {
        settings.llm_model = "deepseek-flash".to_string();
    }
    if settings
        .llm_fast_model
        .trim()
        .eq_ignore_ascii_case("deepseek-chat")
        || (settings.llm_provider == "deepseek" && settings.llm_fast_model.trim().is_empty())
    {
        settings.llm_fast_model = "deepseek-flash".to_string();
    }
    settings.dev_env_fallback_active = false;
    settings.dev_env_fallback_provider = String::new();
    Ok(settings)
}

pub fn save_app_settings(conn: &Connection, settings: &AppSettings) -> Result<()> {
    let mut clean = settings.clone();
    clean.dev_env_fallback_active = false;
    clean.dev_env_fallback_provider = String::new();
    let json = serde_json::to_string(&clean)?;
    set_setting(conn, "app_settings_json", &json)
}

/// Pure parser for `.env.local` files (supports comments, `export `, single/double quotes).
pub fn parse_env_local_content(content: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let line = trimmed.strip_prefix("export ").unwrap_or(trimmed).trim();
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        if key.is_empty() {
            continue;
        }
        let val = v.trim();
        let unquoted = if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            &val[1..val.len() - 1]
        } else {
            val
        };
        map.insert(key.to_string(), unquoted.trim().to_string());
    }
    map
}

/// Apply `.env.local` / environment fallback variables to `settings` when `llm_api_key` is empty.
/// Returns a human-readable source label if fallback was applied.
pub fn apply_dev_env_fallback_from_map(
    settings: &mut AppSettings,
    vars: &HashMap<String, String>,
) -> Option<String> {
    if !settings.llm_api_key.trim().is_empty() {
        return None;
    }
    let key = vars
        .get("DEEPSEEK_API_KEY")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())?;

    if settings.llm_provider.trim().is_empty() || settings.llm_provider.trim() == "none" {
        settings.llm_provider = "deepseek".to_string();
    }
    settings.llm_api_key = key.to_string();

    if let Some(base_url) = vars
        .get("DEEPSEEK_BASE_URL")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        settings.llm_base_url = base_url.to_string();
    } else if settings.llm_base_url.trim().is_empty() {
        settings.llm_base_url = "https://api.deepseek.com/v1".to_string();
    }

    if let Some(model) = vars
        .get("DEEPSEEK_MODEL")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        settings.llm_model = model.to_string();
        settings.llm_fast_model = model.to_string();
    } else {
        if settings.llm_model.trim().is_empty()
            || settings.llm_model.trim().eq_ignore_ascii_case("deepseek-chat")
        {
            settings.llm_model = "deepseek-flash".to_string();
        }
        if settings.llm_fast_model.trim().is_empty()
            || settings
                .llm_fast_model
                .trim()
                .eq_ignore_ascii_case("deepseek-chat")
        {
            settings.llm_fast_model = "deepseek-flash".to_string();
        }
    }

    settings.dev_env_fallback_active = true;
    settings.dev_env_fallback_provider = "deepseek".to_string();
    Some("DEEPSEEK_API_KEY (开发态兜底)".to_string())
}

#[cfg(debug_assertions)]
pub fn apply_dev_env_fallback(settings: &mut AppSettings) -> Option<String> {
    if !settings.llm_api_key.trim().is_empty() {
        return None;
    }
    if std::env::var("NBT_DISABLE_DEV_ENV_FALLBACK").ok().as_deref() == Some("1") {
        return None;
    }
    let mut vars: HashMap<String, String> = HashMap::new();
    for k in ["DEEPSEEK_API_KEY", "DEEPSEEK_BASE_URL", "DEEPSEEK_MODEL"] {
        if let Ok(v) = std::env::var(k) {
            if !v.trim().is_empty() {
                vars.insert(k.to_string(), v);
            }
        }
    }
    if !vars.contains_key("DEEPSEEK_API_KEY") {
        let mut candidates = Vec::new();
        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd.join(".env.local"));
            if let Some(parent) = cwd.parent() {
                candidates.push(parent.join(".env.local"));
            }
        }
        candidates.push(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join(".env.local"),
        );
        for path in candidates {
            if let Ok(content) = std::fs::read_to_string(&path) {
                let parsed = parse_env_local_content(&content);
                for (k, v) in parsed {
                    vars.entry(k).or_insert(v);
                }
                if vars.contains_key("DEEPSEEK_API_KEY") {
                    break;
                }
            }
        }
    }
    apply_dev_env_fallback_from_map(settings, &vars)
}

#[cfg(not(debug_assertions))]
pub fn apply_dev_env_fallback(_settings: &mut AppSettings) -> Option<String> {
    // Release / packaged installer builds MUST NEVER read workspace .env.local
    None
}

/// Check whether dev-mode `.env.local` or env var fallback would activate without mutating `settings`.
pub fn detect_dev_env_fallback(settings: &AppSettings) -> Option<String> {
    let mut cloned = settings.clone();
    apply_dev_env_fallback(&mut cloned)
}

/// Load effective settings from SQLite plus dev-only `.env.local` / `DEEPSEEK_API_KEY` fallback.
pub fn load_effective_app_settings(conn: &Connection) -> Result<AppSettings> {
    let mut settings = load_app_settings(conn)?;
    let _ = apply_dev_env_fallback(&mut settings);
    Ok(settings)
}

pub fn infer_a_market(code: &str) -> &'static str {
    let c = code.trim();
    if c.starts_with('6') || c.starts_with('9') {
        if c.starts_with("92") {
            "A_BJ"
        } else {
            "A_SH"
        }
    } else if c.starts_with('0') || c.starts_with('3') {
        "A_SZ"
    } else if c.starts_with('8') || c.starts_with('4') {
        "A_BJ"
    } else if c.len() == 5 && c.chars().all(|ch| ch.is_ascii_digit()) {
        "HK"
    } else if c.chars().all(|ch| ch.is_ascii_alphabetic()) {
        "US"
    } else {
        "A_SZ"
    }
}

pub fn make_company_id(market: &str, code: &str) -> String {
    format!("{}:{}", market, code.trim().to_uppercase())
}

pub fn upsert_company(conn: &Connection, c: &Company) -> Result<()> {
    conn.execute(
        "INSERT INTO companies (
            id, market, code, name, pinyin, org_id, industry, currency, accounting_standard,
            in_watchlist, latest_price, latest_pe_ttm, latest_pb_mrq, total_market_cap, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
        ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            pinyin = CASE WHEN excluded.pinyin <> '' THEN excluded.pinyin ELSE companies.pinyin END,
            org_id = COALESCE(excluded.org_id, companies.org_id),
            industry = COALESCE(excluded.industry, companies.industry),
            in_watchlist = CASE WHEN excluded.in_watchlist = 1 THEN 1 ELSE companies.in_watchlist END,
            latest_price = COALESCE(excluded.latest_price, companies.latest_price),
            latest_pe_ttm = COALESCE(excluded.latest_pe_ttm, companies.latest_pe_ttm),
            latest_pb_mrq = COALESCE(excluded.latest_pb_mrq, companies.latest_pb_mrq),
            total_market_cap = COALESCE(excluded.total_market_cap, companies.total_market_cap),
            updated_at = excluded.updated_at",
        params![
            c.id,
            c.market,
            c.code,
            c.name,
            c.pinyin,
            c.org_id,
            c.industry,
            c.currency,
            c.accounting_standard,
            if c.in_watchlist { 1 } else { 0 },
            c.latest_price,
            c.latest_pe_ttm,
            c.latest_pb_mrq,
            c.total_market_cap,
            c.updated_at,
        ],
    )?;
    Ok(())
}

pub fn get_company_by_id(conn: &Connection, id: &str) -> Result<Option<Company>> {
    conn.query_row(
        "SELECT id, market, code, name, pinyin, org_id, industry, currency, accounting_standard,
                in_watchlist, latest_price, latest_pe_ttm, latest_pb_mrq, total_market_cap, updated_at
         FROM companies WHERE id = ?1",
        params![id],
        row_to_company,
    )
    .optional()
    .map_err(Into::into)
}

pub fn get_company_by_code(conn: &Connection, code: &str) -> Result<Option<Company>> {
    let trimmed = code.trim().to_uppercase();
    conn.query_row(
        "SELECT id, market, code, name, pinyin, org_id, industry, currency, accounting_standard,
                in_watchlist, latest_price, latest_pe_ttm, latest_pb_mrq, total_market_cap, updated_at
         FROM companies WHERE UPPER(code) = ?1 OR id = ?1 LIMIT 1",
        params![trimmed],
        row_to_company,
    )
    .optional()
    .map_err(Into::into)
}

pub fn list_companies(conn: &Connection, watchlist_only: bool) -> Result<Vec<Company>> {
    let sql = if watchlist_only {
        "SELECT id, market, code, name, pinyin, org_id, industry, currency, accounting_standard,
                in_watchlist, latest_price, latest_pe_ttm, latest_pb_mrq, total_market_cap, updated_at
         FROM companies WHERE in_watchlist = 1 ORDER BY code ASC"
    } else {
        "SELECT id, market, code, name, pinyin, org_id, industry, currency, accounting_standard,
                in_watchlist, latest_price, latest_pe_ttm, latest_pb_mrq, total_market_cap, updated_at
         FROM companies ORDER BY in_watchlist DESC, code ASC"
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], row_to_company)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn row_to_company(r: &rusqlite::Row<'_>) -> rusqlite::Result<Company> {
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
}

pub fn parse_bbox(raw: Option<String>) -> BBox {
    raw.and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}
