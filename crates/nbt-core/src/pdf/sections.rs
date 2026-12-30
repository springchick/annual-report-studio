use crate::models::BBox;
use regex::Regex;
use std::collections::HashSet;
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub struct DetectedSection {
    pub section_code: String,
    pub title: String,
    pub level: i32,
    pub start_page: i32,
    pub end_page: i32,
    pub is_core_chapter: bool,
}

fn compact_ws(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

fn is_toc_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.contains("...")
        || trimmed.contains("……")
        || trimmed.contains("···")
        || trimmed.contains("••••")
    {
        return true;
    }
    // Modern annual reports (e.g., CMB / banks) often omit dot leaders in TOC:
    // e.g. "第二章 会计数据和财务指标摘要 8" or "Item 7. MD&A 42"
    static NO_DOT_TOC_RE: OnceLock<Regex> = OnceLock::new();
    let re = NO_DOT_TOC_RE.get_or_init(|| {
        Regex::new(
            r"(?i)^\s*(?:第\s*[一二三四五六七八九十百零\d]+\s*[节章]|[一二三四五六七八九十]+[、.]|Item\s+\d+[A-Z]?[.:—-]?)\s*.{2,44}\s+\d{1,3}\s*$",
        )
        .unwrap()
    });
    re.is_match(trimmed)
}

fn is_known_top_level_cn_heading(title: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "重要提示",
        "释义",
        "公司简介",
        "会计数据",
        "财务指标",
        "主要财务",
        "业务概要",
        "管理层讨论",
        "经营情况",
        "董事会报告",
        "监事会报告",
        "公司治理",
        "环境与社会",
        "重要事项",
        "股份变动",
        "股东情况",
        "优先股",
        "债券",
        "财务报告",
        "备查文件",
        "管理層討論",
        "財務摘要",
        "財務概要",
        "業務回顧",
        "主席報告",
    ];
    KEYWORDS.iter().any(|k| title.contains(k))
}

fn is_core_section_title(section_code: &str, title: &str) -> bool {
    let code_compact = compact_ws(section_code);
    let lower = title.to_lowercase();
    if matches!(
        code_compact.as_str(),
        "第二节" | "第三节" | "第二章" | "第三章" | "第2节" | "第3节" | "第2章" | "第3章"
    ) {
        return true;
    }
    if (code_compact == "二、" || code_compact == "三、")
        && (lower.contains("主要财务")
            || lower.contains("会计数据")
            || lower.contains("管理层讨论")
            || lower.contains("经营情况")
            || lower.contains("董事会报告")
            || lower.contains("財務摘要")
            || lower.contains("管理層討論"))
    {
        return true;
    }
    if lower.contains("主要财务指标")
        || lower.contains("会计数据和财务指标")
        || lower.contains("核心财务")
        || lower.contains("管理层讨论与分析")
        || lower.contains("经营情况讨论与分析")
        || lower.contains("董事会报告")
        || lower.contains("管理層討論及分析")
        || lower.contains("財務摘要")
        || lower.contains("財務概要")
        || lower.contains("業務回顧")
        || lower.contains("經營業績")
        || lower.contains("item 7")
        || lower.contains("item7")
        || lower.contains("md&a")
    {
        return true;
    }
    false
}

fn normalize_cn_code(raw: &str) -> String {
    let c = compact_ws(raw);
    c.replace("第1", "第一")
        .replace("第2", "第二")
        .replace("第3", "第三")
        .replace("第4", "第四")
        .replace("第5", "第五")
        .replace("第6", "第六")
        .replace("第7", "第七")
        .replace("第8", "第八")
        .replace("第9", "第九")
        .replace("第10", "第十")
}

/// Detect standard A-share (第一节/第一章/一、), HK traditional, and US 10-K chapter headings.
/// Each entry in `page_lines` is `(page_number_1based, Vec<line_text>)`.
/// NOTE: When no chapter headings can be reliably detected, returns a single `"全文"` entry
/// with `is_core_chapter: false` so a 350-page report is NEVER mistakenly dumped as core chapters.
pub fn detect_sections(page_lines: &[(i32, Vec<String>)], total_pages: i32) -> Vec<DetectedSection> {
    static CN_ALONE_RE: OnceLock<Regex> = OnceLock::new();
    static CN_RE: OnceLock<Regex> = OnceLock::new();
    static NUM_PREFIX_RE: OnceLock<Regex> = OnceLock::new();
    static HK_RE: OnceLock<Regex> = OnceLock::new();
    static US_RE: OnceLock<Regex> = OnceLock::new();

    let cn_alone_re =
        CN_ALONE_RE.get_or_init(|| Regex::new(r"^\s*(第\s*[一二三四五六七八九十百零\d]+\s*[节章])\s*$").unwrap());
    let cn_re = CN_RE.get_or_init(|| {
        Regex::new(r"^\s*(第\s*[一二三四五六七八九十百零\d]+\s*[节章])\s*[:：、.\s]*([^\n]{2,42})").unwrap()
    });
    let num_prefix_re =
        NUM_PREFIX_RE.get_or_init(|| Regex::new(r"^\s*([一二三四五六七八九十]+、)\s*([^\n]{2,36})").unwrap());
    let hk_re = HK_RE.get_or_init(|| {
        Regex::new(r"^\s*(財務摘要|財務概要|管理層討論及分析|業務回顧|主席報告書|公司管治報告)\s*$").unwrap()
    });
    let us_re = US_RE.get_or_init(|| {
        Regex::new(r"(?i)^\s*(Item\s+\d+[A-Z]?)\s*[.:—-]\s*([A-Za-z][^\n]{2,64})").unwrap()
    });

    let mut found: Vec<(String, String, i32)> = Vec::new();
    let mut fallback_num_found: Vec<(String, String, i32)> = Vec::new();
    let mut seen_codes: HashSet<String> = HashSet::new();
    let mut seen_num_codes: HashSet<String> = HashSet::new();

    for (page_num, lines) in page_lines {
        let toc_hits = lines.iter().filter(|l| is_toc_line(l)).count();
        let has_toc_header = lines.iter().take(8).any(|l| {
            let compact = compact_ws(l);
            compact == "目录"
                || compact == "目錄"
                || compact.eq_ignore_ascii_case("tableofcontents")
                || compact.eq_ignore_ascii_case("contents")
        });

        // Count distinct chapter codes appearing on this single page (a real body rarely has >=3)
        let mut codes_on_page: HashSet<String> = HashSet::new();
        for l in lines {
            if let Some(c) = cn_re.captures(l.trim()) {
                codes_on_page.insert(normalize_cn_code(c.get(1).unwrap().as_str()));
            } else if let Some(c) = cn_alone_re.captures(l.trim()) {
                codes_on_page.insert(normalize_cn_code(c.get(1).unwrap().as_str()));
            } else if let Some(c) = us_re.captures(l.trim()) {
                codes_on_page.insert(c.get(1).unwrap().as_str().to_lowercase());
            }
        }

        if toc_hits >= 3 || (has_toc_header && (toc_hits >= 1 || codes_on_page.len() >= 2)) || codes_on_page.len() >= 4 {
            continue;
        }

        let mut i = 0usize;
        while i < lines.len() {
            let trimmed = lines[i].trim();
            i += 1;
            if trimmed.len() < 3 || trimmed.len() > 72 || is_toc_line(trimmed) {
                continue;
            }
            if trimmed.ends_with('。') || trimmed.ends_with('；') || trimmed.ends_with('，') {
                continue;
            }

            // Dual-line heading: line i = "第二章", line i+1 = "会计数据和财务指标摘要"
            if let Some(caps) = cn_alone_re.captures(trimmed) {
                let code = normalize_cn_code(caps.get(1).unwrap().as_str());
                if seen_codes.contains(&code) {
                    continue;
                }
                let next_title = lines
                    .get(i)
                    .map(|s| s.trim())
                    .filter(|s| {
                        s.len() >= 2
                            && s.len() <= 36
                            && !is_toc_line(s)
                            && !s.ends_with('。')
                            && !s.ends_with('，')
                    });
                if let Some(t) = next_title {
                    seen_codes.insert(code.clone());
                    found.push((code.clone(), format!("{} {}", code, t), *page_num));
                    i += 1;
                } else {
                    seen_codes.insert(code.clone());
                    found.push((code.clone(), code, *page_num));
                }
                continue;
            }

            // Single-line CN heading: "第二章 会计数据和财务指标摘要" / "第三节 管理层讨论与分析"
            if let Some(caps) = cn_re.captures(trimmed) {
                let code = normalize_cn_code(caps.get(1).unwrap().as_str());
                let title_raw = caps.get(2).unwrap().as_str().trim();
                if title_raw.starts_with("所述")
                    || title_raw.starts_with("中")
                    || title_raw.starts_with("的")
                    || title_raw.starts_with("见")
                    || title_raw.starts_with("详见")
                {
                    continue;
                }
                // Trailing digits likely mean an un-dotted TOC line missed earlier
                if title_raw
                    .split_whitespace()
                    .last()
                    .is_some_and(|w| w.len() <= 3 && w.chars().all(|c| c.is_ascii_digit()))
                {
                    continue;
                }
                if seen_codes.contains(&code) {
                    continue;
                }
                let full_title = format!("{} {}", code, title_raw);
                seen_codes.insert(code.clone());
                found.push((code, full_title, *page_num));
                continue;
            }

            // HK traditional standalone headings
            if let Some(caps) = hk_re.captures(trimmed) {
                let heading = caps.get(1).unwrap().as_str().to_string();
                if seen_codes.insert(heading.clone()) {
                    found.push((heading.clone(), heading, *page_num));
                }
                continue;
            }

            // US 10-K headings: "Item 7. Management's Discussion and Analysis"
            if let Some(caps) = us_re.captures(trimmed) {
                let code = caps.get(1).unwrap().as_str().to_string();
                let title_raw = caps.get(2).unwrap().as_str().trim();
                let key = code.to_lowercase();
                if seen_codes.insert(key) {
                    found.push((code.clone(), format!("{}. {}", code, title_raw), *page_num));
                }
                continue;
            }

            // Top-level "一、" / "二、" / "三、" fallback ONLY collected in a separate bucket
            // and used only when the document contains no formal 第X章/第X节/HK/US headings.
            if let Some(caps) = num_prefix_re.captures(trimmed) {
                let code = caps.get(1).unwrap().as_str().to_string();
                let title_raw = caps.get(2).unwrap().as_str().trim();
                if is_known_top_level_cn_heading(title_raw) && seen_num_codes.insert(code.clone()) {
                    fallback_num_found.push((code.clone(), format!("{}{}", code, title_raw), *page_num));
                }
            }
        }
    }

    if found.is_empty() && !fallback_num_found.is_empty() {
        found = fallback_num_found;
    }

    if found.is_empty() {
        return vec![DetectedSection {
            section_code: "全文".to_string(),
            title: "全文内容（未识别到标准章节）".to_string(),
            level: 1,
            start_page: 1,
            end_page: total_pages.max(1),
            // NEVER mark an entire 350-page unrecognized report as a core chapter
            is_core_chapter: false,
        }];
    }

    // Sort by start page to guarantee monotonic boundaries even if mixed heading styles appeared
    found.sort_by_key(|(_, _, p)| *p);

    let mut sections = Vec::with_capacity(found.len());
    for (idx, (code, title, start_page)) in found.iter().enumerate() {
        let next_start = found
            .get(idx + 1)
            .map(|(_, _, p)| *p)
            .unwrap_or(total_pages.max(*start_page));
        let end_page = if idx + 1 < found.len() && next_start > *start_page {
            next_start - 1
        } else {
            next_start.max(*start_page)
        };
        let is_core = is_core_section_title(code, title);
        sections.push(DetectedSection {
            section_code: code.clone(),
            title: title.clone(),
            level: 1,
            start_page: *start_page,
            end_page,
            is_core_chapter: is_core,
        });
    }
    sections
}

pub fn union_bbox(bboxes: &[BBox]) -> BBox {
    if bboxes.is_empty() {
        return BBox::default();
    }
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for b in bboxes {
        min_x = min_x.min(b.x);
        min_y = min_y.min(b.y);
        max_x = max_x.max(b.x + b.w);
        max_y = max_y.max(b.y + b.h);
    }
    let x = min_x.clamp(0.0, 1.0);
    let y = min_y.clamp(0.0, 1.0);
    let w = (max_x - min_x).clamp(0.01, 1.0 - x);
    let h = (max_y - min_y).clamp(0.01, 1.0 - y);
    BBox { x, y, w, h }
}
