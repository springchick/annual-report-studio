use crate::db::{load_effective_app_settings, open_database, parse_bbox};
use crate::llm::{
    call_llm_json_value, global_breaker, resolve_chat_endpoint, CircuitBreaker, RetryPolicy,
};
use crate::metrics::{query_metrics, unit_scale_multiplier};
use crate::models::{
    AppSettings, BBox, FinancialMetric, PromiseAuditRecord, PromiseAuditRunResult,
    PromiseMetricSnapshot, ReportRecord, SearchHit,
};
use crate::pdf::pdfium::is_noise_chunk;
use crate::rag::embedder::LocalEmbedder;
use crate::rag::fts::SearchScope;
use crate::rag::hybrid::{get_report_record, hybrid_search_scoped};
use anyhow::{anyhow, Result};
use chrono::Utc;
use rusqlite::{params, Connection};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

const BASE_PROMISE_QUERIES: &[&str] = &[
    "经营计划 发展战略 营业收入目标 预算 未来展望",
    "产量计划 销量目标 产能规划 资本开支 投资计划 固定资产投资",
    "分红规划 股东回报 现金分红 利润分配 新业务 研发投入",
];

const TARGET_ACTUAL_QUERIES: &[&str] = &[
    "经营情况 营业收入 归母净利润 经营计划 完成 达成",
    "产量 销量 产能利用率 资本开支 投资项目 固定资产投资",
    "利润分配 现金分红 股利支付率 股东回报 新业务 研发投入",
];

const PROMISE_CUE_WORDS: &[&str] = &[
    "经营计划",
    "发展战略",
    "营收目标",
    "收入目标",
    "业绩目标",
    "产量计划",
    "销量目标",
    "产能规划",
    "资本开支",
    "资本性支出",
    "投资计划",
    "分红规划",
    "股东回报",
    "现金分红",
    "新业务",
    "力争",
    "预计实现",
    "计划实现",
    "拟投入",
    "目标",
];

#[derive(Debug, Clone)]
struct PreparedPromiseAuditContext {
    company_id: String,
    base_report: ReportRecord,
    target_report: ReportRecord,
    base_hits: Vec<SearchHit>,
    target_hits: Vec<SearchHit>,
    all_snapshots: Vec<PromiseMetricSnapshot>,
    settings: AppSettings,
}

/// Build dual-year `PromiseMetricSnapshot` list strictly read-only from SQLite `financial_metrics`.
/// Never modifies any metric rows (including `human_verified`).
pub fn build_dual_year_metric_snapshots(
    conn: &Connection,
    company_id: &str,
    base_fiscal_year: i32,
    target_fiscal_year: i32,
) -> Result<Vec<PromiseMetricSnapshot>> {
    let metrics = query_metrics(conn, company_id, true)?;
    Ok(compute_metric_snapshots_from_list(
        &metrics,
        base_fiscal_year,
        target_fiscal_year,
    ))
}

pub fn compute_metric_snapshots_from_list(
    metrics: &[FinancialMetric],
    base_fiscal_year: i32,
    target_fiscal_year: i32,
) -> Vec<PromiseMetricSnapshot> {
    let mut by_key: BTreeMap<String, (Option<&FinancialMetric>, Option<&FinancialMetric>)> =
        BTreeMap::new();
    for m in metrics {
        if m.fiscal_year == base_fiscal_year {
            by_key.entry(m.metric_key.clone()).or_insert((None, None)).0 = Some(m);
        } else if m.fiscal_year == target_fiscal_year {
            by_key.entry(m.metric_key.clone()).or_insert((None, None)).1 = Some(m);
        }
    }

    let mut out = Vec::new();
    for (key, (base_opt, target_opt)) in by_key {
        let Some(ref_m) = target_opt.or(base_opt) else {
            continue;
        };
        let unit_scale = ref_m.unit_scale.clone();
        let target_mult = unit_scale_multiplier(&unit_scale);

        let base_val_display = base_opt.and_then(|b| {
            let v = b.value_num?;
            if let (Some(bm), Some(tm)) = (unit_scale_multiplier(&b.unit_scale), target_mult) {
                if (bm - tm).abs() > 1e-9 && tm > 0.0 {
                    return Some(v * bm / tm);
                }
            }
            Some(v)
        });
        let target_val_display = target_opt.and_then(|t| t.value_num);

        let yoy_pct = match (base_val_display, target_val_display) {
            (Some(b), Some(t)) if b.abs() > 1e-9 => {
                let pct = (t - b) / b.abs() * 100.0;
                Some((pct * 100.0).round() / 100.0)
            }
            _ => None,
        };
        let human_verified = base_opt.map(|m| m.human_verified).unwrap_or(false)
            || target_opt.map(|m| m.human_verified).unwrap_or(false);

        out.push(PromiseMetricSnapshot {
            metric_key: key,
            metric_label: ref_m.metric_label.clone(),
            base_value: base_val_display,
            target_value: target_val_display,
            unit_scale,
            yoy_pct,
            human_verified,
        });
    }

    out.sort_by_key(|s| crate::metrics::metric_sort_order(&s.metric_key));
    out
}

fn collect_narrative_hits(
    conn: &Connection,
    embedder: Option<&LocalEmbedder>,
    company_id: &str,
    report: &ReportRecord,
    queries: &[&str],
    fallback_keywords: &[&str],
    max_hits: usize,
) -> Result<Vec<SearchHit>> {
    let mut seen: HashSet<i64> = HashSet::new();
    let mut collected: Vec<SearchHit> = Vec::new();

    for q in queries {
        let hits = hybrid_search_scoped(
            conn,
            embedder,
            q,
            Some(company_id),
            Some(&report.id),
            SearchScope::Narrative,
            8,
        )?;
        for h in hits {
            if is_noise_chunk(&h.content) {
                continue;
            }
            if seen.insert(h.chunk_id) {
                collected.push(h);
            }
        }
    }

    // Supplement via direct narrative chunk scan if hybrid search returned few chunks
    if collected.len() < max_hits {
        let mut stmt = conn.prepare(
            "SELECT c.id, c.report_id, r.title, r.fiscal_year, c.page_number,
                    s.title, c.chunk_type, c.content, c.bbox_json
             FROM report_chunks c
             JOIN reports r ON r.id = c.report_id
             LEFT JOIN report_sections s ON s.id = c.section_id
             WHERE c.report_id = ?1
             ORDER BY c.page_number ASC, c.chunk_index ASC
             LIMIT 400",
        )?;
        let rows = stmt.query_map(params![report.id], |r| {
            let bbox_raw: Option<String> = r.get(8)?;
            Ok(SearchHit {
                chunk_id: r.get(0)?,
                report_id: r.get(1)?,
                report_title: r.get(2)?,
                fiscal_year: r.get(3)?,
                page_number: r.get(4)?,
                section_title: r.get(5)?,
                chunk_type: r.get(6)?,
                content: r.get(7)?,
                bbox: parse_bbox(bbox_raw),
                score: 0.0,
                bm25_rank: None,
                vec_rank: None,
            })
        })?;

        let mut scored_extra: Vec<(usize, SearchHit)> = Vec::new();
        for item in rows.flatten() {
            if seen.contains(&item.chunk_id) || is_noise_chunk(&item.content) {
                continue;
            }
            if item
                .section_title
                .as_deref()
                .map(crate::rag::fts::is_financial_report_section_title)
                .unwrap_or(false)
            {
                continue;
            }
            let kw_hits = fallback_keywords
                .iter()
                .filter(|kw| item.content.contains(**kw))
                .count();
            if kw_hits > 0 {
                scored_extra.push((kw_hits, item));
            }
        }
        scored_extra.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.page_number.cmp(&b.1.page_number)));
        for (_, h) in scored_extra {
            if collected.len() >= max_hits {
                break;
            }
            if seen.insert(h.chunk_id) {
                collected.push(h);
            }
        }
    }

    collected.truncate(max_hits);
    collected.sort_by_key(|h| (h.page_number, h.chunk_id));
    Ok(collected)
}

fn prepare_audit_context(
    conn: &Connection,
    embedder: Option<&LocalEmbedder>,
    settings_override: Option<&AppSettings>,
    company_id: &str,
    base_report_id: &str,
    target_report_id: &str,
) -> Result<PreparedPromiseAuditContext> {
    if base_report_id == target_report_id {
        return Err(anyhow!("基准年报与对比年报不能为同一份报告"));
    }
    let base_report = get_report_record(conn, base_report_id)?
        .ok_or_else(|| anyhow!("未找到基准年报记录: {}", base_report_id))?;
    let target_report = get_report_record(conn, target_report_id)?
        .ok_or_else(|| anyhow!("未找到对比年报记录: {}", target_report_id))?;

    if base_report.company_id != company_id || target_report.company_id != company_id {
        return Err(anyhow!("所选年报不属于当前公司"));
    }

    let base_hits = collect_narrative_hits(
        conn,
        embedder,
        company_id,
        &base_report,
        BASE_PROMISE_QUERIES,
        PROMISE_CUE_WORDS,
        18,
    )?;
    let target_hits = collect_narrative_hits(
        conn,
        embedder,
        company_id,
        &target_report,
        TARGET_ACTUAL_QUERIES,
        &[
            "营业收入",
            "净利润",
            "产量",
            "销量",
            "资本开支",
            "投资",
            "分红",
            "现金分红",
            "新业务",
            "完成",
            "达成",
            "同比",
        ],
        18,
    )?;

    let all_snapshots = build_dual_year_metric_snapshots(
        conn,
        company_id,
        base_report.fiscal_year,
        target_report.fiscal_year,
    )?;

    let settings = match settings_override {
        Some(s) => s.clone(),
        None => load_effective_app_settings(conn)?,
    };

    Ok(PreparedPromiseAuditContext {
        company_id: company_id.to_string(),
        base_report,
        target_report,
        base_hits,
        target_hits,
        all_snapshots,
        settings,
    })
}

fn normalize_category(raw: &str) -> String {
    match raw.trim().to_lowercase().as_str() {
        "revenue" | "营收" | "业绩" => "revenue".to_string(),
        "production" | "产销" | "产能" | "产量" => "production".to_string(),
        "capex" | "资本开支" | "投资" => "capex".to_string(),
        "new_business" | "新业务" | "战略" => "new_business".to_string(),
        "dividend" | "分红" | "股东回报" => "dividend".to_string(),
        _ => "other".to_string(),
    }
}

fn normalize_status(raw: &str) -> String {
    match raw.trim().to_lowercase().as_str() {
        "fulfilled" | "已兑现" | "兑现" => "fulfilled".to_string(),
        "partial" | "部分兑现" => "partial".to_string(),
        "unfulfilled" | "未兑现" => "unfulfilled".to_string(),
        "scope_changed" | "口径变更" => "scope_changed".to_string(),
        _ => "partial".to_string(),
    }
}

fn snapshots_for_category(
    all: &[PromiseMetricSnapshot],
    category: &str,
    explicit_keys: &[String],
) -> Vec<PromiseMetricSnapshot> {
    if !explicit_keys.is_empty() {
        let mut chosen: Vec<PromiseMetricSnapshot> = all
            .iter()
            .filter(|s| explicit_keys.iter().any(|k| k == &s.metric_key))
            .cloned()
            .collect();
        if !chosen.is_empty() {
            chosen.truncate(4);
            return chosen;
        }
    }

    let preferred: &[&str] = match category {
        "revenue" => &["revenue", "net_income_parent", "net_income_deducted", "gross_margin"],
        "capex" => &["capex", "investing_cash_flow", "operating_cash_flow", "free_cash_flow"],
        "dividend" => &[
            "cash_dividend_total",
            "dividend_per_share",
            "dividend_payout_ratio",
            "free_cash_flow",
        ],
        "production" | "new_business" => &["revenue", "operating_cost", "gross_margin", "capex"],
        _ => &["revenue", "net_income_parent", "operating_cash_flow"],
    };

    let mut chosen: Vec<PromiseMetricSnapshot> = all
        .iter()
        .filter(|s| preferred.contains(&s.metric_key.as_str()))
        .cloned()
        .collect();
    chosen.truncate(4);
    chosen
}

fn classify_promise_category(text: &str) -> &'static str {
    if text.contains("分红")
        || text.contains("股利")
        || text.contains("股东回报")
        || text.contains("利润分配")
        || text.contains("回购")
    {
        "dividend"
    } else if text.contains("资本开支")
        || text.contains("资本性支出")
        || text.contains("固定资产投资")
        || text.contains("投资计划")
        || text.contains("扩产")
        || text.contains("研发投入")
    {
        "capex"
    } else if text.contains("产量")
        || text.contains("销量")
        || text.contains("产能")
        || text.contains("出货")
        || text.contains("交付")
    {
        "production"
    } else if text.contains("营业收入")
        || text.contains("营收")
        || text.contains("净利润")
        || text.contains("业绩目标")
        || text.contains("收入目标")
        || text.contains("毛利率")
    {
        "revenue"
    } else if text.contains("新业务")
        || text.contains("新产品")
        || text.contains("出海")
        || text.contains("第二曲线")
        || text.contains("战略布局")
        || text.contains("数字化")
        || text.contains("转型")
    {
        "new_business"
    } else {
        "other"
    }
}

fn extract_metric_hint(text: &str) -> Option<String> {
    static NUM_HINT_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = NUM_HINT_RE.get_or_init(|| {
        regex::Regex::new(
            r"(?:增长|达到|实现|不低于|不超过|约|预计|计划|力争|拟投入|分红率?)[^。；\n]{0,12}\d+(?:\.\d+)?(?:%|亿元|万元|万吨|万台|万套|元/股|倍)",
        )
        .unwrap()
    });
    re.find(text).map(|m| m.as_str().trim().to_string())
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

fn make_promise_title(category: &str, text: &str, fiscal_year: i32) -> String {
    let cat_label = match category {
        "revenue" => "营收与业绩目标",
        "production" => "产销与产能规划",
        "capex" => "资本开支与投资计划",
        "new_business" => "新业务与战略推进",
        "dividend" => "现金分红与股东回报",
        _ => "年度经营计划承诺",
    };
    if let Some(hint) = extract_metric_hint(text) {
        format!("{}年{}（{}）", fiscal_year, cat_label, truncate_chars(&hint, 18))
    } else {
        format!("{}年{}", fiscal_year, cat_label)
    }
}

fn score_target_match(base_text: &str, category: &str, target_text: &str) -> usize {
    let cat_words: &[&str] = match category {
        "revenue" => &["营业收入", "营收", "净利润", "同比", "增长", "完成", "达成"],
        "production" => &["产量", "销量", "产能", "产销量", "交付", "出货"],
        "capex" => &["资本开支", "资本性支出", "投资", "在建工程", "研发投入", "固定资产"],
        "dividend" => &["分红", "现金分红", "股利", "利润分配", "股利支付率", "回报"],
        "new_business" => &["新业务", "新产品", "出海", "战略", "转型", "推进"],
        _ => &["经营计划", "完成", "达成", "实现", "推进"],
    };
    let mut score = cat_words
        .iter()
        .filter(|w| target_text.contains(**w))
        .count()
        * 3;

    // Shared 2-character Chinese keywords from base snippet
    let base_chars: Vec<char> = base_text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut seen_bi = HashSet::new();
    for w in base_chars.windows(2) {
        let s: String = w.iter().collect();
        if s.chars().all(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)) && seen_bi.insert(s.clone()) {
            if target_text.contains(&s) {
                score += 1;
            }
        }
    }
    score
}

fn run_offline_heuristic_audit(
    ctx: &PreparedPromiseAuditContext,
    warning_msg: String,
) -> PromiseAuditRunResult {
    let now = Utc::now().to_rfc3339();
    let mut items: Vec<PromiseAuditRecord> = Vec::new();
    let mut used_chunks: HashSet<i64> = HashSet::new();

    // Rank base hits by promise cue density
    let mut ranked_base: Vec<(usize, &SearchHit)> = ctx
        .base_hits
        .iter()
        .map(|h| {
            let cue_score = PROMISE_CUE_WORDS
                .iter()
                .filter(|kw| h.content.contains(**kw))
                .count();
            (cue_score, h)
        })
        .filter(|(score, _)| *score > 0)
        .collect();
    ranked_base.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.page_number.cmp(&b.1.page_number)));

    // If no explicit cue words matched, still fall back to top 3 base hits so UI stays actionable
    if ranked_base.is_empty() {
        for h in ctx.base_hits.iter().take(3) {
            ranked_base.push((1, h));
        }
    }

    for (_, bh) in ranked_base {
        if items.len() >= 8 {
            break;
        }
        if !used_chunks.insert(bh.chunk_id) {
            continue;
        }

        let category = classify_promise_category(&bh.content);
        let hint = extract_metric_hint(&bh.content);
        let snapshots = snapshots_for_category(&ctx.all_snapshots, category, &[]);

        let best_target = ctx
            .target_hits
            .iter()
            .max_by_key(|th| score_target_match(&bh.content, category, &th.content));

        let target_text = best_target
            .map(|t| t.content.as_str())
            .unwrap_or("");

        // Deterministic verdict heuristic combining target disclosure cues + SQLite financial metrics
        let primary_yoy = snapshots.first().and_then(|s| s.yoy_pct);
        let (status, verdict_reason) = if target_text.contains("口径变更")
            || target_text.contains("调整统计口径")
            || target_text.contains("不再披露")
            || target_text.contains("会计政策变更")
        {
            (
                "scope_changed".to_string(),
                "次年披露文本出现口径/披露方式调整表述，建议点击双年原页核对具体统计口径。".to_string(),
            )
        } else if target_text.contains("未达预期")
            || target_text.contains("未完成")
            || target_text.contains("推迟")
            || target_text.contains("暂停")
            || primary_yoy.map(|y| y < -10.0).unwrap_or(false)
        {
            (
                "unfulfilled".to_string(),
                match primary_yoy {
                    Some(y) => format!(
                        "离线规则核验：次年披露出现放缓/未达成信号，且关联财务指标同比变动 {:.2}%，建议对照双年原页复核。",
                        y
                    ),
                    None => "离线规则核验：次年披露文本出现未完成/推迟/下滑表述，建议点击双年原页复核。".to_string(),
                },
            )
        } else if target_text.contains("超额完成")
            || target_text.contains("顺利完成")
            || target_text.contains("如期达成")
            || target_text.contains("达成目标")
            || primary_yoy.map(|y| y >= 8.0).unwrap_or(false)
        {
            (
                "fulfilled".to_string(),
                match primary_yoy {
                    Some(y) => format!(
                        "离线规则核验：次年披露显示积极推进/达成，关联 SQLite 财务指标同比变动 {:+.2}%。",
                        y
                    ),
                    None => "离线规则核验：次年披露文本包含完成/达成表述，建议点击原页核实细节。".to_string(),
                },
            )
        } else {
            (
                "partial".to_string(),
                match primary_yoy {
                    Some(y) => format!(
                        "离线规则核验：已关联次年对应披露与 SQLite 财务指标（同比 {:+.2}%），待进一步人工或 LLM 精核。",
                        y
                    ),
                    None => "离线规则核验：已定位基准年计划与次年对应披露原文，建议配置付费 API Key 开启深度语义核验或直接点击原页对照。".to_string(),
                },
            )
        };

        let actual_result_text = match best_target {
            Some(th) => truncate_chars(&th.content, 240),
            None => "次年年报正文中暂未检索到直接对应段落，请结合财务指标与原页核实。".to_string(),
        };

        items.push(PromiseAuditRecord {
            id: format!("pa-{}", uuid::Uuid::new_v4()),
            company_id: ctx.company_id.clone(),
            base_report_id: ctx.base_report.id.clone(),
            target_report_id: ctx.target_report.id.clone(),
            base_fiscal_year: ctx.base_report.fiscal_year,
            target_fiscal_year: ctx.target_report.fiscal_year,
            category: category.to_string(),
            promise_title: make_promise_title(category, &bh.content, ctx.base_report.fiscal_year),
            promise_text: truncate_chars(&bh.content, 260),
            target_metric_hint: hint,
            actual_result_text,
            metric_snapshots: snapshots,
            status,
            verdict_reason,
            base_source_page: Some(bh.page_number),
            base_source_bbox: Some(bh.bbox.clone()),
            base_source_snippet: Some(truncate_chars(&bh.content, 160)),
            target_source_page: best_target.map(|t| t.page_number),
            target_source_bbox: best_target.map(|t| t.bbox.clone()),
            target_source_snippet: best_target.map(|t| truncate_chars(&t.content, 160)),
            provider_used: Some("offline_heuristic".to_string()),
            created_at: now.clone(),
            updated_at: now.clone(),
        });
    }

    PromiseAuditRunResult {
        company_id: ctx.company_id.clone(),
        base_report_id: ctx.base_report.id.clone(),
        target_report_id: ctx.target_report.id.clone(),
        base_fiscal_year: ctx.base_report.fiscal_year,
        target_fiscal_year: ctx.target_report.fiscal_year,
        provider_used: "offline_heuristic".to_string(),
        items,
        warning: Some(warning_msg),
    }
}

fn build_llm_audit_prompts(ctx: &PreparedPromiseAuditContext) -> (String, String) {
    let system_prompt = "你是严谨的上市企业年报「管理层承诺兑现（画饼核验）」投研审计专家。\
你必须严格依据提供的基准年报原文切片 [B1..Bn]、次年年报原文切片 [T1..Tm] 以及本地 SQLite 结构化财务指标表进行逐条对账，严禁编造任何未出现的数据或承诺。\
请只输出合法 JSON 对象，格式如下：\n\
{\n\
  \"audits\": [\n\
    {\n\
      \"category\": \"revenue|production|capex|new_business|dividend|other\",\n\
      \"promise_title\": \"简明承诺标题（12-26字）\",\n\
      \"promise_text\": \"基准年报中管理层提出的具体承诺/经营计划要点\",\n\
      \"target_metric_hint\": \"定量目标摘要（如 营收增长15%，可为 null）\",\n\
      \"actual_result_text\": \"次年年报实际披露完成情况与关键数字\",\n\
      \"status\": \"fulfilled|partial|unfulfilled|scope_changed\",\n\
      \"verdict_reason\": \"客观清晰的核验判词（30-100字）\",\n\
      \"base_hit_index\": 1,\n\
      \"target_hit_index\": 1,\n\
      \"metric_keys\": [\"revenue\"]\n\
    }\n\
  ]\n\
}\n\
状态定义：fulfilled=已兑现/超额完成，partial=部分兑现/进展中，unfulfilled=未兑现/明显不及预期，scope_changed=统计口径变更或不再披露。";

    let mut user = format!(
        "请对以下公司双年年报执行管理层「画饼核验」：\n- 基准年报：{}年（{}）\n- 对比年报：{}年（{}）\n\n",
        ctx.base_report.fiscal_year,
        ctx.base_report.title,
        ctx.target_report.fiscal_year,
        ctx.target_report.title
    );

    user.push_str("### 一、SQLite 双年核心财务指标快照（优先采纳「已人工锁定」数据）\n");
    if ctx.all_snapshots.is_empty() {
        user.push_str("（暂无已入库结构化财务指标，请仅依据双年原文切片对账）\n\n");
    } else {
        user.push_str(&format!(
            "| metric_key | 指标名称 | {}年 | {}年 | 单位 | 同比 | 状态 |\n| --- | --- | ---: | ---: | :---: | ---: | :---: |\n",
            ctx.base_report.fiscal_year, ctx.target_report.fiscal_year
        ));
        for s in ctx.all_snapshots.iter().take(24) {
            let bv = s
                .base_value
                .map(|v| format!("{:.2}", v))
                .unwrap_or_else(|| "--".to_string());
            let tv = s
                .target_value
                .map(|v| format!("{:.2}", v))
                .unwrap_or_else(|| "--".to_string());
            let yoy = s
                .yoy_pct
                .map(|v| format!("{:+.2}%", v))
                .unwrap_or_else(|| "--".to_string());
            let lock = if s.human_verified { "已人工锁定" } else { "自动抽取" };
            user.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} |\n",
                s.metric_key, s.metric_label, bv, tv, s.unit_scale, yoy, lock
            ));
        }
        user.push('\n');
    }

    user.push_str(&format!(
        "### 二、基准年报（{}年）经营计划与承诺高信号切片\n",
        ctx.base_report.fiscal_year
    ));
    for (idx, h) in ctx.base_hits.iter().enumerate() {
        let sec = h.section_title.as_deref().unwrap_or("正文");
        user.push_str(&format!(
            "[B{}] (P{} · {}) {}\n\n",
            idx + 1,
            h.page_number,
            sec,
            truncate_chars(&h.content, 500)
        ));
    }

    user.push_str(&format!(
        "### 三、次年年报（{}年）实际经营结果披露切片\n",
        ctx.target_report.fiscal_year
    ));
    for (idx, h) in ctx.target_hits.iter().enumerate() {
        let sec = h.section_title.as_deref().unwrap_or("正文");
        user.push_str(&format!(
            "[T{}] (P{} · {}) {}\n\n",
            idx + 1,
            h.page_number,
            sec,
            truncate_chars(&h.content, 500)
        ));
    }

    user.push_str("请抽取 3~8 条最具价值的承诺/计划并逐条核验，确保 `base_hit_index`（1..N）和 `target_hit_index`（1..M）准确指向上述编号切片。");
    (system_prompt.to_string(), user)
}

fn parse_llm_audits_json(
    val: &Value,
    ctx: &PreparedPromiseAuditContext,
    provider_tag: &str,
) -> Result<Vec<PromiseAuditRecord>> {
    let arr = val
        .get("audits")
        .and_then(|v| v.as_array())
        .or_else(|| val.as_array())
        .ok_or_else(|| anyhow!("LLM 核验返回缺少 audits 数组"))?;

    let now = Utc::now().to_rfc3339();
    let mut out = Vec::new();

    for item in arr.iter().take(12) {
        let promise_title = item
            .get("promise_title")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("管理层经营承诺")
            .to_string();
        let promise_text = item
            .get("promise_text")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if promise_text.is_empty() && promise_title == "管理层经营承诺" {
            continue;
        }
        let category = item
            .get("category")
            .and_then(|v| v.as_str())
            .map(normalize_category)
            .unwrap_or_else(|| classify_promise_category(&promise_text).to_string());
        let status = item
            .get("status")
            .and_then(|v| v.as_str())
            .map(normalize_status)
            .unwrap_or_else(|| "partial".to_string());
        let target_metric_hint = item
            .get("target_metric_hint")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let actual_result_text = item
            .get("actual_result_text")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let verdict_reason = item
            .get("verdict_reason")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("")
            .to_string();

        let base_hit = item
            .get("base_hit_index")
            .and_then(|v| v.as_u64())
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| ctx.base_hits.get(i as usize))
            .or_else(|| ctx.base_hits.first());

        let target_hit = item
            .get("target_hit_index")
            .and_then(|v| v.as_u64())
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| ctx.target_hits.get(i as usize))
            .or_else(|| ctx.target_hits.first());

        let explicit_keys: Vec<String> = item
            .get("metric_keys")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let metric_snapshots =
            snapshots_for_category(&ctx.all_snapshots, &category, &explicit_keys);

        out.push(PromiseAuditRecord {
            id: format!("pa-{}", uuid::Uuid::new_v4()),
            company_id: ctx.company_id.clone(),
            base_report_id: ctx.base_report.id.clone(),
            target_report_id: ctx.target_report.id.clone(),
            base_fiscal_year: ctx.base_report.fiscal_year,
            target_fiscal_year: ctx.target_report.fiscal_year,
            category,
            promise_title,
            promise_text,
            target_metric_hint,
            actual_result_text,
            metric_snapshots,
            status,
            verdict_reason,
            base_source_page: base_hit.map(|h| h.page_number),
            base_source_bbox: base_hit.map(|h| h.bbox.clone()),
            base_source_snippet: base_hit.map(|h| truncate_chars(&h.content, 160)),
            target_source_page: target_hit.map(|h| h.page_number),
            target_source_bbox: target_hit.map(|h| h.bbox.clone()),
            target_source_snippet: target_hit.map(|h| truncate_chars(&h.content, 160)),
            provider_used: Some(provider_tag.to_string()),
            created_at: now.clone(),
            updated_at: now.clone(),
        });
    }

    if out.is_empty() {
        return Err(anyhow!("LLM 未返回有效承诺核验条目"));
    }
    Ok(out)
}

async fn execute_audit_async(
    ctx: PreparedPromiseAuditContext,
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
) -> PromiseAuditRunResult {
    if ctx.base_hits.is_empty() {
        return PromiseAuditRunResult {
            company_id: ctx.company_id,
            base_report_id: ctx.base_report.id,
            target_report_id: ctx.target_report.id,
            base_fiscal_year: ctx.base_report.fiscal_year,
            target_fiscal_year: ctx.target_report.fiscal_year,
            provider_used: "offline_heuristic".to_string(),
            items: Vec::new(),
            warning: Some("基准年报正文切片为空，请确认两份年报已完成解析索引。".to_string()),
        };
    }

    let Some(endpoint) = resolve_chat_endpoint(&ctx.settings) else {
        return run_offline_heuristic_audit(
            &ctx,
            "当前未配置付费 API Key，已启用离线确定性规则抽取候选承诺并关联 SQLite 财务指标，点击页码可直达双年 PDF 原页核验。".to_string(),
        );
    };

    if breaker.is_open() {
        return run_offline_heuristic_audit(
            &ctx,
            "付费 API 熔断保护触发中，已自动降级为离线确定性规则核验，可稍后重试深度核验。".to_string(),
        );
    }

    let (sys_prompt, user_prompt) = build_llm_audit_prompts(&ctx);
    let provider_tag = if ctx.settings.dev_env_fallback_active {
        format!("{} (dev-env)", endpoint.provider)
    } else {
        endpoint.provider.clone()
    };

    match call_llm_json_value(&endpoint, &sys_prompt, &user_prompt, retry, breaker).await {
        Ok(val) => match parse_llm_audits_json(&val, &ctx, &provider_tag) {
            Ok(items) => PromiseAuditRunResult {
                company_id: ctx.company_id,
                base_report_id: ctx.base_report.id,
                target_report_id: ctx.target_report.id,
                base_fiscal_year: ctx.base_report.fiscal_year,
                target_fiscal_year: ctx.target_report.fiscal_year,
                provider_used: provider_tag,
                items,
                warning: None,
            },
            Err(err) => run_offline_heuristic_audit(
                &ctx,
                format!("付费 API 返回结构解析异常（{}），已自动降级为离线确定性规则核验。", err),
            ),
        },
        Err(err) => run_offline_heuristic_audit(
            &ctx,
            format!("付费 API 调用失败（{}），已自动降级为离线确定性规则核验。", err),
        ),
    }
}

pub fn save_promise_audits_replacing_pair(
    conn: &Connection,
    company_id: &str,
    base_report_id: &str,
    target_report_id: &str,
    items: &[PromiseAuditRecord],
) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM promise_audits
         WHERE company_id = ?1 AND base_report_id = ?2 AND target_report_id = ?3",
        params![company_id, base_report_id, target_report_id],
    )?;

    {
        let mut stmt = tx.prepare(
            "INSERT INTO promise_audits (
                id, company_id, base_report_id, target_report_id,
                base_fiscal_year, target_fiscal_year, category,
                promise_title, promise_text, target_metric_hint,
                actual_result_text, metric_snapshot_json, status, verdict_reason,
                base_source_page, base_source_bbox_json, base_source_snippet,
                target_source_page, target_source_bbox_json, target_source_snippet,
                provider_used, created_at, updated_at
            ) VALUES (
                ?1, ?2, ?3, ?4,
                ?5, ?6, ?7,
                ?8, ?9, ?10,
                ?11, ?12, ?13, ?14,
                ?15, ?16, ?17,
                ?18, ?19, ?20,
                ?21, ?22, ?23
            )",
        )?;

        for rec in items {
            let metric_json = serde_json::to_string(&rec.metric_snapshots)?;
            let base_bbox_json = rec
                .base_source_bbox
                .as_ref()
                .and_then(|b| serde_json::to_string(b).ok());
            let target_bbox_json = rec
                .target_source_bbox
                .as_ref()
                .and_then(|b| serde_json::to_string(b).ok());
            stmt.execute(params![
                rec.id,
                rec.company_id,
                rec.base_report_id,
                rec.target_report_id,
                rec.base_fiscal_year,
                rec.target_fiscal_year,
                rec.category,
                rec.promise_title,
                rec.promise_text,
                rec.target_metric_hint,
                rec.actual_result_text,
                metric_json,
                rec.status,
                rec.verdict_reason,
                rec.base_source_page,
                base_bbox_json,
                rec.base_source_snippet,
                rec.target_source_page,
                target_bbox_json,
                rec.target_source_snippet,
                rec.provider_used,
                rec.created_at,
                rec.updated_at,
            ])?;
        }
    }

    tx.commit()?;
    Ok(())
}

/// Run management promise audit on an existing SQLite connection (ideal for single-thread tests / MCP).
pub async fn run_promise_audit_on_conn(
    conn: &Connection,
    embedder: Option<&LocalEmbedder>,
    settings_override: Option<&AppSettings>,
    company_id: &str,
    base_report_id: &str,
    target_report_id: &str,
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
) -> Result<PromiseAuditRunResult> {
    let ctx = prepare_audit_context(
        conn,
        embedder,
        settings_override,
        company_id,
        base_report_id,
        target_report_id,
    )?;
    let result = execute_audit_async(ctx, retry, breaker).await;
    save_promise_audits_replacing_pair(
        conn,
        &result.company_id,
        &result.base_report_id,
        &result.target_report_id,
        &result.items,
    )?;
    Ok(result)
}

/// `Send`-safe db-path entrypoint for Tauri async commands (never holds `rusqlite::Connection` or embedder across `.await`).
pub async fn run_promise_audit_for_db_path(
    db_path: &Path,
    embedder: Option<std::sync::Arc<LocalEmbedder>>,
    company_id: &str,
    base_report_id: &str,
    target_report_id: &str,
) -> Result<PromiseAuditRunResult> {
    let ctx = {
        let emb = embedder;
        let conn = open_database(db_path)?;
        prepare_audit_context(
            &conn,
            emb.as_deref(),
            None,
            company_id,
            base_report_id,
            target_report_id,
        )?
    };
    let result = execute_audit_async(ctx, RetryPolicy::default(), global_breaker()).await;
    {
        let conn = open_database(db_path)?;
        save_promise_audits_replacing_pair(
            &conn,
            &result.company_id,
            &result.base_report_id,
            &result.target_report_id,
            &result.items,
        )?;
    }
    Ok(result)
}

pub fn list_promise_audits(
    conn: &Connection,
    company_id: &str,
    base_report_id: Option<&str>,
    target_report_id: Option<&str>,
) -> Result<Vec<PromiseAuditRecord>> {
    let mut sql = String::from(
        "SELECT id, company_id, base_report_id, target_report_id,
                base_fiscal_year, target_fiscal_year, category,
                promise_title, promise_text, target_metric_hint,
                actual_result_text, metric_snapshot_json, status, verdict_reason,
                base_source_page, base_source_bbox_json, base_source_snippet,
                target_source_page, target_source_bbox_json, target_source_snippet,
                provider_used, created_at, updated_at
         FROM promise_audits
         WHERE company_id = ?1",
    );
    let mut bind_vals: Vec<rusqlite::types::Value> = vec![company_id.to_string().into()];
    if let Some(brid) = base_report_id.filter(|s| !s.trim().is_empty()) {
        sql.push_str(&format!(" AND base_report_id = ?{}", bind_vals.len() + 1));
        bind_vals.push(brid.to_string().into());
    }
    if let Some(trid) = target_report_id.filter(|s| !s.trim().is_empty()) {
        sql.push_str(&format!(" AND target_report_id = ?{}", bind_vals.len() + 1));
        bind_vals.push(trid.to_string().into());
    }
    sql.push_str(" ORDER BY target_fiscal_year DESC, base_fiscal_year DESC, created_at DESC, rowid ASC");

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(bind_vals), |r| {
        let metric_raw: Option<String> = r.get(11)?;
        let metric_snapshots: Vec<PromiseMetricSnapshot> = metric_raw
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let base_bbox_raw: Option<String> = r.get(15)?;
        let target_bbox_raw: Option<String> = r.get(18)?;
        let base_source_bbox: Option<BBox> = base_bbox_raw.map(|s| parse_bbox(Some(s)));
        let target_source_bbox: Option<BBox> = target_bbox_raw.map(|s| parse_bbox(Some(s)));

        Ok(PromiseAuditRecord {
            id: r.get(0)?,
            company_id: r.get(1)?,
            base_report_id: r.get(2)?,
            target_report_id: r.get(3)?,
            base_fiscal_year: r.get(4)?,
            target_fiscal_year: r.get(5)?,
            category: r.get(6)?,
            promise_title: r.get(7)?,
            promise_text: r.get(8)?,
            target_metric_hint: r.get(9)?,
            actual_result_text: r.get(10)?,
            metric_snapshots,
            status: r.get(12)?,
            verdict_reason: r.get(13)?,
            base_source_page: r.get(14)?,
            base_source_bbox,
            base_source_snippet: r.get(16)?,
            target_source_page: r.get(17)?,
            target_source_bbox,
            target_source_snippet: r.get(19)?,
            provider_used: r.get(20)?,
            created_at: r.get(21)?,
            updated_at: r.get(22)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn delete_promise_audit(conn: &Connection, audit_id: &str) -> Result<()> {
    conn.execute("DELETE FROM promise_audits WHERE id = ?1", params![audit_id])?;
    Ok(())
}
