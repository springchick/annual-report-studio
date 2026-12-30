use crate::db::parse_bbox;
use crate::models::{BBox, DiffToken, ParagraphDiffItem, ReportDiffResult, ReportSection, SectionDiffGroup};
use crate::pdf::pdfium::is_noise_chunk;
use crate::rag::fts::is_financial_report_section_title;
use crate::rag::hybrid::{get_report_record, list_report_sections};
use anyhow::{anyhow, Result};
use regex::Regex;
use rusqlite::{params, Connection};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

const UNCHANGED_THRESHOLD: f64 = 0.92;
const MODIFIED_THRESHOLD: f64 = 0.32;
const SLIDING_WINDOW_LIMIT: usize = 400;
const SLIDING_WINDOW_HALF: usize = 48;

#[derive(Debug, Clone)]
struct SectionBucket {
    section_key: String,
    display_title: String,
    raw_titles: Vec<String>,
    priority: usize,
    is_narrative: bool,
    start_page: i32,
    end_page: i32,
    section_ids: HashSet<String>,
    paragraphs: Vec<ParaUnit>,
}

#[derive(Debug, Clone)]
struct ParaUnit {
    text: String,
    norm: String,
    bigrams: Vec<u64>,
    page_number: i32,
    bbox: BBox,
}

#[derive(Debug, Clone)]
struct RawChunkRow {
    page_number: i32,
    section_id: Option<String>,
    content: String,
    bbox: BBox,
}

/// Normalize a Chinese/English annual-report section title into `(canonical_key, display_title, priority_rank)`.
/// Lower `priority_rank` sorts earlier so high-value narrative sections (MD&A, Core Competitiveness,
/// Risk Factors, Major Events) always surface at the top.
pub fn normalize_section_title(raw: &str) -> (String, String, usize) {
    static PREFIX_RE: OnceLock<Regex> = OnceLock::new();
    let prefix_re = PREFIX_RE.get_or_init(|| {
        Regex::new(
            r"(?i)^\s*(?:第\s*[一二三四五六七八九十百零\d]+\s*[节章部分篇]|[一二三四五六七八九十]+\s*[、.．]|[（(]\s*[一二三四五六七八九十\d]+\s*[）)]|\d+\s*[、.．]|item\s+\d+[a-z]?\.?)\s*",
        )
        .unwrap()
    });

    let mut cleaned = raw.trim().to_string();
    for _ in 0..3 {
        let next = prefix_re.replace(&cleaned, "").trim().to_string();
        if next.is_empty() || next == cleaned {
            break;
        }
        cleaned = next;
    }

    let compact: String = cleaned
        .chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(
                    *c,
                    '：' | ':' | '—' | '-' | '（' | '）' | '(' | ')' | '、' | '·' | '.' | '．'
                )
        })
        .collect();
    let lower = compact.to_lowercase();

    if is_financial_report_section_title(&cleaned) || is_financial_report_section_title(raw) {
        return ("financial_report".to_string(), "财务报告与附注".to_string(), 20);
    }

    if compact.contains("管理层讨论与分析")
        || compact.contains("经营情况讨论与分析")
        || compact.contains("董事会报告")
        || compact.contains("董事局报告")
        || compact.contains("业务概要")
        || compact.contains("业务回顾")
        || compact.contains("经营情况回顾")
        || lower.contains("managementdiscussion")
        || lower == "md&a"
        || lower == "mda"
    {
        return ("mda".to_string(), "管理层讨论与分析".to_string(), 1);
    }

    if compact.contains("核心竞争力") || compact.contains("竞争优势") {
        return ("core_competitiveness".to_string(), "核心竞争力分析".to_string(), 2);
    }

    if compact.contains("风险因素")
        || compact.contains("风险提示")
        || compact.contains("可能面对的风险")
        || compact.contains("主要风险")
        || lower.contains("riskfactors")
    {
        return ("risk_factors".to_string(), "风险提示与应对".to_string(), 3);
    }

    if compact.contains("重要事项") || compact.contains("重大事项") {
        return ("major_events".to_string(), "重要事项".to_string(), 4);
    }

    if compact.contains("公司简介")
        || compact.contains("主要财务指标")
        || compact.contains("主要会计数据")
        || compact.contains("财务摘要")
        || compact.contains("公司基本情况")
    {
        return (
            "financial_summary".to_string(),
            "公司简介与主要财务指标".to_string(),
            5,
        );
    }

    if compact.contains("公司治理")
        || compact.contains("企业管治")
        || compact.contains("环境与社会责任")
        || compact.contains("环境和社会责任")
    {
        return (
            "corporate_governance".to_string(),
            "公司治理与社会责任".to_string(),
            6,
        );
    }

    if compact.contains("股份变动") || compact.contains("股东情况") || compact.contains("股本变动") {
        return ("shareholders".to_string(), "股份变动及股东情况".to_string(), 7);
    }

    if compact.contains("优先股") || compact.contains("债券") || compact.contains("利润分配") {
        return ("bonds_dividend".to_string(), "债券与股东回报".to_string(), 8);
    }

    if compact.contains("释义") || compact.contains("重要提示") || compact.contains("目录") {
        return ("definitions".to_string(), "重要提示与释义".to_string(), 9);
    }

    if compact.is_empty() || compact == "全文" || compact == "正文总览" {
        return ("overview".to_string(), "正文总览".to_string(), 15);
    }

    let display = if cleaned.is_empty() {
        raw.trim().to_string()
    } else {
        cleaned
    };
    (format!("sec:{}", lower), display, 10)
}

fn normalize_text_for_compare(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| {
            // Normalize common full-width ASCII digits/letters/punctuation to half-width
            let code = c as u32;
            if (0xFF01..=0xFF5E).contains(&code) {
                char::from_u32(code - 0xFEE0).unwrap_or(c).to_ascii_lowercase()
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect()
}

fn build_sorted_bigrams(norm: &str) -> Vec<u64> {
    let chars: Vec<char> = norm.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    if chars.len() == 1 {
        return vec![chars[0] as u64];
    }
    let mut bigrams = Vec::with_capacity(chars.len() - 1);
    for w in chars.windows(2) {
        bigrams.push(((w[0] as u64) << 32) | (w[1] as u64));
    }
    bigrams.sort_unstable();
    bigrams
}

/// Bigram Dice similarity over sorted multiset bigram vectors: O(len(a) + len(b)), zero allocations.
pub fn bigram_dice_similarity(a: &[u64], b: &[u64]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut i = 0usize;
    let mut j = 0usize;
    let mut intersection = 0usize;
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            intersection += 1;
            i += 1;
            j += 1;
        } else if a[i] < b[j] {
            i += 1;
        } else {
            j += 1;
        }
    }
    (2.0 * intersection as f64) / ((a.len() + b.len()) as f64)
}

fn text_similarity(a: &str, b: &str) -> f64 {
    let na = normalize_text_for_compare(a);
    let nb = normalize_text_for_compare(b);
    if na == nb {
        return 1.0;
    }
    let ba = build_sorted_bigrams(&na);
    let bb = build_sorted_bigrams(&nb);
    bigram_dice_similarity(&ba, &bb)
}

fn compute_narrative_page_cap(page_count: i32, sections: &[ReportSection]) -> i32 {
    if let Some(min_fin_page) = sections
        .iter()
        .filter(|s| is_financial_report_section_title(&s.title))
        .map(|s| s.start_page)
        .min()
    {
        return (min_fin_page - 1).max(1);
    }
    if page_count > 80 {
        ((page_count as i64 * 40 / 100) as i32).max(60)
    } else {
        page_count.max(1)
    }
}

fn load_report_chunks(conn: &Connection, report_id: &str) -> Result<Vec<RawChunkRow>> {
    let mut stmt = conn.prepare(
        "SELECT page_number, section_id, content, bbox_json
         FROM report_chunks
         WHERE report_id = ?1
         ORDER BY page_number ASC, chunk_index ASC",
    )?;
    let rows = stmt.query_map(params![report_id], |r| {
        let bbox_raw: Option<String> = r.get(3)?;
        Ok(RawChunkRow {
            page_number: r.get(0)?,
            section_id: r.get(1)?,
            content: r.get(2)?,
            bbox: parse_bbox(bbox_raw),
        })
    })?;
    let mut out = Vec::new();
    for item in rows {
        let row = item?;
        if is_noise_chunk(&row.content) {
            continue;
        }
        out.push(row);
    }
    Ok(out)
}

fn build_section_buckets(
    conn: &Connection,
    report_id: &str,
    page_count: i32,
    narrative_only: bool,
) -> Result<Vec<SectionBucket>> {
    let sections = list_report_sections(conn, report_id)?;
    let chunks = load_report_chunks(conn, report_id)?;
    let min_fin_page = sections
        .iter()
        .filter(|s| is_financial_report_section_title(&s.title))
        .map(|s| s.start_page)
        .min();
    let narrative_cap = compute_narrative_page_cap(page_count, &sections);

    // Filter out synthetic full-doc wrapper if real sections exist
    let meaningful_sections: Vec<ReportSection> = {
        let non_full: Vec<ReportSection> = sections
            .iter()
            .filter(|s| s.section_code != "全文" && s.title.trim() != "全文")
            .cloned()
            .collect();
        if non_full.is_empty() {
            Vec::new()
        } else {
            non_full
        }
    };

    let selected_sections: Vec<(ReportSection, bool)> = meaningful_sections
        .into_iter()
        .map(|s| {
            let is_narr = !is_financial_report_section_title(&s.title)
                && min_fin_page.map(|fp| s.start_page < fp).unwrap_or(true);
            (s, is_narr)
        })
        .filter(|(_, is_narr)| !narrative_only || *is_narr)
        .collect();

    if selected_sections.is_empty() {
        // Fallback: construct virtual "正文总览" section from front pages
        let max_page = if narrative_only {
            narrative_cap
        } else {
            page_count
                .max(chunks.iter().map(|c| c.page_number).max().unwrap_or(1))
                .max(1)
        };
        let mut paras = Vec::new();
        let mut min_p = i32::MAX;
        let mut max_p = 0i32;
        for ch in chunks {
            if ch.page_number <= max_page {
                let norm = normalize_text_for_compare(&ch.content);
                if norm.is_empty() {
                    continue;
                }
                min_p = min_p.min(ch.page_number);
                max_p = max_p.max(ch.page_number);
                paras.push(ParaUnit {
                    bigrams: build_sorted_bigrams(&norm),
                    norm,
                    text: ch.content.trim().to_string(),
                    page_number: ch.page_number,
                    bbox: ch.bbox,
                });
            }
        }
        if paras.is_empty() {
            return Ok(Vec::new());
        }
        return Ok(vec![SectionBucket {
            section_key: "overview".to_string(),
            display_title: "正文总览".to_string(),
            raw_titles: vec!["正文总览".to_string()],
            priority: 15,
            is_narrative: true,
            start_page: if min_p == i32::MAX { 1 } else { min_p },
            end_page: max_p.max(1),
            section_ids: HashSet::new(),
            paragraphs: paras,
        }]);
    }

    // Group sections by canonical key (merges duplicates or split subsections cleanly)
    let mut buckets_by_key: HashMap<String, SectionBucket> = HashMap::new();
    let mut sec_id_to_key: HashMap<String, String> = HashMap::new();
    let mut page_ranges: Vec<(i32, i32, String)> = Vec::new();

    for (sec, is_narr) in selected_sections {
        let (key, display, priority) = normalize_section_title(&sec.title);
        sec_id_to_key.insert(sec.id.clone(), key.clone());
        page_ranges.push((sec.start_page, sec.end_page, key.clone()));

        let entry = buckets_by_key.entry(key.clone()).or_insert_with(|| SectionBucket {
            section_key: key,
            display_title: display,
            raw_titles: Vec::new(),
            priority,
            is_narrative: is_narr,
            start_page: sec.start_page,
            end_page: sec.end_page,
            section_ids: HashSet::new(),
            paragraphs: Vec::new(),
        });
        entry.start_page = entry.start_page.min(sec.start_page);
        entry.end_page = entry.end_page.max(sec.end_page);
        entry.is_narrative = entry.is_narrative && is_narr;
        entry.section_ids.insert(sec.id);
        if !entry.raw_titles.contains(&sec.title) {
            entry.raw_titles.push(sec.title);
        }
    }

    // Assign filtered chunks to their matching section bucket
    for ch in chunks {
        let target_key = ch
            .section_id
            .as_ref()
            .and_then(|sid| sec_id_to_key.get(sid).cloned())
            .or_else(|| {
                // Fallback by page range when chunk.section_id is null
                if ch.section_id.is_some() {
                    // Chunk explicitly belongs to a filtered-out section (e.g. financial report)
                    return None;
                }
                page_ranges
                    .iter()
                    .find(|(sp, ep, _)| ch.page_number >= *sp && ch.page_number <= *ep)
                    .map(|(_, _, k)| k.clone())
            });

        let Some(key) = target_key else {
            continue;
        };
        if let Some(bucket) = buckets_by_key.get_mut(&key) {
            let norm = normalize_text_for_compare(&ch.content);
            if norm.is_empty() {
                continue;
            }
            bucket.paragraphs.push(ParaUnit {
                bigrams: build_sorted_bigrams(&norm),
                norm,
                text: ch.content.trim().to_string(),
                page_number: ch.page_number,
                bbox: ch.bbox,
            });
        }
    }

    let mut out: Vec<SectionBucket> = buckets_by_key
        .into_values()
        .filter(|b| !b.paragraphs.is_empty())
        .collect();
    out.sort_by_key(|b| (b.priority, b.start_page));
    Ok(out)
}

/// Tokenize mixed Chinese/English financial text for fine-grained inline diff:
/// - Keeps numbers/decimals/percentages (e.g., `12.35%`, `3,450.20`) atomic
/// - Keeps ASCII words atomic
/// - Splits CJK characters individually for crisp red/green highlighting
fn tokenize_fine(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::with_capacity(chars.len() / 2 + 4);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_digit()
                    || matches!(chars[i], '.' | ',' | '%' | '‰')
                        && (chars[i] == '%' || chars[i] == '‰' || i + 1 < chars.len() && chars[i + 1].is_ascii_digit()))
            {
                let cur = chars[i];
                i += 1;
                if cur == '%' || cur == '‰' {
                    break;
                }
            }
            tokens.push(chars[start..i].iter().collect());
        } else if c.is_ascii_alphabetic() {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '-') {
                i += 1;
            }
            tokens.push(chars[start..i].iter().collect());
        } else {
            tokens.push(c.to_string());
            i += 1;
        }
    }
    tokens
}

/// Coarse sentence/clause tokenization fallback for very long paragraphs to bound DP cost.
fn tokenize_clauses(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in text.chars() {
        cur.push(c);
        if matches!(c, '。' | '！' | '？' | '；' | '，' | '、' | ';' | ',' | '\n') {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Compute coalesced fine-grained `DiffToken`s (`equal` / `delete` / `insert`) between `base` and `target`.
/// Guarantees that `equal + delete == base` and `equal + insert == target`.
pub fn compute_inline_diff_tokens(base: &str, target: &str) -> Vec<DiffToken> {
    if base == target {
        return if base.is_empty() {
            Vec::new()
        } else {
            vec![DiffToken {
                op: "equal".to_string(),
                text: base.to_string(),
            }]
        };
    }

    let fine_a = tokenize_fine(base);
    let fine_b = tokenize_fine(target);

    let (a, b) = if fine_a.len().saturating_mul(fine_b.len()) <= 200_000 {
        (fine_a, fine_b)
    } else {
        let ca = tokenize_clauses(base);
        let cb = tokenize_clauses(target);
        if ca.len().saturating_mul(cb.len()) <= 200_000 {
            (ca, cb)
        } else {
            // Extreme fallback for giant single-block dumps: simple prefix/suffix split
            let prefix_len = base
                .chars()
                .zip(target.chars())
                .take_while(|(x, y)| x == y)
                .count();
            let base_chars: Vec<char> = base.chars().collect();
            let target_chars: Vec<char> = target.chars().collect();
            let suffix_len = base_chars[prefix_len..]
                .iter()
                .rev()
                .zip(target_chars[prefix_len..].iter().rev())
                .take_while(|(x, y)| x == y)
                .count();
            let mut toks = Vec::new();
            if prefix_len > 0 {
                toks.push(DiffToken {
                    op: "equal".to_string(),
                    text: base_chars[..prefix_len].iter().collect(),
                });
            }
            let b_mid = &base_chars[prefix_len..base_chars.len() - suffix_len];
            if !b_mid.is_empty() {
                toks.push(DiffToken {
                    op: "delete".to_string(),
                    text: b_mid.iter().collect(),
                });
            }
            let t_mid = &target_chars[prefix_len..target_chars.len() - suffix_len];
            if !t_mid.is_empty() {
                toks.push(DiffToken {
                    op: "insert".to_string(),
                    text: t_mid.iter().collect(),
                });
            }
            if suffix_len > 0 {
                toks.push(DiffToken {
                    op: "equal".to_string(),
                    text: base_chars[base_chars.len() - suffix_len..].iter().collect(),
                });
            }
            return toks;
        }
    };

    // Trim common prefix & suffix before LCS DP to save >80% work on small edits
    let mut prefix = 0usize;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < (a.len() - prefix)
        && suffix < (b.len() - prefix)
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let mid_a = &a[prefix..a.len() - suffix];
    let mid_b = &b[prefix..b.len() - suffix];
    let m = mid_a.len();
    let n = mid_b.len();

    let mut raw_ops: Vec<(&'static str, &str)> = Vec::with_capacity(a.len() + b.len());
    for tok in &a[..prefix] {
        raw_ops.push(("equal", tok.as_str()));
    }

    if m == 0 {
        for tok in mid_b {
            raw_ops.push(("insert", tok.as_str()));
        }
    } else if n == 0 {
        for tok in mid_a {
            raw_ops.push(("delete", tok.as_str()));
        }
    } else {
        // Classic LCS table over the trimmed middle slice
        let cols = n + 1;
        let mut dp = vec![0u32; (m + 1) * cols];
        for i in (0..m).rev() {
            let row_i = i * cols;
            let row_next = (i + 1) * cols;
            for j in (0..n).rev() {
                if mid_a[i] == mid_b[j] {
                    dp[row_i + j] = dp[row_next + j + 1] + 1;
                } else {
                    let down = dp[row_next + j];
                    let right = dp[row_i + j + 1];
                    dp[row_i + j] = down.max(right);
                }
            }
        }

        let mut i = 0usize;
        let mut j = 0usize;
        while i < m && j < n {
            if mid_a[i] == mid_b[j] {
                raw_ops.push(("equal", mid_a[i].as_str()));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * cols + j] >= dp[i * cols + j + 1] {
                raw_ops.push(("delete", mid_a[i].as_str()));
                i += 1;
            } else {
                raw_ops.push(("insert", mid_b[j].as_str()));
                j += 1;
            }
        }
        while i < m {
            raw_ops.push(("delete", mid_a[i].as_str()));
            i += 1;
        }
        while j < n {
            raw_ops.push(("insert", mid_b[j].as_str()));
            j += 1;
        }
    }

    for tok in &a[a.len() - suffix..] {
        raw_ops.push(("equal", tok.as_str()));
    }

    // Coalesce adjacent identical ops
    let mut coalesced: Vec<DiffToken> = Vec::new();
    for (op, text) in raw_ops {
        if text.is_empty() {
            continue;
        }
        if let Some(last) = coalesced.last_mut() {
            if last.op == op {
                last.text.push_str(text);
                continue;
            }
        }
        coalesced.push(DiffToken {
            op: op.to_string(),
            text: text.to_string(),
        });
    }
    coalesced
}

/// Align paragraphs of a matched section using:
/// 1. Order-preserving exact normalized anchor matches
/// 2. Gap-local bigram Dice similarity matching (with sliding-window bound for chapters > 400 paragraphs)
fn align_section_paragraphs(
    section_key: &str,
    base_paras: &[ParaUnit],
    target_paras: &[ParaUnit],
) -> Vec<ParagraphDiffItem> {
    let m = base_paras.len();
    let n = target_paras.len();

    if m == 0 {
        return target_paras
            .iter()
            .enumerate()
            .map(|(idx, t)| ParagraphDiffItem {
                id: format!("{}-p-{}", section_key, idx),
                change_type: "added".to_string(),
                similarity: 0.0,
                base_text: None,
                target_text: Some(t.text.clone()),
                base_page: None,
                base_bbox: None,
                target_page: Some(t.page_number),
                target_bbox: Some(t.bbox.clone()),
                inline_tokens: Vec::new(),
            })
            .collect();
    }
    if n == 0 {
        return base_paras
            .iter()
            .enumerate()
            .map(|(idx, b)| ParagraphDiffItem {
                id: format!("{}-p-{}", section_key, idx),
                change_type: "removed".to_string(),
                similarity: 0.0,
                base_text: Some(b.text.clone()),
                target_text: None,
                base_page: Some(b.page_number),
                base_bbox: Some(b.bbox.clone()),
                target_page: None,
                target_bbox: None,
                inline_tokens: Vec::new(),
            })
            .collect();
    }

    // Step 1: Exact normalized matches via closest-position greedy pairing + monotonic anchor selection
    let mut target_by_norm: HashMap<&str, Vec<usize>> = HashMap::new();
    for (j, t) in target_paras.iter().enumerate() {
        target_by_norm.entry(t.norm.as_str()).or_default().push(j);
    }

    let mut matched_target_for_base: Vec<Option<(usize, f64)>> = vec![None; m];
    let mut target_used = vec![false; n];
    let mut exact_anchors: Vec<(usize, usize)> = Vec::new();
    let mut last_j = 0usize;

    for (i, b) in base_paras.iter().enumerate() {
        if let Some(indices) = target_by_norm.get(b.norm.as_str()) {
            // Prefer first unused target index >= last_j within reasonable relative drift
            let expected_j = (i * n) / m.max(1);
            let max_drift = (n / 3).max(40);
            if let Some(&chosen_j) = indices
                .iter()
                .filter(|&&j| !target_used[j] && j >= last_j && j.abs_diff(expected_j) <= max_drift)
                .min_by_key(|&&j| j.abs_diff(expected_j))
            {
                matched_target_for_base[i] = Some((chosen_j, 1.0));
                target_used[chosen_j] = true;
                exact_anchors.push((i, chosen_j));
                last_j = chosen_j + 1;
            }
        }
    }

    // Step 2: Fuzzy match inside each gap between exact anchors
    let mut gaps: Vec<(usize, usize, usize, usize)> = Vec::new();
    let mut prev_b = 0usize;
    let mut prev_t = 0usize;
    for &(bi, tj) in &exact_anchors {
        if bi > prev_b && tj > prev_t {
            gaps.push((prev_b, bi, prev_t, tj));
        }
        prev_b = bi + 1;
        prev_t = tj + 1;
    }
    if prev_b < m && prev_t < n {
        gaps.push((prev_b, m, prev_t, n));
    }

    for (b_start, b_end, t_start, t_end) in gaps {
        let b_len = b_end - b_start;
        let t_len = t_end - t_start;
        let use_window = b_len > SLIDING_WINDOW_LIMIT
            || t_len > SLIDING_WINDOW_LIMIT
            || b_len.saturating_mul(t_len) > 40_000;

        let mut candidates: Vec<(f64, usize, usize, usize)> = Vec::new();
        for bi in b_start..b_end {
            if matched_target_for_base[bi].is_some() {
                continue;
            }
            let (j_lo, j_hi) = if use_window {
                let rel = ((bi - b_start) * t_len) / b_len.max(1);
                let center = t_start + rel;
                (
                    center.saturating_sub(SLIDING_WINDOW_HALF).max(t_start),
                    (center + SLIDING_WINDOW_HALF + 1).min(t_end),
                )
            } else {
                (t_start, t_end)
            };

            let len_a = base_paras[bi].bigrams.len();
            for tj in j_lo..j_hi {
                if target_used[tj] {
                    continue;
                }
                let len_b = target_paras[tj].bigrams.len();
                let min_l = len_a.min(len_b);
                let max_l = len_a.max(len_b).max(1);
                // Dice upper bound check: 2*min/(min+max) < 0.32 when min/max < 0.19
                if min_l * 100 < max_l * 18 {
                    continue;
                }
                let sim = if base_paras[bi].norm == target_paras[tj].norm {
                    1.0
                } else {
                    bigram_dice_similarity(&base_paras[bi].bigrams, &target_paras[tj].bigrams)
                };
                if sim >= MODIFIED_THRESHOLD {
                    let dist = (bi - b_start).abs_diff(tj - t_start);
                    candidates.push((sim, dist, bi, tj));
                }
            }
        }

        // Highest similarity first, then closest position
        candidates.sort_by(|x, y| {
            y.0.partial_cmp(&x.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| x.1.cmp(&y.1))
                .then_with(|| x.2.cmp(&y.2))
        });

        for (sim, _, bi, tj) in candidates {
            if matched_target_for_base[bi].is_some() || target_used[tj] {
                continue;
            }
            matched_target_for_base[bi] = Some((tj, sim));
            target_used[tj] = true;
        }
    }

    // Step 3: Emit items in clean document reading order
    let mut items: Vec<ParagraphDiffItem> = Vec::with_capacity(m + n);
    let mut emitted_target = vec![false; n];
    let mut bi = 0usize;
    let mut tj = 0usize;

    let push_pair = |items: &mut Vec<ParagraphDiffItem>, bi: usize, tj: usize, sim: f64| {
        let b = &base_paras[bi];
        let t = &target_paras[tj];
        let is_unchanged = sim >= UNCHANGED_THRESHOLD;
        let inline_tokens = if is_unchanged {
            Vec::new()
        } else {
            compute_inline_diff_tokens(&b.text, &t.text)
        };
        let idx = items.len();
        items.push(ParagraphDiffItem {
            id: format!("{}-p-{}", section_key, idx),
            change_type: if is_unchanged {
                "unchanged".to_string()
            } else {
                "modified".to_string()
            },
            similarity: (sim * 10000.0).round() / 10000.0,
            base_text: Some(b.text.clone()),
            target_text: Some(t.text.clone()),
            base_page: Some(b.page_number),
            base_bbox: Some(b.bbox.clone()),
            target_page: Some(t.page_number),
            target_bbox: Some(t.bbox.clone()),
            inline_tokens,
        });
    };

    while bi < m || tj < n {
        while tj < n && emitted_target[tj] {
            tj += 1;
        }
        if bi >= m {
            if tj < n {
                let t = &target_paras[tj];
                let idx = items.len();
                items.push(ParagraphDiffItem {
                    id: format!("{}-p-{}", section_key, idx),
                    change_type: "added".to_string(),
                    similarity: 0.0,
                    base_text: None,
                    target_text: Some(t.text.clone()),
                    base_page: None,
                    base_bbox: None,
                    target_page: Some(t.page_number),
                    target_bbox: Some(t.bbox.clone()),
                    inline_tokens: Vec::new(),
                });
                emitted_target[tj] = true;
                tj += 1;
            }
            continue;
        }

        match matched_target_for_base[bi] {
            None => {
                let b = &base_paras[bi];
                let idx = items.len();
                items.push(ParagraphDiffItem {
                    id: format!("{}-p-{}", section_key, idx),
                    change_type: "removed".to_string(),
                    similarity: 0.0,
                    base_text: Some(b.text.clone()),
                    target_text: None,
                    base_page: Some(b.page_number),
                    base_bbox: Some(b.bbox.clone()),
                    target_page: None,
                    target_bbox: None,
                    inline_tokens: Vec::new(),
                });
                bi += 1;
            }
            Some((matched_j, sim)) => {
                // Flush unmatched target paragraphs that precede `matched_j`
                while tj < matched_j && tj < n {
                    if !emitted_target[tj] && !target_used[tj] {
                        let t = &target_paras[tj];
                        let idx = items.len();
                        items.push(ParagraphDiffItem {
                            id: format!("{}-p-{}", section_key, idx),
                            change_type: "added".to_string(),
                            similarity: 0.0,
                            base_text: None,
                            target_text: Some(t.text.clone()),
                            base_page: None,
                            base_bbox: None,
                            target_page: Some(t.page_number),
                            target_bbox: Some(t.bbox.clone()),
                            inline_tokens: Vec::new(),
                        });
                        emitted_target[tj] = true;
                    }
                    tj += 1;
                }
                if !emitted_target[matched_j] {
                    push_pair(&mut items, bi, matched_j, sim);
                    emitted_target[matched_j] = true;
                    if tj == matched_j {
                        tj += 1;
                    }
                }
                bi += 1;
            }
        }
    }

    items
}

/// Compute section-aligned paragraph-level Red/Green Diff between two reports of the same company.
pub fn compute_report_section_diff(
    conn: &Connection,
    base_report_id: &str,
    target_report_id: &str,
    narrative_only: bool,
) -> Result<ReportDiffResult> {
    if base_report_id.trim().is_empty() || target_report_id.trim().is_empty() {
        return Err(anyhow!("请先选择基准年报和对比年报"));
    }
    if base_report_id == target_report_id {
        return Err(anyhow!("基准年报与对比年报不能为同一份报告"));
    }

    let base_report = get_report_record(conn, base_report_id)?
        .ok_or_else(|| anyhow!("未找到基准年报记录: {}", base_report_id))?;
    let target_report = get_report_record(conn, target_report_id)?
        .ok_or_else(|| anyhow!("未找到对比年报记录: {}", target_report_id))?;

    if base_report.company_id != target_report.company_id {
        return Err(anyhow!("请选择同一家公司的两份年报进行红绿对比"));
    }

    let base_buckets =
        build_section_buckets(conn, base_report_id, base_report.page_count, narrative_only)?;
    let target_buckets =
        build_section_buckets(conn, target_report_id, target_report.page_count, narrative_only)?;

    // Align sections by canonical key first, then fuzzy title similarity >= 0.55 for remaining custom keys
    let mut target_map: BTreeMap<String, SectionBucket> = BTreeMap::new();
    for tb in target_buckets {
        target_map.insert(tb.section_key.clone(), tb);
    }

    let mut paired: Vec<(Option<SectionBucket>, Option<SectionBucket>)> = Vec::new();
    let mut unmatched_base: Vec<SectionBucket> = Vec::new();

    for bb in base_buckets {
        if let Some(tb) = target_map.remove(&bb.section_key) {
            paired.push((Some(bb), Some(tb)));
        } else {
            unmatched_base.push(bb);
        }
    }

    // Secondary fuzzy title match for remaining unmatched base vs target buckets
    for bb in unmatched_base {
        let best_match = target_map
            .iter()
            .map(|(k, tb)| (k.clone(), text_similarity(&bb.display_title, &tb.display_title)))
            .filter(|(_, sim)| *sim >= 0.55)
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));

        if let Some((best_key, _)) = best_match {
            let tb = target_map.remove(&best_key);
            paired.push((Some(bb), tb));
        } else {
            paired.push((Some(bb), None));
        }
    }

    for (_, tb) in target_map {
        paired.push((None, Some(tb)));
    }

    // Sort aligned sections by priority rank, then start page
    paired.sort_by_key(|(b, t)| {
        let prio = b
            .as_ref()
            .map(|x| x.priority)
            .into_iter()
            .chain(t.as_ref().map(|x| x.priority))
            .min()
            .unwrap_or(99);
        let page = t
            .as_ref()
            .map(|x| x.start_page)
            .or_else(|| b.as_ref().map(|x| x.start_page))
            .unwrap_or(9999);
        (prio, page)
    });

    let mut sections_out: Vec<SectionDiffGroup> = Vec::with_capacity(paired.len());
    let mut total_added = 0usize;
    let mut total_removed = 0usize;
    let mut total_modified = 0usize;
    let mut total_unchanged = 0usize;

    for (base_opt, target_opt) in paired {
        let section_key = target_opt
            .as_ref()
            .or(base_opt.as_ref())
            .map(|s| s.section_key.clone())
            .unwrap_or_else(|| "unknown".to_string());
        let section_title = target_opt
            .as_ref()
            .or(base_opt.as_ref())
            .map(|s| s.display_title.clone())
            .unwrap_or_else(|| "未命名章节".to_string());
        let base_section_title = base_opt
            .as_ref()
            .map(|s| s.raw_titles.first().cloned().unwrap_or_else(|| s.display_title.clone()));
        let target_section_title = target_opt
            .as_ref()
            .map(|s| s.raw_titles.first().cloned().unwrap_or_else(|| s.display_title.clone()));
        let base_pages = base_opt.as_ref().map(|s| (s.start_page, s.end_page));
        let target_pages = target_opt.as_ref().map(|s| (s.start_page, s.end_page));
        let is_narrative = target_opt
            .as_ref()
            .map(|s| s.is_narrative)
            .unwrap_or_else(|| base_opt.as_ref().map(|s| s.is_narrative).unwrap_or(true));

        let base_paras = base_opt
            .as_ref()
            .map(|s| s.paragraphs.as_slice())
            .unwrap_or(&[]);
        let target_paras = target_opt
            .as_ref()
            .map(|s| s.paragraphs.as_slice())
            .unwrap_or(&[]);

        let paragraphs = align_section_paragraphs(&section_key, base_paras, target_paras);

        let mut added_count = 0usize;
        let mut removed_count = 0usize;
        let mut modified_count = 0usize;
        let mut unchanged_count = 0usize;
        for p in &paragraphs {
            match p.change_type.as_str() {
                "added" => added_count += 1,
                "removed" => removed_count += 1,
                "modified" => modified_count += 1,
                _ => unchanged_count += 1,
            }
        }

        total_added += added_count;
        total_removed += removed_count;
        total_modified += modified_count;
        total_unchanged += unchanged_count;

        sections_out.push(SectionDiffGroup {
            section_key,
            section_title,
            base_section_title,
            target_section_title,
            base_pages,
            target_pages,
            is_narrative,
            added_count,
            removed_count,
            modified_count,
            unchanged_count,
            paragraphs,
        });
    }

    Ok(ReportDiffResult {
        company_id: base_report.company_id,
        base_report_id: base_report.id,
        target_report_id: target_report.id,
        base_fiscal_year: base_report.fiscal_year,
        target_fiscal_year: target_report.fiscal_year,
        base_title: base_report.title,
        target_title: target_report.title,
        total_added,
        total_removed,
        total_modified,
        total_unchanged,
        sections: sections_out,
    })
}
