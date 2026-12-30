use crate::models::BBox;
use crate::pdf::sections::{detect_sections, union_bbox, DetectedSection};
use anyhow::{anyhow, Context, Result};
use pdfium_render::prelude::*;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub struct ParsedChunk {
    pub page_number: i32,
    pub chunk_index: i32,
    pub section_idx: Option<usize>,
    pub chunk_type: String,
    pub content: String,
    pub bbox: BBox,
}

#[derive(Debug, Clone)]
pub struct ParsedDocument {
    pub page_count: i32,
    pub sections: Vec<DetectedSection>,
    pub chunks: Vec<ParsedChunk>,
}

pub fn resolve_pdfium_path() -> Option<PathBuf> {
    if let Ok(env_path) = std::env::var("NBT_PDFIUM_PATH") {
        let p = PathBuf::from(env_path);
        if p.exists() {
            return Some(p);
        }
    }

    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("pdfium.dll"));
            candidates.push(dir.join("resources").join("pdfium.dll"));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join("resources").join("pdfium.dll"));
                if let Some(grand) = parent.parent() {
                    candidates.push(grand.join("src-tauri").join("resources").join("pdfium.dll"));
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("src-tauri").join("resources").join("pdfium.dll"));
        candidates.push(cwd.join("resources").join("pdfium.dll"));
    }
    let manifest_rel = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("src-tauri")
        .join("resources")
        .join("pdfium.dll");
    candidates.push(manifest_rel);

    candidates.into_iter().find(|p| p.exists())
}

pub fn bind_pdfium() -> Result<Pdfium> {
    let dll_path = resolve_pdfium_path()
        .ok_or_else(|| anyhow!("未找到 pdfium.dll，请先运行 scripts/fetch-assets.ps1"))?;
    let bindings = Pdfium::bind_to_library(&dll_path)
        .with_context(|| format!("bind pdfium library at {}", dll_path.display()))?;
    Ok(Pdfium::new(bindings))
}

#[derive(Debug, Clone)]
struct VisualLine {
    text: String,
    bbox: BBox,
    is_table_like: bool,
}

fn is_table_like_line(text: &str) -> bool {
    let multi_space = text.contains("  ") || text.contains('\t');
    let digits = text.chars().filter(|c| c.is_ascii_digit()).count();
    let total = text.chars().count().max(1);
    let digit_ratio = digits as f32 / total as f32;
    (multi_space && digit_ratio > 0.15) || (text.matches(',').count() >= 2 && digit_ratio > 0.25)
}

fn is_cjk_char(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c) || ('\u{3400}'..='\u{4DBF}').contains(&c)
}

fn is_effective_text_char(c: char) -> bool {
    is_cjk_char(c) || c.is_ascii_alphanumeric()
}

/// Detect TOC dot-leader lines such as `......`, `……`, `····`, `••••`.
pub fn is_toc_dot_leader_line(line: &str) -> bool {
    line.contains("....")
        || line.contains("……")
        || line.contains("····")
        || line.contains("••••")
        || line.contains("————")
        || line.contains("____")
}

/// Detect lines that are pure punctuation, dot leaders, decorative dividers, or standalone page numbers.
pub fn is_noise_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    static PAGE_NUM_RE: OnceLock<Regex> = OnceLock::new();
    let page_num_re = PAGE_NUM_RE.get_or_init(|| {
        Regex::new(r"^(?:[-—·•\s]*\d{1,4}[-—·•\s]*|第\s*\d{1,4}\s*页(?:\s*(?:[/／]\s*共?|共)\s*\d{1,4}\s*页?)?|\d{1,4}\s*[/／]\s*\d{1,4})$").unwrap()
    });
    if page_num_re.is_match(trimmed) {
        return true;
    }

    let total_chars = trimmed.chars().filter(|c| !c.is_whitespace()).count();
    if total_chars == 0 {
        return true;
    }
    let effective_chars = trimmed.chars().filter(|c| is_effective_text_char(*c)).count();
    if effective_chars == 0 {
        return true;
    }
    let dot_noise_chars = trimmed
        .chars()
        .filter(|c| matches!(*c, '.' | '…' | '·' | '•' | '_' | '-' | '—' | '─' | '━' | '*'))
        .count();
    if dot_noise_chars * 2 >= total_chars && total_chars >= 6 {
        return true;
    }
    if is_toc_dot_leader_line(trimmed) {
        return true;
    }
    false
}

/// Normalize table line spacing and split glued numeric/unit tokens (e.g. `11789624亿元` / `单位：亿元2024`).
pub fn normalize_table_line_spacing(line: &str) -> String {
    static LEADER_RE: OnceLock<Regex> = OnceLock::new();
    static GLUED_DECIMALS_RE: OnceLock<Regex> = OnceLock::new();
    static GLUED_PCT_RE: OnceLock<Regex> = OnceLock::new();
    static UNIT_NUM_RE: OnceLock<Regex> = OnceLock::new();
    static NUM_UNIT_RE: OnceLock<Regex> = OnceLock::new();

    let leader_re = LEADER_RE.get_or_init(|| Regex::new(r"[.…·•\-_]{4,}").unwrap());
    let s = leader_re.replace_all(line.trim(), "  ");

    // Split glued adjacent decimal values like `123.45678.90` -> `123.45  678.90`
    let glued_dec = GLUED_DECIMALS_RE
        .get_or_init(|| Regex::new(r"(\d+\.\d{2})(-?\d)").unwrap());
    let s = glued_dec.replace_all(&s, "$1  $2");

    // Split glued percentages like `12.34%56.78%` -> `12.34%  56.78%`
    let glued_pct = GLUED_PCT_RE.get_or_init(|| Regex::new(r"(%)(-?\d)").unwrap());
    let s = glued_pct.replace_all(&s, "$1  $2");

    // Prevent table header units from gluing onto immediately following values (`百万元11789624` -> `百万元  11789624`)
    let unit_num = UNIT_NUM_RE.get_or_init(|| {
        Regex::new(r"(十亿元|百万元|亿元|万元|千元|亿港元|百万港元|万港元|千港元|亿美元|百万美元|万美元|千美元)(-?\d)").unwrap()
    });
    let s = unit_num.replace_all(&s, "$1  $2");

    // Keep clean space between a number and a following currency unit (`11789624亿元` -> `11789624 亿元`)
    let num_unit = NUM_UNIT_RE.get_or_init(|| {
        Regex::new(r"(\d)(十亿元|百万元|亿元|万元|千元|亿港元|百万港元|万港元|千港元|亿美元|百万美元|万美元|千美元)").unwrap()
    });
    let s = num_unit.replace_all(&s, "$1 $2");

    // Collapse runs of 3+ spaces down to canonical column separator of 2 spaces
    static MULTI_WS_RE: OnceLock<Regex> = OnceLock::new();
    let multi_ws = MULTI_WS_RE.get_or_init(|| Regex::new(r"[ \t]{3,}").unwrap());
    multi_ws.replace_all(&s, "  ").trim().to_string()
}

/// Filter out low-signal noise chunks: pure punctuation, TOC dot-leaders, or blank decorative pages.
pub fn is_noise_chunk(content: &str) -> bool {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return true;
    }
    let non_ws_chars: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if non_ws_chars.len() < 8 {
        return true;
    }
    let effective_count = non_ws_chars
        .iter()
        .filter(|c| is_effective_text_char(**c))
        .count();
    if effective_count < 8 {
        return true;
    }
    let punct_count = non_ws_chars.len().saturating_sub(effective_count);
    if punct_count * 100 > non_ws_chars.len() * 55 {
        return true;
    }

    let lines: Vec<&str> = trimmed
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return true;
    }
    let noise_lines = lines.iter().filter(|l| is_noise_line(l)).count();
    if noise_lines * 10 >= lines.len() * 6 {
        return true;
    }

    // Blank/decorative cover or divider page heuristic
    if effective_count < 14 {
        const FINANCIAL_HINTS: &[&str] = &[
            "营业收入",
            "净利润",
            "资产",
            "负债",
            "现金流",
            "分红",
            "股息",
            "每股收益",
            "ROE",
            "营收",
        ];
        if !FINANCIAL_HINTS.iter().any(|k| trimmed.contains(k)) {
            return true;
        }
    }
    false
}

fn is_standalone_unit_line(line: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() <= 28
        && (compact.starts_with("单位：")
            || compact.starts_with("单位:")
            || compact.starts_with("（单位：")
            || compact.starts_with("(单位:"))
}

fn extract_visual_lines(page: &PdfPage<'_>) -> Result<Vec<VisualLine>> {
    let page_w = page.width().value.max(1.0);
    let page_h = page.height().value.max(1.0);
    let text_obj = page.text()?;

    struct CharItem {
        ch: char,
        left: f32,
        right: f32,
        bottom: f32,
        top: f32,
    }

    let mut chars = Vec::new();
    for c in text_obj.chars().iter() {
        let Some(ch) = c.unicode_char() else { continue };
        if ch == '\r' || ch == '\n' {
            continue;
        }
        let Ok(bounds) = c.tight_bounds() else { continue };
        let left = bounds.left().value;
        let right = bounds.right().value.max(left + 0.5);
        let bottom = bounds.bottom().value;
        let top = bounds.top().value.max(bottom + 0.5);
        chars.push(CharItem {
            ch,
            left,
            right,
            bottom,
            top,
        });
    }

    if chars.is_empty() {
        return Ok(Vec::new());
    }

    // Group characters into horizontal visual lines by vertical center proximity
    chars.sort_by(|a, b| {
        let ay = (a.bottom + a.top) * 0.5;
        let by = (b.bottom + b.top) * 0.5;
        by.partial_cmp(&ay)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.left.partial_cmp(&b.left).unwrap_or(std::cmp::Ordering::Equal))
    });

    let mut groups: Vec<Vec<CharItem>> = Vec::new();
    for item in chars {
        let yc = (item.bottom + item.top) * 0.5;
        let line_h = (item.top - item.bottom).max(4.0);
        let tol = (line_h * 0.6).clamp(3.0, 9.0);
        if let Some(last_group) = groups.last_mut() {
            let ref_y = last_group
                .first()
                .map(|g| (g.bottom + g.top) * 0.5)
                .unwrap_or(yc);
            if (yc - ref_y).abs() <= tol {
                last_group.push(item);
                continue;
            }
        }
        groups.push(vec![item]);
    }

    let mut lines = Vec::with_capacity(groups.len());
    for mut g in groups {
        g.sort_by(|a, b| a.left.partial_cmp(&b.left).unwrap_or(std::cmp::Ordering::Equal));
        let mut s = String::new();
        let mut min_l = f32::MAX;
        let mut max_r = f32::MIN;
        let mut min_b = f32::MAX;
        let mut max_t = f32::MIN;
        let mut prev_right: Option<f32> = None;
        let mut prev_line_h: f32 = 10.0;
        let mut prev_ch: Option<char> = None;

        let is_num_char = |c: char| c.is_ascii_digit() || c == '.' || c == ',' || c == '-' || c == '%';

        for item in &g {
            let item_h = (item.top - item.bottom).max(6.0);
            if let Some(pr) = prev_right {
                let gap = item.left - pr;
                let ref_em = prev_line_h.max(item_h).max(6.0);
                let both_num = prev_ch.is_some_and(is_num_char) && is_num_char(item.ch);
                let num_cjk_boundary = prev_ch.is_some_and(|p| {
                    (is_num_char(p) && is_cjk_char(item.ch))
                        || (is_cjk_char(p) && is_num_char(item.ch))
                });
                let after_pct_or_dec_boundary = prev_ch == Some('%') && (is_num_char(item.ch) || item.ch == '-')
                    || (s.len() >= 3
                        && s.as_bytes()
                            .get(s.len().saturating_sub(3))
                            .copied()
                            == Some(b'.')
                        && s.chars().rev().take(2).all(|c| c.is_ascii_digit())
                        && (is_num_char(item.ch) || item.ch == '-'));

                // Tighter column split to prevent adjacent numbers / unit headers from gluing together
                if gap > ref_em * 1.05
                    || (num_cjk_boundary && gap > ref_em * 0.95)
                    || (after_pct_or_dec_boundary && gap > ref_em * 0.22)
                {
                    if !s.ends_with("  ") {
                        s.push_str("  ");
                    }
                } else {
                    let space_thresh = if both_num {
                        ref_em * 0.45
                    } else if num_cjk_boundary {
                        ref_em * 0.30
                    } else {
                        ref_em * 0.36
                    };
                    if gap > space_thresh && !item.ch.is_whitespace() && !s.ends_with(' ') {
                        s.push(' ');
                    }
                }
            }
            s.push(item.ch);
            min_l = min_l.min(item.left);
            max_r = max_r.max(item.right);
            min_b = min_b.min(item.bottom);
            max_t = max_t.max(item.top);
            prev_right = Some(item.right);
            prev_line_h = item_h;
            prev_ch = Some(item.ch);
        }

        let trimmed = s.trim().to_string();
        if trimmed.is_empty() {
            continue;
        }
        // Convert PDF bottom-left origin to normalized top-left origin [0, 1]
        let x = (min_l / page_w).clamp(0.0, 1.0);
        let y = (1.0 - max_t / page_h).clamp(0.0, 1.0);
        let w = ((max_r - min_l) / page_w).clamp(0.005, 1.0 - x);
        let h = ((max_t - min_b) / page_h).clamp(0.005, 1.0 - y);
        let is_table_like = is_table_like_line(&trimmed);
        lines.push(VisualLine {
            text: trimmed,
            bbox: BBox { x, y, w, h },
            is_table_like,
        });
    }

    Ok(lines)
}

pub fn parse_pdf_document(pdf_path: &Path) -> Result<ParsedDocument> {
    let pdfium = bind_pdfium()?;
    let doc = pdfium
        .load_pdf_from_file(pdf_path, None)
        .with_context(|| format!("load pdf {}", pdf_path.display()))?;
    let page_count = doc.pages().len() as i32;

    let mut page_lines_for_sections: Vec<(i32, Vec<String>)> = Vec::with_capacity(page_count as usize);
    let mut raw_chunks: Vec<ParsedChunk> = Vec::new();
    let mut chunk_index = 0i32;

    for (idx, page) in doc.pages().iter().enumerate() {
        let page_num = idx as i32 + 1;
        let visual_lines = extract_visual_lines(&page).unwrap_or_default();
        page_lines_for_sections.push((
            page_num,
            visual_lines.iter().map(|l| l.text.clone()).collect(),
        ));

        let mut buf_texts: Vec<String> = Vec::new();
        let mut buf_boxes: Vec<BBox> = Vec::new();
        let mut buf_table_lines = 0usize;
        let mut buf_chars = 0usize;

        let flush = |texts: &mut Vec<String>,
                     boxes: &mut Vec<BBox>,
                     table_lines: &mut usize,
                     chars_len: &mut usize,
                     out: &mut Vec<ParsedChunk>,
                     c_idx: &mut i32| {
            if texts.is_empty() {
                return;
            }
            let content = texts.join("\n").trim().to_string();
            if !is_noise_chunk(&content) {
                let chunk_type = if *table_lines * 2 >= texts.len() && *table_lines > 0 {
                    "table"
                } else {
                    "paragraph"
                };
                out.push(ParsedChunk {
                    page_number: page_num,
                    chunk_index: *c_idx,
                    section_idx: None,
                    chunk_type: chunk_type.to_string(),
                    content,
                    bbox: union_bbox(boxes),
                });
                *c_idx += 1;
            }
            texts.clear();
            boxes.clear();
            *table_lines = 0;
            *chars_len = 0;
        };

        for line in visual_lines {
            if is_noise_line(&line.text) {
                continue;
            }
            let cleaned_text = normalize_table_line_spacing(&line.text);
            if cleaned_text.is_empty() || is_noise_line(&cleaned_text) {
                continue;
            }
            let unit_line = is_standalone_unit_line(&cleaned_text);
            let line_len = cleaned_text.chars().count();
            let switching_mode = !buf_texts.is_empty()
                && ((buf_table_lines > 0) != line.is_table_like)
                && buf_chars >= 120;
            if buf_chars + line_len > 520 || switching_mode || (unit_line && buf_chars >= 40) {
                flush(
                    &mut buf_texts,
                    &mut buf_boxes,
                    &mut buf_table_lines,
                    &mut buf_chars,
                    &mut raw_chunks,
                    &mut chunk_index,
                );
            }
            buf_texts.push(cleaned_text);
            buf_boxes.push(line.bbox);
            if line.is_table_like {
                buf_table_lines += 1;
            }
            buf_chars += line_len + 1;
        }
        flush(
            &mut buf_texts,
            &mut buf_boxes,
            &mut buf_table_lines,
            &mut buf_chars,
            &mut raw_chunks,
            &mut chunk_index,
        );
    }

    let sections = detect_sections(&page_lines_for_sections, page_count);
    for ch in &mut raw_chunks {
        ch.section_idx = sections
            .iter()
            .position(|s| ch.page_number >= s.start_page && ch.page_number <= s.end_page);
    }

    Ok(ParsedDocument {
        page_count,
        sections,
        chunks: raw_chunks,
    })
}

/// L3 fallback helper: render a single PDF page to PNG bytes via PDFium.
pub fn render_page_png(pdf_path: &Path, page_number: i32, width_px: i32) -> Result<Vec<u8>> {
    let pdfium = bind_pdfium()?;
    let doc = pdfium
        .load_pdf_from_file(pdf_path, None)
        .with_context(|| format!("load pdf {}", pdf_path.display()))?;
    let page_idx = (page_number - 1).max(0) as u16;
    let page = doc
        .pages()
        .get(page_idx)
        .map_err(|e| anyhow!("PDF 页面 {} 不存在: {}", page_number, e))?;
    let render_config = PdfRenderConfig::new().set_target_width(width_px.clamp(400, 2400));
    let bitmap = page.render_with_config(&render_config)?;
    let dyn_img = bitmap.as_image();
    let mut png_bytes = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut png_bytes);
    dyn_img.write_to(&mut cursor, image::ImageFormat::Png)?;
    Ok(png_bytes)
}
