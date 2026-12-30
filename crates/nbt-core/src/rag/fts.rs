use jieba_rs::Jieba;
use rusqlite::{params, Connection};
use std::sync::OnceLock;

static JIEBA: OnceLock<Jieba> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope {
    /// Non-financial-report narrative sections (Sections 1–7 in A-share annual reports:
    /// definitions, core metrics, MD&A, governance, major events/dividends, shareholders, bonds).
    Narrative,
    /// Fast core sections only (Section 2 core financials + Section 3 MD&A).
    CoreChapters,
    /// Financial report & footnotes only (Section 8+ / Item 8).
    FinancialReport,
    /// Full document including financial statements and footnotes.
    All,
}

impl SearchScope {
    pub fn from_str_opt(scope: Option<&str>, legacy_core_only: bool) -> Self {
        match scope.map(|s| s.trim().to_lowercase()).as_deref() {
            Some("narrative") | Some("front_seven") | Some("text") => Self::Narrative,
            Some("core") | Some("core_chapters") | Some("first_three") => Self::CoreChapters,
            Some("financial") | Some("financial_report") | Some("footnotes") => {
                Self::FinancialReport
            }
            Some("all") | Some("full") | Some("full_rag") => Self::All,
            _ => {
                if legacy_core_only {
                    Self::CoreChapters
                } else {
                    Self::All
                }
            }
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Narrative => "narrative",
            Self::CoreChapters => "core_chapters",
            Self::FinancialReport => "financial_report",
            Self::All => "all",
        }
    }
}

pub fn is_financial_report_section_title(title: &str) -> bool {
    let lower = title.to_lowercase();
    title.contains("财务报告")
        || title.contains("财务报表")
        || title.contains("財務報告")
        || title.contains("財務報表")
        || title.contains("独立核数师报告")
        || title.contains("獨立核數師報告")
        || lower.contains("item 8")
        || lower.contains("financial statements")
}

pub fn scope_sql_clause(scope: SearchScope) -> &'static str {
    match scope {
        SearchScope::All => "",
        SearchScope::CoreChapters => " AND COALESCE(s.is_core_chapter, 0) = 1",
        SearchScope::Narrative => {
            " AND c.page_number < COALESCE(\
                (SELECT MIN(fs.start_page) FROM report_sections fs \
                 WHERE fs.report_id = c.report_id \
                   AND (fs.title LIKE '%财务报告%' OR fs.title LIKE '%财务报表%' \
                        OR fs.title LIKE '%財務報告%' OR fs.title LIKE '%財務報表%' \
                        OR fs.title LIKE '%独立核数师报告%' OR fs.title LIKE '%獨立核數師報告%' \
                        OR LOWER(fs.title) LIKE '%item 8%' OR LOWER(fs.title) LIKE '%financial statements%')),\
                CASE WHEN r.page_count > 80 THEN MAX(60, r.page_count * 40 / 100) ELSE r.page_count + 1 END\
             )"
        }
        SearchScope::FinancialReport => {
            " AND c.page_number >= COALESCE(\
                (SELECT MIN(fs.start_page) FROM report_sections fs \
                 WHERE fs.report_id = c.report_id \
                   AND (fs.title LIKE '%财务报告%' OR fs.title LIKE '%财务报表%' \
                        OR fs.title LIKE '%財務報告%' OR fs.title LIKE '%財務報表%' \
                        OR fs.title LIKE '%独立核数师报告%' OR fs.title LIKE '%獨立核數師報告%' \
                        OR LOWER(fs.title) LIKE '%item 8%' OR LOWER(fs.title) LIKE '%financial statements%')),\
                CASE WHEN r.page_count > 80 THEN MAX(60, r.page_count * 40 / 100) ELSE 1 END\
             )"
        }
    }
}

pub fn segment_text(text: &str) -> String {
    let jieba = JIEBA.get_or_init(Jieba::new);
    jieba
        .cut_for_search(text, false)
        .into_iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && s.chars().any(|c| c.is_alphanumeric()))
        .collect::<Vec<_>>()
        .join(" ")
}

fn sanitize_fts_token(tok: &str) -> String {
    tok.chars()
        .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
        .collect()
}

pub fn build_fts_query(raw_query: &str) -> Option<String> {
    let jieba = JIEBA.get_or_init(Jieba::new);
    let mut terms = Vec::new();
    for t in jieba.cut_for_search(raw_query, false) {
        let clean = sanitize_fts_token(t.trim());
        if clean.is_empty() || clean.chars().count() == 1 && clean.is_ascii() {
            continue;
        }
        if !terms.contains(&clean) {
            terms.push(clean);
        }
        if terms.len() >= 12 {
            break;
        }
    }
    if terms.is_empty() {
        return None;
    }
    Some(
        terms
            .into_iter()
            .map(|t| format!("\"{}\"", t))
            .collect::<Vec<_>>()
            .join(" OR "),
    )
}

pub fn fts_search_chunks_scoped(
    conn: &Connection,
    query: &str,
    company_id: Option<&str>,
    report_id: Option<&str>,
    scope: SearchScope,
    limit: usize,
) -> Vec<(i64, f64)> {
    let Some(fts_query) = build_fts_query(query) else {
        return Vec::new();
    };

    let mut sql = String::from(
        "SELECT c.id, bm25(report_chunks_fts) AS rank
         FROM report_chunks_fts
         JOIN report_chunks c ON c.id = report_chunks_fts.rowid
         JOIN reports r ON r.id = c.report_id
         LEFT JOIN report_sections s ON s.id = c.section_id
         WHERE report_chunks_fts MATCH ?1",
    );
    let mut bind_vals: Vec<rusqlite::types::Value> = vec![fts_query.into()];
    if let Some(cid) = company_id {
        sql.push_str(&format!(" AND r.company_id = ?{}", bind_vals.len() + 1));
        bind_vals.push(cid.to_string().into());
    }
    if let Some(rid) = report_id {
        sql.push_str(&format!(" AND c.report_id = ?{}", bind_vals.len() + 1));
        bind_vals.push(rid.to_string().into());
    }
    sql.push_str(scope_sql_clause(scope));
    sql.push_str(&format!(" ORDER BY rank ASC LIMIT ?{}", bind_vals.len() + 1));
    bind_vals.push((limit as i64).into());

    let Ok(mut stmt) = conn.prepare(&sql) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map(rusqlite::params_from_iter(bind_vals), |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?))
    }) else {
        return Vec::new();
    };
    rows.filter_map(Result::ok).collect()
}

pub fn fts_search_chunks(
    conn: &Connection,
    query: &str,
    company_id: Option<&str>,
    report_id: Option<&str>,
    core_chapters_only: bool,
    limit: usize,
) -> Vec<(i64, f64)> {
    let scope = if core_chapters_only {
        SearchScope::CoreChapters
    } else {
        SearchScope::All
    };
    fts_search_chunks_scoped(conn, query, company_id, report_id, scope, limit)
}

pub fn ensure_fts_count(conn: &Connection) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM report_chunks_fts", params![], |r| r.get(0))
        .unwrap_or(0)
}
