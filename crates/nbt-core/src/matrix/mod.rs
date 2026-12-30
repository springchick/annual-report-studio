//! Hebbia-style Matrix Research Workbench engine (owned by Worker 1: matrix-workbench).
//! Implemented in `crates/nbt-core/src/matrix/`.

pub mod xlsx;

pub use xlsx::export_matrix_run_xlsx;

use crate::db::{open_database, parse_bbox};
use crate::llm::{call_llm_json_value, resolve_chat_endpoint, CircuitBreaker, RetryPolicy};
use crate::models::{
    AppSettings, Citation, MatrixCell, MatrixColumn, MatrixReportOption, MatrixRowDescriptor,
    MatrixRun, MatrixRunDetail, MatrixStartRequest, MatrixTemplate, SearchHit,
};
use crate::rag::embedder::LocalEmbedder;
use crate::rag::fts::SearchScope;
use crate::rag::hybrid::hybrid_search_scoped;
use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

pub const BUILTIN_TEMPLATE_ID: &str = "tpl-a-share-core-research";
pub const BUILTIN_TEMPLATE_SLUG: &str = "a_share_core_research";

const FOOTNOTE_SCOPE_KEYWORDS: &[&str] = &[
    "附注",
    "商誉",
    "账龄",
    "关联交易",
    "关联方",
    "前五大客户",
    "前五名客户",
    "客户集中度",
    "前五大供应商",
    "供应商集中度",
    "在建工程",
    "资产减值",
    "信用减值",
    "坏账准备",
    "负债明细",
    "有息负债",
    "会计政策",
    "会计估计",
    "现金流明细",
    "存货跌价",
    "借款",
    "受限资产",
    "对外担保",
    "未决诉讼",
    "或有事项",
    "股权质押",
    "递延所得税",
];

fn builtin_columns() -> Vec<MatrixColumn> {
    vec![
        MatrixColumn {
            col_key: "revenue_drivers".to_string(),
            label: "核心营收驱动".to_string(),
            question: "报告期核心营业收入增长或下滑的主要驱动因素、分产品或分地区结构变化及毛利率变动原因是什么？".to_string(),
            scope_hint: Some("auto".to_string()),
        },
        MatrixColumn {
            col_key: "capex_expansion".to_string(),
            label: "资本开支与扩产指引".to_string(),
            question: "报告期资本开支规模、主要产能扩建项目进度以及未来年度投资与扩产指引是什么？".to_string(),
            scope_hint: Some("auto".to_string()),
        },
        MatrixColumn {
            col_key: "dividend_return".to_string(),
            label: "分红与股东回报承诺".to_string(),
            question: "报告期现金分红预案、股利支付率、股份回购注销安排及未来股东回报规划承诺是什么？".to_string(),
            scope_hint: Some("auto".to_string()),
        },
        MatrixColumn {
            col_key: "top5_customers".to_string(),
            label: "前五大客户/集中度变化".to_string(),
            question: "报告期前五大客户销售金额与占比变化、客户集中度及是否存在关联方大客户或重大依赖？".to_string(),
            scope_hint: Some("auto".to_string()),
        },
        MatrixColumn {
            col_key: "key_risks".to_string(),
            label: "主要经营风险".to_string(),
            question: "管理层在报告中披露的主要经营风险、行业竞争变化及公司应对措施是什么？".to_string(),
            scope_hint: Some("auto".to_string()),
        },
    ]
}

/// Idempotently seed the built-in A-share 5-dimension Matrix research template.
pub fn seed_builtin_matrix_templates(conn: &Connection) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    let cols_json = serde_json::to_string(&builtin_columns())?;
    conn.execute(
        "INSERT INTO matrix_templates (id, slug, name, description, columns_json, is_builtin, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6)
         ON CONFLICT(slug) DO NOTHING",
        params![
            BUILTIN_TEMPLATE_ID,
            BUILTIN_TEMPLATE_SLUG,
            "A股年报核心研究五维模板",
            "开箱即用的 A 股深度研究框架：覆盖核心营收驱动、资本开支与扩产、分红回报、前五大客户集中度（自动钻取附注）与主要经营风险。",
            cols_json,
            now
        ],
    )?;
    Ok(())
}

/// Smart RAG retrieval scope chooser for a Matrix column question.
/// - Explicit `scope_hint` (`narrative` / `all` / `core_chapters` / `financial_report`) takes precedence.
/// - When `auto` or omitted: questions needing footnote drill-down select `SearchScope::All`,
///   while narrative/MD&A/dividend/risk/capex questions default to `SearchScope::Narrative`.
pub fn choose_scope_for_question(question: &str, scope_hint: Option<&str>) -> SearchScope {
    if let Some(raw_hint) = scope_hint {
        match raw_hint.trim().to_lowercase().as_str() {
            "narrative" | "front_seven" | "text" => return SearchScope::Narrative,
            "all" | "full" | "full_rag" => return SearchScope::All,
            "core" | "core_chapters" | "first_three" => return SearchScope::CoreChapters,
            "financial" | "financial_report" | "footnotes" => return SearchScope::FinancialReport,
            "" | "auto" => {}
            _ => {}
        }
    }

    if FOOTNOTE_SCOPE_KEYWORDS
        .iter()
        .any(|kw| question.contains(kw))
    {
        SearchScope::All
    } else {
        SearchScope::Narrative
    }
}

pub fn list_matrix_templates(conn: &Connection) -> Result<Vec<MatrixTemplate>> {
    let mut stmt = conn.prepare(
        "SELECT id, slug, name, description, columns_json, is_builtin, updated_at
         FROM matrix_templates
         ORDER BY is_builtin DESC, updated_at DESC, id ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        let cols_raw: String = r.get(4)?;
        let columns: Vec<MatrixColumn> = serde_json::from_str(&cols_raw).unwrap_or_default();
        Ok(MatrixTemplate {
            id: r.get(0)?,
            slug: r.get(1)?,
            name: r.get(2)?,
            description: r.get(3)?,
            columns,
            is_builtin: r.get::<_, i64>(5)? != 0,
            updated_at: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn normalize_columns(columns: &[MatrixColumn]) -> Result<Vec<MatrixColumn>> {
    if columns.is_empty() {
        return Err(anyhow!("请至少配置一个研究问题列"));
    }
    let mut seen_keys = HashSet::new();
    let mut out = Vec::with_capacity(columns.len());
    for (idx, col) in columns.iter().enumerate() {
        let label = col.label.trim();
        let question = col.question.trim();
        if label.is_empty() {
            return Err(anyhow!("第 {} 列标题不能为空", idx + 1));
        }
        if question.is_empty() {
            return Err(anyhow!("列「{}」的研究问题不能为空", label));
        }
        let base_key = col.col_key.trim();
        let mut key = if base_key.is_empty() {
            format!("col_{}", idx + 1)
        } else {
            base_key.to_string()
        };
        let mut suffix = 2usize;
        while !seen_keys.insert(key.clone()) {
            key = format!(
                "{}_{}",
                if base_key.is_empty() {
                    format!("col_{}", idx + 1)
                } else {
                    base_key.to_string()
                },
                suffix
            );
            suffix += 1;
        }
        let scope_hint = col
            .scope_hint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        out.push(MatrixColumn {
            col_key: key,
            label: label.to_string(),
            question: question.to_string(),
            scope_hint,
        });
    }
    Ok(out)
}

pub fn save_matrix_template(
    conn: &Connection,
    template: &MatrixTemplate,
) -> Result<MatrixTemplate> {
    let name = template.name.trim();
    if name.is_empty() {
        return Err(anyhow!("模板名称不能为空"));
    }
    let columns = normalize_columns(&template.columns)?;
    let description = template.description.trim().to_string();

    let id = if template.id.trim().is_empty() {
        format!("tpl-{}", uuid::Uuid::new_v4())
    } else {
        template.id.trim().to_string()
    };

    // Guard built-in templates from being overwritten directly
    let existing_builtin: Option<i64> = conn
        .query_row(
            "SELECT is_builtin FROM matrix_templates WHERE id = ?1",
            params![&id],
            |r| r.get(0),
        )
        .optional()?;
    if existing_builtin == Some(1) {
        return Err(anyhow!("内置模板不可直接修改，请另存为自定义模板"));
    }

    let raw_slug = template.slug.trim();
    if raw_slug == BUILTIN_TEMPLATE_SLUG {
        return Err(anyhow!("不能覆盖内置模板标识，请使用其他自定义名称"));
    }
    let slug = if raw_slug.is_empty() {
        let short_id = uuid::Uuid::new_v4().simple().to_string();
        format!("custom_{}", &short_id[..10])
    } else {
        // Ensure slug doesn't collide with a different template row
        let owner: Option<String> = conn
            .query_row(
                "SELECT id FROM matrix_templates WHERE slug = ?1",
                params![raw_slug],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(owner_id) = owner {
            if owner_id != id {
                let short_id = uuid::Uuid::new_v4().simple().to_string();
                format!("{}_{}", raw_slug, &short_id[..6])
            } else {
                raw_slug.to_string()
            }
        } else {
            raw_slug.to_string()
        }
    };

    let now = Utc::now().to_rfc3339();
    let cols_json = serde_json::to_string(&columns)?;

    conn.execute(
        "INSERT INTO matrix_templates (id, slug, name, description, columns_json, is_builtin, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6)
         ON CONFLICT(id) DO UPDATE SET
             slug = excluded.slug,
             name = excluded.name,
             description = excluded.description,
             columns_json = excluded.columns_json,
             updated_at = excluded.updated_at
         WHERE is_builtin = 0",
        params![id, slug, name, description, cols_json, now],
    )?;

    Ok(MatrixTemplate {
        id,
        slug,
        name: name.to_string(),
        description,
        columns,
        is_builtin: false,
        updated_at: now,
    })
}

pub fn delete_matrix_template(conn: &Connection, template_id: &str) -> Result<()> {
    let existing: Option<i64> = conn
        .query_row(
            "SELECT is_builtin FROM matrix_templates WHERE id = ?1",
            params![template_id],
            |r| r.get(0),
        )
        .optional()?;
    match existing {
        None => Err(anyhow!("模板不存在: {}", template_id)),
        Some(1) => Err(anyhow!("内置模板不可删除")),
        Some(_) => {
            conn.execute(
                "DELETE FROM matrix_templates WHERE id = ?1 AND is_builtin = 0",
                params![template_id],
            )?;
            Ok(())
        }
    }
}

pub fn list_matrix_report_options(conn: &Connection) -> Result<Vec<MatrixReportOption>> {
    let mut stmt = conn.prepare(
        "SELECT r.id, r.company_id, c.code, c.name, r.fiscal_year,
                COALESCE(r.report_type, 'annual'), r.title, r.page_count,
                (SELECT COUNT(*) FROM report_chunks ch WHERE ch.report_id = r.id) AS chunk_count
         FROM reports r
         JOIN companies c ON c.id = r.company_id
         ORDER BY r.fiscal_year DESC, c.in_watchlist DESC, c.code ASC, r.is_revised DESC, r.created_at DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(MatrixReportOption {
            report_id: r.get(0)?,
            company_id: r.get(1)?,
            company_code: r.get(2)?,
            company_name: r.get(3)?,
            fiscal_year: r.get(4)?,
            report_type: r.get(5)?,
            title: r.get(6)?,
            page_count: r.get(7)?,
            chunk_count: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn build_row_descriptors(
    conn: &Connection,
    report_ids: &[String],
) -> Result<Vec<MatrixRowDescriptor>> {
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for rid in report_ids {
        let trimmed = rid.trim();
        if trimmed.is_empty() || !seen.insert(trimmed.to_string()) {
            continue;
        }
        let desc = conn
            .query_row(
                "SELECT r.id, r.company_id, c.code, c.name, r.fiscal_year,
                        COALESCE(r.report_type, 'annual'), r.title
                 FROM reports r
                 JOIN companies c ON c.id = r.company_id
                 WHERE r.id = ?1",
                params![trimmed],
                |r| {
                    let report_id: String = r.get(0)?;
                    Ok(MatrixRowDescriptor {
                        row_key: report_id.clone(),
                        report_id,
                        company_id: r.get(1)?,
                        company_code: r.get(2)?,
                        company_name: r.get(3)?,
                        fiscal_year: r.get(4)?,
                        report_type: r.get(5)?,
                        report_title: r.get(6)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| anyhow!("所选定期报告不存在: {}", trimmed))?;
        rows.push(desc);
    }
    if rows.is_empty() {
        return Err(anyhow!("请至少选择一份本地已入库定期报告"));
    }
    Ok(rows)
}

fn default_run_title(req: &MatrixStartRequest, rows: &[MatrixRowDescriptor]) -> String {
    if let Some(t) = req.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return t.to_string();
    }
    if req.row_mode == "multi_company_year" {
        let fy = req
            .fiscal_year
            .or_else(|| rows.first().map(|r| r.fiscal_year))
            .unwrap_or(2024);
        format!("{}年 · {}家公司横向研究矩阵", fy, rows.len())
    } else {
        let cname = rows
            .first()
            .map(|r| r.company_name.as_str())
            .unwrap_or("标的");
        format!("{} · {}份定期报告纵向矩阵", cname, rows.len())
    }
}

/// Create a new `matrix_runs` record and all initial `pending` `matrix_cells` in a single transaction.
pub fn create_matrix_run(
    conn: &Connection,
    request: &MatrixStartRequest,
) -> Result<MatrixRunDetail> {
    let rows = build_row_descriptors(conn, &request.report_ids)?;
    let columns = normalize_columns(&request.columns)?;
    let row_mode = if request.row_mode == "multi_company_year" {
        "multi_company_year".to_string()
    } else {
        "single_company_years".to_string()
    };
    let title = default_run_title(request, &rows);
    let run_id = format!("mrun-{}", uuid::Uuid::new_v4());
    let now = Utc::now().to_rfc3339();
    let total_cells = rows.len() * columns.len();

    let company_id = request.company_id.clone().or_else(|| {
        if row_mode == "single_company_years" {
            rows.first().map(|r| r.company_id.clone())
        } else {
            None
        }
    });
    let fiscal_year = request.fiscal_year.or_else(|| {
        if row_mode == "multi_company_year" {
            rows.first().map(|r| r.fiscal_year)
        } else {
            None
        }
    });

    let columns_json = serde_json::to_string(&columns)?;
    let rows_json = serde_json::to_string(&rows)?;

    let mut cells = Vec::with_capacity(total_cells);
    for row in &rows {
        for col in &columns {
            let scope = choose_scope_for_question(&col.question, col.scope_hint.as_deref());
            cells.push(MatrixCell {
                id: format!("mcell-{}", uuid::Uuid::new_v4()),
                run_id: run_id.clone(),
                row_key: row.row_key.clone(),
                col_key: col.col_key.clone(),
                report_id: row.report_id.clone(),
                company_id: row.company_id.clone(),
                fiscal_year: row.fiscal_year,
                scope_used: scope.as_str().to_string(),
                status: "pending".to_string(),
                answer_summary: String::new(),
                answer_detail: String::new(),
                source_report_id: None,
                source_page: None,
                source_bbox: None,
                source_snippet: None,
                citations: Vec::new(),
                provider_used: None,
                error_message: None,
                updated_at: now.clone(),
            });
        }
    }

    {
        let tx = conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO matrix_runs (
                id, title, row_mode, template_id, company_id, fiscal_year,
                columns_json, rows_json, status, total_cells, completed_cells,
                created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'running', ?9, 0, ?10, ?11)",
            params![
                run_id,
                title,
                row_mode,
                request.template_id,
                company_id,
                fiscal_year,
                columns_json,
                rows_json,
                total_cells as i64,
                now,
                now
            ],
        )?;

        {
            let mut stmt = tx.prepare(
                "INSERT INTO matrix_cells (
                    id, run_id, row_key, col_key, report_id, company_id, fiscal_year,
                    scope_used, status, answer_summary, answer_detail,
                    source_report_id, source_page, source_bbox_json, source_snippet,
                    citations_json, provider_used, error_message, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', '', '', NULL, NULL, NULL, NULL, '[]', NULL, NULL, ?9)",
            )?;
            for c in &cells {
                stmt.execute(params![
                    c.id,
                    c.run_id,
                    c.row_key,
                    c.col_key,
                    c.report_id,
                    c.company_id,
                    c.fiscal_year,
                    c.scope_used,
                    c.updated_at
                ])?;
            }
        }
        tx.commit()?;
    }

    Ok(MatrixRunDetail {
        run: MatrixRun {
            id: run_id,
            title,
            row_mode,
            template_id: request.template_id.clone(),
            company_id,
            fiscal_year,
            columns,
            rows,
            status: "running".to_string(),
            total_cells,
            completed_cells: 0,
            created_at: now.clone(),
            updated_at: now,
        },
        cells,
    })
}

fn row_to_matrix_run(r: &rusqlite::Row<'_>) -> rusqlite::Result<MatrixRun> {
    let cols_raw: String = r.get(6)?;
    let rows_raw: String = r.get(7)?;
    Ok(MatrixRun {
        id: r.get(0)?,
        title: r.get(1)?,
        row_mode: r.get(2)?,
        template_id: r.get(3)?,
        company_id: r.get(4)?,
        fiscal_year: r.get(5)?,
        columns: serde_json::from_str(&cols_raw).unwrap_or_default(),
        rows: serde_json::from_str(&rows_raw).unwrap_or_default(),
        status: r.get(8)?,
        total_cells: r.get::<_, i64>(9)?.max(0) as usize,
        completed_cells: r.get::<_, i64>(10)?.max(0) as usize,
        created_at: r.get(11)?,
        updated_at: r.get(12)?,
    })
}

fn row_to_matrix_cell(r: &rusqlite::Row<'_>) -> rusqlite::Result<MatrixCell> {
    let bbox_raw: Option<String> = r.get(13)?;
    let source_bbox = bbox_raw
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| parse_bbox(Some(s.to_string())));
    let citations_raw: String = r.get(15)?;
    let citations: Vec<Citation> = serde_json::from_str(&citations_raw).unwrap_or_default();
    Ok(MatrixCell {
        id: r.get(0)?,
        run_id: r.get(1)?,
        row_key: r.get(2)?,
        col_key: r.get(3)?,
        report_id: r.get(4)?,
        company_id: r.get(5)?,
        fiscal_year: r.get(6)?,
        scope_used: r.get(7)?,
        status: r.get(8)?,
        answer_summary: r.get(9)?,
        answer_detail: r.get(10)?,
        source_report_id: r.get(11)?,
        source_page: r.get(12)?,
        source_bbox,
        source_snippet: r.get(14)?,
        citations,
        provider_used: r.get(16)?,
        error_message: r.get(17)?,
        updated_at: r.get(18)?,
    })
}

pub fn list_matrix_runs(conn: &Connection, limit: usize) -> Result<Vec<MatrixRun>> {
    let mut stmt = conn.prepare(
        "SELECT id, title, row_mode, template_id, company_id, fiscal_year,
                columns_json, rows_json, status, total_cells, completed_cells,
                created_at, updated_at
         FROM matrix_runs
         ORDER BY updated_at DESC
         LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![limit.max(1) as i64], row_to_matrix_run)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn get_matrix_run_detail(conn: &Connection, run_id: &str) -> Result<Option<MatrixRunDetail>> {
    let run = conn
        .query_row(
            "SELECT id, title, row_mode, template_id, company_id, fiscal_year,
                    columns_json, rows_json, status, total_cells, completed_cells,
                    created_at, updated_at
             FROM matrix_runs WHERE id = ?1",
            params![run_id],
            row_to_matrix_run,
        )
        .optional()?;
    let Some(run) = run else {
        return Ok(None);
    };

    let mut stmt = conn.prepare(
        "SELECT id, run_id, row_key, col_key, report_id, company_id, fiscal_year,
                scope_used, status, answer_summary, answer_detail,
                source_report_id, source_page, source_bbox_json, source_snippet,
                citations_json, provider_used, error_message, updated_at
         FROM matrix_cells
         WHERE run_id = ?1
         ORDER BY row_key ASC, col_key ASC",
    )?;
    let cells = stmt
        .query_map(params![run_id], row_to_matrix_cell)?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    Ok(Some(MatrixRunDetail { run, cells }))
}

pub fn delete_matrix_run(conn: &Connection, run_id: &str) -> Result<()> {
    let affected = conn.execute("DELETE FROM matrix_runs WHERE id = ?1", params![run_id])?;
    if affected == 0 {
        return Err(anyhow!("Matrix 运行记录不存在: {}", run_id));
    }
    Ok(())
}

/// Persist a single `MatrixCell` update and recalculate `completed_cells` on `matrix_runs`.
/// Returns `(completed_cells, total_cells, failed_cells, run_status)`.
pub fn save_matrix_cell(
    conn: &Connection,
    cell: &MatrixCell,
) -> Result<(usize, usize, usize, String)> {
    let bbox_json = cell
        .source_bbox
        .as_ref()
        .and_then(|b| serde_json::to_string(b).ok());
    let citations_json = serde_json::to_string(&cell.citations)?;
    let now = Utc::now().to_rfc3339();

    conn.execute(
        "INSERT INTO matrix_cells (
            id, run_id, row_key, col_key, report_id, company_id, fiscal_year,
            scope_used, status, answer_summary, answer_detail,
            source_report_id, source_page, source_bbox_json, source_snippet,
            citations_json, provider_used, error_message, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
        ON CONFLICT(run_id, row_key, col_key) DO UPDATE SET
            scope_used = excluded.scope_used,
            status = excluded.status,
            answer_summary = excluded.answer_summary,
            answer_detail = excluded.answer_detail,
            source_report_id = excluded.source_report_id,
            source_page = excluded.source_page,
            source_bbox_json = excluded.source_bbox_json,
            source_snippet = excluded.source_snippet,
            citations_json = excluded.citations_json,
            provider_used = excluded.provider_used,
            error_message = excluded.error_message,
            updated_at = excluded.updated_at",
        params![
            cell.id,
            cell.run_id,
            cell.row_key,
            cell.col_key,
            cell.report_id,
            cell.company_id,
            cell.fiscal_year,
            cell.scope_used,
            cell.status,
            cell.answer_summary,
            cell.answer_detail,
            cell.source_report_id,
            cell.source_page,
            bbox_json,
            cell.source_snippet,
            citations_json,
            cell.provider_used,
            cell.error_message,
            now
        ],
    )?;

    let (total_cells, completed_cells, failed_cells, current_status): (i64, i64, i64, String) = conn
        .query_row(
            "SELECT
                (SELECT COUNT(*) FROM matrix_cells WHERE run_id = ?1),
                (SELECT COUNT(*) FROM matrix_cells WHERE run_id = ?1 AND status IN ('done', 'empty', 'failed')),
                (SELECT COUNT(*) FROM matrix_cells WHERE run_id = ?1 AND status = 'failed'),
                status
             FROM matrix_runs WHERE id = ?1",
            params![cell.run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;

    conn.execute(
        "UPDATE matrix_runs SET completed_cells = ?1, total_cells = ?2, updated_at = ?3 WHERE id = ?4",
        params![completed_cells, total_cells, now, cell.run_id],
    )?;

    Ok((
        completed_cells.max(0) as usize,
        total_cells.max(0) as usize,
        failed_cells.max(0) as usize,
        current_status,
    ))
}

pub fn finalize_matrix_run(conn: &Connection, run_id: &str) -> Result<(usize, usize, usize, String)> {
    let now = Utc::now().to_rfc3339();
    let counts: Option<(i64, i64, i64)> = conn
        .query_row(
            "SELECT
                COUNT(*),
                SUM(CASE WHEN status IN ('done', 'empty', 'failed') THEN 1 ELSE 0 END),
                SUM(CASE WHEN status = 'failed' THEN 1 ELSE 0 END)
             FROM matrix_cells WHERE run_id = ?1",
            params![run_id],
            |r| Ok((r.get(0)?, r.get::<_, Option<i64>>(1)?.unwrap_or(0), r.get::<_, Option<i64>>(2)?.unwrap_or(0))),
        )
        .optional()?;
    let (total, completed, failed) = counts.unwrap_or((0, 0, 0));
    let final_status = if total > 0 && failed == total {
        "failed".to_string()
    } else {
        "completed".to_string()
    };
    conn.execute(
        "UPDATE matrix_runs SET status = ?1, completed_cells = ?2, total_cells = ?3, updated_at = ?4 WHERE id = ?5",
        params![final_status, completed, total, now, run_id],
    )?;
    Ok((
        completed.max(0) as usize,
        total.max(0) as usize,
        failed.max(0) as usize,
        final_status,
    ))
}

/// Retrieve Top-K hybrid RAG hits for a single Matrix cell.
/// Automatically falls back from `SearchScope::Narrative` to `SearchScope::All` on zero hits.
pub fn retrieve_matrix_cell_hits(
    conn: &Connection,
    embedder: Option<&LocalEmbedder>,
    report_id: &str,
    question: &str,
    scope_hint: Option<&str>,
    top_k: usize,
) -> Result<(SearchScope, Vec<SearchHit>)> {
    let initial_scope = choose_scope_for_question(question, scope_hint);
    let k = top_k.max(1);
    let mut hits = hybrid_search_scoped(
        conn,
        embedder,
        question,
        None,
        Some(report_id),
        initial_scope,
        k,
    )?;
    let mut scope_used = initial_scope;

    if hits.is_empty() && initial_scope == SearchScope::Narrative {
        let fallback_hits = hybrid_search_scoped(
            conn,
            embedder,
            question,
            None,
            Some(report_id),
            SearchScope::All,
            k,
        )?;
        if !fallback_hits.is_empty() {
            hits = fallback_hits;
            scope_used = SearchScope::All;
        }
    }

    Ok((scope_used, hits))
}

fn clean_single_line(text: &str, max_chars: usize) -> String {
    let collapsed: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut out: String = collapsed.chars().take(max_chars).collect();
    if collapsed.chars().count() > max_chars {
        out.push('…');
    }
    out
}

fn build_citations_from_hits(hits: &[SearchHit]) -> Vec<Citation> {
    hits.iter()
        .map(|h| Citation {
            label: format!("{}年报 P{}", h.fiscal_year, h.page_number),
            report_id: h.report_id.clone(),
            fiscal_year: h.fiscal_year,
            page_number: h.page_number,
            bbox: h.bbox.clone(),
            snippet: clean_single_line(&h.content, 180),
        })
        .collect()
}

fn build_offline_summary_and_detail(
    col: &MatrixColumn,
    hits: &[SearchHit],
    fallback_note: Option<&str>,
) -> (String, String) {
    let primary = &hits[0];
    let summary = clean_single_line(&primary.content, 85);
    let mut detail = String::new();
    if let Some(note) = fallback_note {
        detail.push_str(&format!("> {}\n\n", note));
    } else {
        detail.push_str("> 当前为离线原文摘要模式（未配置外部 API Key），以下为高相关年报原句摘录：\n\n");
    }
    detail.push_str(&format!("**研究维度**：{}\n\n", col.label));
    for (idx, h) in hits.iter().take(4).enumerate() {
        let sec = h.section_title.as_deref().unwrap_or("正文");
        detail.push_str(&format!(
            "{}. **[{}年报 P{}]**（{}）：{}\n\n",
            idx + 1,
            h.fiscal_year,
            h.page_number,
            sec,
            clean_single_line(&h.content, 240)
        ));
    }
    (summary, detail.trim_end().to_string())
}

/// Synthesize a `MatrixCell` from pre-fetched RAG hits using the configured paid API endpoint,
/// or safely degrade to grounded local offline summary if no API key / circuit open / request fails.
pub async fn synthesize_matrix_cell(
    mut cell: MatrixCell,
    row: &MatrixRowDescriptor,
    col: &MatrixColumn,
    scope_used: SearchScope,
    hits: Vec<SearchHit>,
    settings: &AppSettings,
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
) -> MatrixCell {
    cell.scope_used = scope_used.as_str().to_string();
    cell.updated_at = Utc::now().to_rfc3339();

    if hits.is_empty() {
        cell.status = "empty".to_string();
        cell.answer_summary = "未检索到直接相关原文".to_string();
        cell.answer_detail = format!(
            "在 {} ({}年) 报告切片中未命中与「{}」直接相关的段落。可尝试调整提问关键词或核对报告是否已完成索引。",
            row.company_name, row.fiscal_year, col.label
        );
        cell.source_report_id = None;
        cell.source_page = None;
        cell.source_bbox = None;
        cell.source_snippet = None;
        cell.citations = Vec::new();
        cell.provider_used = Some("offline_rag".to_string());
        cell.error_message = None;
        return cell;
    }

    let citations = build_citations_from_hits(&hits);
    let default_primary = &hits[0];

    let Some(endpoint) = resolve_chat_endpoint(settings) else {
        let (summary, detail) = build_offline_summary_and_detail(col, &hits, None);
        cell.status = "done".to_string();
        cell.answer_summary = summary;
        cell.answer_detail = detail;
        cell.source_report_id = Some(default_primary.report_id.clone());
        cell.source_page = Some(default_primary.page_number);
        cell.source_bbox = Some(default_primary.bbox.clone());
        cell.source_snippet = Some(clean_single_line(&default_primary.content, 220));
        cell.citations = citations;
        cell.provider_used = Some("offline_rag".to_string());
        cell.error_message = None;
        return cell;
    };

    if breaker.is_open() {
        let note = "付费 API 熔断保护已触发（连续限流/错误），已安全降级为本地原文高相关摘要。";
        let (summary, detail) = build_offline_summary_and_detail(col, &hits, Some(note));
        cell.status = "done".to_string();
        cell.answer_summary = summary;
        cell.answer_detail = detail;
        cell.source_report_id = Some(default_primary.report_id.clone());
        cell.source_page = Some(default_primary.page_number);
        cell.source_bbox = Some(default_primary.bbox.clone());
        cell.source_snippet = Some(clean_single_line(&default_primary.content, 220));
        cell.citations = citations;
        cell.provider_used = Some("offline_fallback".to_string());
        cell.error_message = Some(note.to_string());
        return cell;
    }

    let mut evidence_block = String::new();
    for (idx, h) in hits.iter().enumerate() {
        let sec = h.section_title.as_deref().unwrap_or("正文");
        evidence_block.push_str(&format!(
            "\n[证据{}] [{}年报 P{}] ({})\n{}\n",
            idx + 1,
            h.fiscal_year,
            h.page_number,
            sec,
            clean_single_line(&h.content, 700)
        ));
    }

    let system_prompt = "你是严谨的上市企业年报矩阵投研分析师。请仅依据提供的年报原文证据作答，严禁编造数据。\
        你必须输出严格 JSON 对象，字段如下：\
        {\"summary\":\"35-90字精炼结论（包含核心数字或关键判断）\",\"detail\":\"分条详述要点，每条关键事实后标注 [YYYY年报 Pxx] 溯源标记\",\"best_hit_index\":1}\
        其中 best_hit_index 是最能支撑核心结论的证据编号（从 1 开始的整数）。";

    let user_prompt = format!(
        "公司：{} ({})\n报告：{} ({}年)\n研究维度：{}\n研究问题：{}\n\n### 检索命中的年报原文证据（Top {}）{}\n\n请仅返回合法 JSON 对象。",
        row.company_name,
        row.company_code,
        row.report_title,
        row.fiscal_year,
        col.label,
        col.question,
        hits.len(),
        evidence_block
    );

    match call_llm_json_value(&endpoint, system_prompt, &user_prompt, retry, breaker).await {
        Ok(val) => {
            let parsed_summary = val
                .get("summary")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| clean_single_line(s, 140));

            let parsed_detail = val
                .get("detail")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);

            let best_idx_1based = val
                .get("best_hit_index")
                .and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
                })
                .map(|n| n as usize)
                .unwrap_or(1)
                .clamp(1, hits.len());

            let best_hit = &hits[best_idx_1based - 1];
            let (fallback_summary, fallback_detail) =
                build_offline_summary_and_detail(col, &hits, None);

            cell.status = "done".to_string();
            cell.answer_summary = parsed_summary.unwrap_or(fallback_summary);
            cell.answer_detail = parsed_detail.unwrap_or(fallback_detail);
            cell.source_report_id = Some(best_hit.report_id.clone());
            cell.source_page = Some(best_hit.page_number);
            cell.source_bbox = Some(best_hit.bbox.clone());
            cell.source_snippet = Some(clean_single_line(&best_hit.content, 220));
            cell.citations = citations;
            cell.provider_used = Some(if settings.dev_env_fallback_active {
                format!("{} (dev-env)", endpoint.provider)
            } else {
                endpoint.provider.clone()
            });
            cell.error_message = None;
            cell
        }
        Err(err) => {
            let note = format!("付费 API 调用失败（{}），已安全降级为本地原文摘要。", err);
            let (summary, detail) = build_offline_summary_and_detail(col, &hits, Some(&note));
            cell.status = "done".to_string();
            cell.answer_summary = summary;
            cell.answer_detail = detail;
            cell.source_report_id = Some(default_primary.report_id.clone());
            cell.source_page = Some(default_primary.page_number);
            cell.source_bbox = Some(default_primary.bbox.clone());
            cell.source_snippet = Some(clean_single_line(&default_primary.content, 220));
            cell.citations = citations;
            cell.provider_used = Some("offline_fallback".to_string());
            cell.error_message = Some(note);
            cell
        }
    }
}

/// Full end-to-end Matrix cell execution against a SQLite database file path:
/// 1. Hybrid RAG retrieval (Top 6, Narrative auto-fallback to All on zero hits)
/// 2. Paid LLM JSON synthesis (or safe offline degradation preserving citations/bbox)
pub async fn execute_matrix_cell(
    db_path: &Path,
    embedder: Option<Arc<LocalEmbedder>>,
    cell: MatrixCell,
    row: &MatrixRowDescriptor,
    col: &MatrixColumn,
    settings: &AppSettings,
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
) -> Result<MatrixCell> {
    let db_path_owned = db_path.to_path_buf();
    let report_id = row.report_id.clone();
    let question = col.question.clone();
    let scope_hint = col.scope_hint.clone();

    let (scope_used, hits) = tokio::task::spawn_blocking(move || -> Result<(SearchScope, Vec<SearchHit>)> {
        let conn = open_database(&db_path_owned).context("open sqlite for matrix retrieval")?;
        retrieve_matrix_cell_hits(
            &conn,
            embedder.as_deref(),
            &report_id,
            &question,
            scope_hint.as_deref(),
            6,
        )
    })
    .await
    .map_err(|e| anyhow!("矩阵检索任务异常终止: {}", e))??;

    let finished = synthesize_matrix_cell(
        cell,
        row,
        col,
        scope_used,
        hits,
        settings,
        retry,
        breaker,
    )
    .await;

    Ok(finished)
}
