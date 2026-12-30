use anyhow::Result;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatementPageKind {
    BalanceSheet,
    IncomeStatement,
    CashFlow,
    SummaryMetrics,
    DividendAndOperating,
}

impl StatementPageKind {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::BalanceSheet => "合并资产负债表",
            Self::IncomeStatement => "合并利润表",
            Self::CashFlow => "合并现金流量表",
            Self::SummaryMetrics => "主要财务指标",
            Self::DividendAndOperating => "分红与经营数据",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocatedPage {
    pub page_number: i32,
    pub kind: StatementPageKind,
    pub score: f32,
    pub char_count: usize,
    pub digit_count: usize,
    pub is_low_density: bool,
    pub matched_signals: Vec<String>,
}

fn is_toc_page(text: &str) -> bool {
    let dot_lines = text
        .lines()
        .filter(|l| l.contains("...") || l.contains("……") || l.contains("···"))
        .count();
    if dot_lines >= 3 {
        return true;
    }
    let header_toc = text.lines().take(6).any(|l| {
        let compact: String = l.chars().filter(|c| !c.is_whitespace()).collect();
        compact == "目录"
            || compact == "目錄"
            || compact.eq_ignore_ascii_case("tableofcontents")
            || compact.eq_ignore_ascii_case("index")
    });
    header_toc && dot_lines >= 1
}

fn count_keyword_hits(
    text_orig: &str,
    text_lower: &str,
    keywords: &[(&str, f32)],
    matched: &mut Vec<String>,
) -> f32 {
    let mut score = 0.0f32;
    for &(kw, weight) in keywords {
        let is_ascii = kw.is_ascii();
        let hit = if is_ascii {
            text_lower.contains(kw)
        } else {
            text_orig.contains(kw)
        };
        if hit {
            score += weight;
            matched.push(kw.to_string());
        }
    }
    score
}

fn score_page(page_text: &str) -> Option<(StatementPageKind, f32, Vec<String>, bool)> {
    let lower = page_text.to_lowercase();

    // Balance sheet keywords (SC / TC / EN 10-K)
    const BS_KWS: &[(&str, f32)] = &[
        ("合并资产负债表", 10.0),
        ("资产总计", 4.5),
        ("负债合计", 4.5),
        ("所有者权益合计", 4.0),
        ("股东权益合计", 4.0),
        ("流动资产合计", 2.5),
        ("流动负债合计", 2.5),
        ("綜合財務狀況表", 10.0),
        ("綜合資產負債表", 10.0),
        ("資產總值", 4.5),
        ("總資產", 4.0),
        ("負債總額", 4.5),
        ("總負債", 4.0),
        ("權益總額", 4.0),
        ("流動資產", 2.0),
        ("consolidated balance sheets", 10.0),
        ("consolidated balance sheet", 10.0),
        ("consolidated statements of financial position", 10.0),
        ("total assets", 4.5),
        ("total liabilities", 4.5),
        ("total stockholders' equity", 4.0),
        ("total shareholders' equity", 4.0),
        ("total equity", 3.5),
        ("current assets", 2.0),
    ];

    // Income statement keywords (SC / TC / EN 10-K)
    const IS_KWS: &[(&str, f32)] = &[
        ("合并利润表", 10.0),
        ("营业总收入", 4.0),
        ("营业收入", 3.5),
        ("营业利润", 3.5),
        ("利润总额", 3.5),
        ("归属于母公司所有者的净利润", 5.0),
        ("归属于母公司股东的净利润", 5.0),
        ("基本每股收益", 2.5),
        ("綜合損益表", 10.0),
        ("綜合全面收益表", 10.0),
        ("營業額", 3.5),
        ("收入總額", 3.5),
        ("本公司擁有人應佔溢利", 5.0),
        ("除稅前溢利", 3.5),
        ("每股盈利", 2.5),
        ("consolidated statements of operations", 10.0),
        ("consolidated statements of income", 10.0),
        ("consolidated statements of earnings", 10.0),
        ("consolidated income statement", 10.0),
        ("total revenue", 4.0),
        ("total revenues", 4.0),
        ("net sales", 4.0),
        ("operating income", 3.5),
        ("net income", 4.0),
        ("diluted earnings per share", 2.5),
    ];

    // Cash flow statement keywords (SC / TC / EN 10-K)
    const CF_KWS: &[(&str, f32)] = &[
        ("合并现金流量表", 10.0),
        ("经营活动产生的现金流量净额", 5.5),
        ("投资活动产生的现金流量净额", 4.5),
        ("筹资活动产生的现金流量净额", 4.5),
        ("现金及现金等价物净增加额", 3.5),
        ("綜合現金流量表", 10.0),
        ("經營活動產生之現金流量淨額", 5.5),
        ("經營業務所得現金淨額", 5.0),
        ("投資活動所用現金淨額", 4.5),
        ("融資活動", 3.0),
        ("consolidated statements of cash flows", 10.0),
        ("consolidated statement of cash flows", 10.0),
        ("cash flows from operating activities", 5.5),
        ("net cash provided by operating activities", 5.5),
        ("cash flows from investing activities", 4.5),
        ("cash flows from financing activities", 4.5),
    ];

    // Summary / key financial indicators keywords
    const SUM_KWS: &[(&str, f32)] = &[
        ("主要会计数据和财务指标", 9.0),
        ("主要财务指标", 7.0),
        ("核心财务指标", 7.0),
        ("近三年主要会计数据", 6.0),
        ("財務摘要", 9.0),
        ("主要財務數據", 8.0),
        ("五年財務概要", 8.0),
        ("selected financial data", 9.0),
        ("financial highlights", 8.5),
        ("key financial metrics", 7.5),
    ];

    // Dividend & operating breakdown keywords
    const DIV_KWS: &[(&str, f32)] = &[
        ("利润分配", 5.5),
        ("现金分红", 6.0),
        ("每10股派", 6.5),
        ("派发现金红利", 6.0),
        ("主营业务分行业", 5.5),
        ("分产品", 3.5),
        ("分地区", 3.0),
        ("末期股息", 6.5),
        ("中期股息", 5.5),
        ("建議派息", 5.5),
        ("派息", 3.5),
        ("分部資料", 5.5),
        ("dividends declared", 6.5),
        ("cash dividends", 6.0),
        ("dividends per share", 5.5),
        ("segment information", 5.0),
    ];

    let mut bs_m = Vec::new();
    let mut is_m = Vec::new();
    let mut cf_m = Vec::new();
    let mut sum_m = Vec::new();
    let mut div_m = Vec::new();

    let mut bs_s = count_keyword_hits(page_text, &lower, BS_KWS, &mut bs_m);
    let mut is_s = count_keyword_hits(page_text, &lower, IS_KWS, &mut is_m);
    let mut cf_s = count_keyword_hits(page_text, &lower, CF_KWS, &mut cf_m);
    let sum_s = count_keyword_hits(page_text, &lower, SUM_KWS, &mut sum_m);
    let div_s = count_keyword_hits(page_text, &lower, DIV_KWS, &mut div_m);

    // Deprioritize parent-only statements when consolidated keywords are absent
    let is_parent_bs = page_text.contains("母公司资产负债表") && !page_text.contains("合并资产负债表");
    let is_parent_is = page_text.contains("母公司利润表") && !page_text.contains("合并利润表");
    let is_parent_cf = page_text.contains("母公司现金流量表") && !page_text.contains("合并现金流量表");
    if is_parent_bs {
        bs_s -= 9.0;
    }
    if is_parent_is {
        is_s -= 9.0;
    }
    if is_parent_cf {
        cf_s -= 9.0;
    }

    let candidates = [
        (StatementPageKind::BalanceSheet, bs_s, bs_m, is_parent_bs),
        (StatementPageKind::IncomeStatement, is_s, is_m, is_parent_is),
        (StatementPageKind::CashFlow, cf_s, cf_m, is_parent_cf),
        (StatementPageKind::SummaryMetrics, sum_s, sum_m, false),
        (StatementPageKind::DividendAndOperating, div_s, div_m, false),
    ];

    candidates
        .into_iter()
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .filter(|(_, score, _, _)| *score >= 5.5)
        .map(|(kind, score, signals, is_parent)| (kind, score, signals, is_parent))
}

/// Pure function to locate core financial statement pages (Balance Sheet, Income Statement,
/// Cash Flow, Summary Metrics, Dividend & Operating Breakdown) across A-share (SC), HK (TC),
/// and US 10-K (EN) annual reports.
pub fn locate_financial_statement_pages(pages: &[(i32, String)], total_pages: i32) -> Vec<LocatedPage> {
    let mut page_map: BTreeMap<i32, String> = BTreeMap::new();
    for (p, txt) in pages {
        if *p >= 1 {
            page_map
                .entry(*p)
                .and_modify(|e| {
                    e.push('\n');
                    e.push_str(txt);
                })
                .or_insert_with(|| txt.clone());
        }
    }

    let total_chars: usize = page_map
        .values()
        .map(|t| t.chars().filter(|c| !c.is_whitespace()).count())
        .sum();
    let avg_chars_present = if !page_map.is_empty() {
        total_chars / page_map.len()
    } else {
        0
    };

    // Entire PDF appears scanned / empty text layer: expose leading pages as low-density for L3 fallback
    if total_pages > 0 && (page_map.is_empty() || avg_chars_present < 30) {
        let cap = total_pages.min(3);
        return (1..=cap)
            .map(|p| {
                let txt = page_map.get(&p).map(|s| s.as_str()).unwrap_or("");
                let char_count = txt.chars().filter(|c| !c.is_whitespace()).count();
                let digit_count = txt.chars().filter(|c| c.is_ascii_digit()).count();
                LocatedPage {
                    page_number: p,
                    kind: StatementPageKind::SummaryMetrics,
                    score: 1.0,
                    char_count,
                    digit_count,
                    is_low_density: true,
                    matched_signals: vec!["低文本密度/疑似扫描件".to_string()],
                }
            })
            .collect();
    }

    let mut raw_hits: Vec<LocatedPage> = Vec::new();
    let mut has_consolidated_bs = false;
    let mut has_consolidated_is = false;
    let mut has_consolidated_cf = false;

    for (&page_num, text) in &page_map {
        if is_toc_page(text) {
            continue;
        }
        let char_count = text.chars().filter(|c| !c.is_whitespace()).count();
        let digit_count = text.chars().filter(|c| c.is_ascii_digit()).count();

        if let Some((kind, score, signals, _is_parent)) = score_page(text) {
            match kind {
                StatementPageKind::BalanceSheet if score >= 10.0 => has_consolidated_bs = true,
                StatementPageKind::IncomeStatement if score >= 10.0 => has_consolidated_is = true,
                StatementPageKind::CashFlow if score >= 10.0 => has_consolidated_cf = true,
                _ => {}
            }
            let is_low_density = char_count < 50
                || (matches!(
                    kind,
                    StatementPageKind::BalanceSheet
                        | StatementPageKind::IncomeStatement
                        | StatementPageKind::CashFlow
                        | StatementPageKind::SummaryMetrics
                ) && digit_count < 6);
            raw_hits.push(LocatedPage {
                page_number: page_num,
                kind,
                score,
                char_count,
                digit_count,
                is_low_density,
                matched_signals: signals,
            });
        }
    }

    // Also inspect for explicit low-density financial statement pages missed due to sparse OCR
    for (&page_num, text) in &page_map {
        if is_toc_page(text) {
            continue;
        }
        let is_parent_only = (text.contains("母公司资产负债表") && !text.contains("合并资产负债表"))
            || (text.contains("母公司利润表") && !text.contains("合并利润表"))
            || (text.contains("母公司现金流量表") && !text.contains("合并现金流量表"));
        if is_parent_only {
            continue;
        }
        let char_count = text.chars().filter(|c| !c.is_whitespace()).count();
        let digit_count = text.chars().filter(|c| c.is_ascii_digit()).count();
        if char_count > 0
            && char_count < 50
            && (text.contains("资产负债")
                || text.contains("利润表")
                || text.contains("现金流量")
                || text.contains("資產負債")
                || text.contains("損益表")
                || text.to_lowercase().contains("balance sheet")
                || text.to_lowercase().contains("cash flow"))
            && !raw_hits.iter().any(|h| h.page_number == page_num)
        {
            raw_hits.push(LocatedPage {
                page_number: page_num,
                kind: StatementPageKind::SummaryMetrics,
                score: 6.0,
                char_count,
                digit_count,
                is_low_density: true,
                matched_signals: vec!["低密度财务页".to_string()],
            });
        }
    }

    // Pick best pages per category first so all 3 core statements + summary + dividend are represented
    let mut selected: BTreeMap<i32, LocatedPage> = BTreeMap::new();
    let pick_top = |hits: &[LocatedPage],
                    kind: StatementPageKind,
                    limit: usize,
                    out: &mut BTreeMap<i32, LocatedPage>| {
        let mut group: Vec<&LocatedPage> = hits.iter().filter(|h| h.kind == kind).collect();
        group.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.page_number.cmp(&b.page_number))
        });
        for item in group.into_iter().take(limit) {
            out.entry(item.page_number)
                .or_insert_with(|| item.clone());
        }
    };

    pick_top(&raw_hits, StatementPageKind::BalanceSheet, if has_consolidated_bs { 2 } else { 1 }, &mut selected);
    pick_top(&raw_hits, StatementPageKind::IncomeStatement, if has_consolidated_is { 2 } else { 1 }, &mut selected);
    pick_top(&raw_hits, StatementPageKind::CashFlow, if has_consolidated_cf { 2 } else { 1 }, &mut selected);
    pick_top(&raw_hits, StatementPageKind::SummaryMetrics, 2, &mut selected);
    pick_top(&raw_hits, StatementPageKind::DividendAndOperating, 2, &mut selected);

    // Include continuation page (p + 1) for Balance Sheet / Cash Flow if numeric table continues
    let continuation_seeds: Vec<(i32, StatementPageKind)> = selected
        .values()
        .filter(|p| matches!(p.kind, StatementPageKind::BalanceSheet | StatementPageKind::CashFlow))
        .map(|p| (p.page_number, p.kind))
        .collect();
    for (p, kind) in continuation_seeds {
        let next_p = p + 1;
        if selected.len() >= 10 || selected.contains_key(&next_p) {
            continue;
        }
        if let Some(next_txt) = page_map.get(&next_p) {
            let digits = next_txt.chars().filter(|c| c.is_ascii_digit()).count();
            let chars = next_txt.chars().filter(|c| !c.is_whitespace()).count();
            let lower = next_txt.to_lowercase();
            let switches_unrelated = next_txt.contains("母公司资产负债表")
                || next_txt.contains("母公司利润表")
                || next_txt.contains("母公司现金流量表")
                || next_txt.contains("公司治理")
                || lower.contains("item 8")
                    && !lower.contains("total");
            if digits >= 15 && !switches_unrelated {
                selected.insert(
                    next_p,
                    LocatedPage {
                        page_number: next_p,
                        kind,
                        score: 5.0,
                        char_count: chars,
                        digit_count: digits,
                        is_low_density: chars < 80,
                        matched_signals: vec!["续表页".to_string()],
                    },
                );
            }
        }
    }

    // Fallback when keywords didn't match at all: use early pages so extraction can still run
    if selected.is_empty() && !page_map.is_empty() {
        for (&p, txt) in page_map.iter().take(4) {
            let char_count = txt.chars().filter(|c| !c.is_whitespace()).count();
            let digit_count = txt.chars().filter(|c| c.is_ascii_digit()).count();
            selected.insert(
                p,
                LocatedPage {
                    page_number: p,
                    kind: StatementPageKind::SummaryMetrics,
                    score: 1.0,
                    char_count,
                    digit_count,
                    is_low_density: char_count < 80,
                    matched_signals: vec!["兜底首页".to_string()],
                },
            );
        }
    }

    let mut result: Vec<LocatedPage> = selected.into_values().collect();
    if result.len() > 10 {
        // Keep highest scoring pages, then sort by page_number ascending
        result.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        result.truncate(10);
    }
    result.sort_by_key(|p| p.page_number);

    // Ensure unique page numbers (guaranteed by BTreeMap) and sane order
    let mut _seen = BTreeSet::new();
    result.retain(|p| _seen.insert(p.page_number));
    result
}

/// Locate financial statement pages for an indexed report stored in SQLite.
pub fn locate_statement_pages_for_report(
    conn: &Connection,
    report_id: &str,
) -> Result<Vec<LocatedPage>> {
    let total_pages: i32 = conn
        .query_row(
            "SELECT page_count FROM reports WHERE id = ?1",
            params![report_id],
            |r| r.get(0),
        )
        .unwrap_or(0);

    let mut stmt = conn.prepare(
        "SELECT page_number, content
         FROM report_chunks
         WHERE report_id = ?1
         ORDER BY page_number ASC, chunk_index ASC",
    )?;
    let rows = stmt
        .query_map(params![report_id], |r| {
            Ok((r.get::<_, i32>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    Ok(locate_financial_statement_pages(&rows, total_pages))
}
