use crate::db::parse_bbox;
use crate::metrics::extract_basic_metrics_from_chunks;
use crate::models::{ReportChunk, ReportRecord, ReportSection, SearchHit};
use crate::pdf::pdfium::{is_noise_chunk, parse_pdf_document};
use crate::rag::embedder::{
    decode_vec_f32, dot_product, encode_vec_f32, LocalEmbedder, DEFAULT_MODEL_ID,
};
use crate::rag::fts::{
    fts_search_chunks_scoped, scope_sql_clause, segment_text, SearchScope,
};
use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::Path;

/// Stage 1 (Fast, ~1-3s): PDFium parse + sections + noise-filtered chunks + FTS5 + L1 metrics
/// wrapped in a single SQLite transaction so the report becomes immediately readable & searchable.
pub fn index_report_stage1_fast(conn: &Connection, report_id: &str) -> Result<ReportRecord> {
    let (company_id, fiscal_year, file_path): (String, i32, String) = conn
        .query_row(
            "SELECT company_id, fiscal_year, file_path FROM reports WHERE id = ?1",
            params![report_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow!("年报记录不存在: {}", report_id))?;

    let pdf_path = Path::new(&file_path);
    if !pdf_path.exists() {
        return Err(anyhow!("PDF 文件不存在: {}", file_path));
    }

    let parsed = parse_pdf_document(pdf_path).context("pdfium parse document")?;

    // Pre-segment and serialize outside the SQLite write lock so the write transaction is instant.
    let mut prepared_chunks: Vec<(
        i32,
        i32,
        Option<usize>,
        String,
        String,
        String,
        String,
        i32,
        crate::models::BBox,
    )> = Vec::with_capacity(parsed.chunks.len());
    for ch in &parsed.chunks {
        let segmented = segment_text(&ch.content);
        let bbox_json = serde_json::to_string(&ch.bbox)?;
        let token_count = segmented.split_whitespace().count() as i32;
        prepared_chunks.push((
            ch.page_number,
            ch.chunk_index,
            ch.section_idx,
            ch.chunk_type.clone(),
            ch.content.clone(),
            segmented,
            bbox_json,
            token_count,
            ch.bbox.clone(),
        ));
    }

    let mut metric_inputs: Vec<(i32, String, crate::models::BBox)> = Vec::new();
    let now = Utc::now().to_rfc3339();

    {
        let tx = conn.unchecked_transaction()?;
        tx.execute("DELETE FROM report_sections WHERE report_id = ?1", params![report_id])?;
        tx.execute("DELETE FROM report_chunks WHERE report_id = ?1", params![report_id])?;

        let mut section_ids: Vec<String> = Vec::with_capacity(parsed.sections.len());
        {
            let mut sec_stmt = tx.prepare(
                "INSERT INTO report_sections (
                    id, report_id, section_code, title, level, start_page, end_page, is_core_chapter
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for (idx, sec) in parsed.sections.iter().enumerate() {
                let sid = format!("{}-sec-{}", report_id, idx);
                sec_stmt.execute(params![
                    sid,
                    report_id,
                    sec.section_code,
                    sec.title,
                    sec.level,
                    sec.start_page,
                    sec.end_page,
                    if sec.is_core_chapter { 1 } else { 0 },
                ])?;
                section_ids.push(sid);
            }
        }

        {
            let mut ch_stmt = tx.prepare(
                "INSERT INTO report_chunks (
                    report_id, page_number, chunk_index, section_id, chunk_type,
                    content, segmented_content, bbox_json, token_count
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for (page_number, chunk_index, section_idx, chunk_type, content, segmented, bbox_json, token_count, bbox) in prepared_chunks {
                let section_id = section_idx.and_then(|i| section_ids.get(i)).cloned();
                ch_stmt.execute(params![
                    report_id,
                    page_number,
                    chunk_index,
                    section_id,
                    chunk_type,
                    content,
                    segmented,
                    bbox_json,
                    token_count,
                ])?;
                if page_number <= 35 {
                    metric_inputs.push((page_number, content, bbox));
                }
            }
        }

        tx.execute(
            "UPDATE reports SET page_count = ?1, parse_status = 'parsed', error_message = NULL, indexed_at = ?2
             WHERE id = ?3",
            params![parsed.page_count, now, report_id],
        )?;
        tx.commit()?;
    }

    // Best-effort deterministic L1 extraction of core A-share metrics (never overrides human_verified)
    let _ = extract_basic_metrics_from_chunks(conn, &company_id, report_id, fiscal_year, &metric_inputs);

    get_report_record(conn, report_id)?
        .ok_or_else(|| anyhow!("更新后无法读取年报记录"))
}

/// Stage 2 (Background-friendly): computes ONNX semantic embeddings for all un-embedded chunks
/// of `report_id`, prioritizing core chapters (Ch 2/3) first and committing in batches of 128
/// so UI reads and searches stay unblocked.
pub fn embed_report_chunks<F>(
    conn: &Connection,
    embedder: &LocalEmbedder,
    report_id: &str,
    mut on_progress: F,
) -> Result<usize>
where
    F: FnMut(usize, usize),
{
    let mut stmt = conn.prepare(
        "SELECT c.id, c.content
         FROM report_chunks c
         LEFT JOIN report_sections s ON c.section_id = s.id
         LEFT JOIN chunk_embeddings e ON e.chunk_id = c.id
         WHERE c.report_id = ?1 AND e.chunk_id IS NULL
         ORDER BY COALESCE(s.is_core_chapter, 0) DESC, c.page_number ASC, c.chunk_index ASC",
    )?;
    let pending: Vec<(i64, String)> = stmt
        .query_map(params![report_id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let total = pending.len();
    if total == 0 {
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE reports SET parse_status = 'indexed', indexed_at = ?1 WHERE id = ?2",
            params![now, report_id],
        )?;
        return Ok(0);
    }

    let mut embedded_total = 0usize;
    for window in pending.chunks(128) {
        let texts: Vec<String> = window.iter().map(|(_, t)| t.clone()).collect();
        let base_done = embedded_total;
        let vectors = embedder.embed_passages_with_progress(&texts, |done_in_win, _| {
            on_progress(base_done + done_in_win, total);
        })?;

        let tx = conn.unchecked_transaction()?;
        {
            let mut ins = tx.prepare(
                "INSERT INTO chunk_embeddings (chunk_id, model_id, dim, vector)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(chunk_id) DO UPDATE SET
                    model_id = excluded.model_id,
                    dim = excluded.dim,
                    vector = excluded.vector",
            )?;
            for ((cid, _), vec) in window.iter().zip(vectors.iter()) {
                let blob = encode_vec_f32(vec);
                ins.execute(params![cid, DEFAULT_MODEL_ID, vec.len() as i64, blob])?;
                embedded_total += 1;
            }
        }
        tx.commit()?;
    }

    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE reports SET parse_status = 'indexed', error_message = NULL, indexed_at = ?1
         WHERE id = ?2",
        params![now, report_id],
    )?;
    Ok(embedded_total)
}

pub fn index_report_from_pdf(
    conn: &Connection,
    embedder: Option<&LocalEmbedder>,
    report_id: &str,
) -> Result<ReportRecord> {
    let rec = index_report_stage1_fast(conn, report_id)?;
    if let Some(emb) = embedder {
        embed_report_chunks(conn, emb, report_id, |_, _| {})?;
        return get_report_record(conn, report_id)?
            .ok_or_else(|| anyhow!("更新后无法读取年报记录"));
    }
    Ok(rec)
}

pub fn get_report_record(conn: &Connection, report_id: &str) -> Result<Option<ReportRecord>> {
    conn.query_row(
        "SELECT r.id, r.company_id, r.market, r.fiscal_year, COALESCE(r.report_type, 'annual'),
                r.title, r.announcement_id,
                r.sha256, r.file_path, r.page_count, r.is_revised, r.parse_status,
                r.error_message, r.indexed_at, r.created_at,
                (SELECT COUNT(*) FROM report_chunks c WHERE c.report_id = r.id) AS chunk_count
         FROM reports r WHERE r.id = ?1",
        params![report_id],
        row_to_report,
    )
    .optional()
    .map_err(Into::into)
}

pub fn list_company_reports(conn: &Connection, company_id: &str) -> Result<Vec<ReportRecord>> {
    let mut stmt = conn.prepare(
        "SELECT r.id, r.company_id, r.market, r.fiscal_year, COALESCE(r.report_type, 'annual'),
                r.title, r.announcement_id,
                r.sha256, r.file_path, r.page_count, r.is_revised, r.parse_status,
                r.error_message, r.indexed_at, r.created_at,
                (SELECT COUNT(*) FROM report_chunks c WHERE c.report_id = r.id) AS chunk_count
         FROM reports r
         WHERE r.company_id = ?1
         ORDER BY r.fiscal_year DESC, r.is_revised DESC, r.created_at DESC",
    )?;
    let rows = stmt.query_map(params![company_id], row_to_report)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn row_to_report(r: &rusqlite::Row<'_>) -> rusqlite::Result<ReportRecord> {
    Ok(ReportRecord {
        id: r.get(0)?,
        company_id: r.get(1)?,
        market: r.get(2)?,
        fiscal_year: r.get(3)?,
        report_type: r.get(4)?,
        title: r.get(5)?,
        announcement_id: r.get(6)?,
        sha256: r.get(7)?,
        file_path: r.get(8)?,
        page_count: r.get(9)?,
        is_revised: r.get::<_, i64>(10)? != 0,
        parse_status: r.get(11)?,
        error_message: r.get(12)?,
        indexed_at: r.get(13)?,
        created_at: r.get(14)?,
        chunk_count: r.get(15)?,
    })
}

pub fn list_report_sections(conn: &Connection, report_id: &str) -> Result<Vec<ReportSection>> {
    let mut stmt = conn.prepare(
        "SELECT id, report_id, section_code, title, level, start_page, end_page, is_core_chapter
         FROM report_sections WHERE report_id = ?1 ORDER BY start_page ASC, id ASC",
    )?;
    let rows = stmt.query_map(params![report_id], |r| {
        Ok(ReportSection {
            id: r.get(0)?,
            report_id: r.get(1)?,
            section_code: r.get(2)?,
            title: r.get(3)?,
            level: r.get(4)?,
            start_page: r.get(5)?,
            end_page: r.get(6)?,
            is_core_chapter: r.get::<_, i64>(7)? != 0,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn read_report_page_chunks(
    conn: &Connection,
    report_id: &str,
    page_number: i32,
) -> Result<Vec<ReportChunk>> {
    let mut stmt = conn.prepare(
        "SELECT id, report_id, page_number, chunk_index, section_id, chunk_type,
                content, bbox_json, token_count
         FROM report_chunks
         WHERE report_id = ?1 AND page_number = ?2
         ORDER BY chunk_index ASC",
    )?;
    let rows = stmt.query_map(params![report_id, page_number], |r| {
        let bbox_raw: Option<String> = r.get(7)?;
        Ok(ReportChunk {
            id: r.get(0)?,
            report_id: r.get(1)?,
            page_number: r.get(2)?,
            chunk_index: r.get(3)?,
            section_id: r.get(4)?,
            chunk_type: r.get(5)?,
            content: r.get(6)?,
            bbox: parse_bbox(bbox_raw),
            token_count: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn vector_search_chunks_scoped(
    conn: &Connection,
    query_vec: &[f32],
    company_id: Option<&str>,
    report_id: Option<&str>,
    scope: SearchScope,
    limit: usize,
) -> Vec<(i64, f32)> {
    let mut sql = String::from(
        "SELECT e.chunk_id, e.vector
         FROM chunk_embeddings e
         JOIN report_chunks c ON c.id = e.chunk_id
         JOIN reports r ON r.id = c.report_id
         LEFT JOIN report_sections s ON s.id = c.section_id
         WHERE 1=1",
    );
    let mut bind_vals: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(cid) = company_id {
        sql.push_str(&format!(" AND r.company_id = ?{}", bind_vals.len() + 1));
        bind_vals.push(cid.to_string().into());
    }
    if let Some(rid) = report_id {
        sql.push_str(&format!(" AND c.report_id = ?{}", bind_vals.len() + 1));
        bind_vals.push(rid.to_string().into());
    }
    sql.push_str(scope_sql_clause(scope));

    let Ok(mut stmt) = conn.prepare(&sql) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map(rusqlite::params_from_iter(bind_vals), |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
    }) else {
        return Vec::new();
    };

    let mut scored: Vec<(i64, f32)> = Vec::new();
    for item in rows.flatten() {
        let vec = decode_vec_f32(&item.1);
        if vec.len() == query_vec.len() {
            let sim = dot_product(query_vec, &vec);
            scored.push((item.0, sim));
        }
    }
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(limit);
    scored
}

/// Hybrid RAG retrieval combining jieba-rs FTS5 BM25 + offline ONNX vector cosine via RRF (k = 60),
/// supporting granular chapter scopes: Narrative (Sections 1-7), CoreChapters (2-3), FinancialReport (8+), or All.
pub fn hybrid_search_scoped(
    conn: &Connection,
    embedder: Option<&LocalEmbedder>,
    query: &str,
    company_id: Option<&str>,
    report_id: Option<&str>,
    scope: SearchScope,
    top_k: usize,
) -> Result<Vec<SearchHit>> {
    let fts_hits = fts_search_chunks_scoped(conn, query, company_id, report_id, scope, 40);
    let vec_hits = if let Some(emb) = embedder {
        match emb.embed_query(query) {
            Ok(qvec) => vector_search_chunks_scoped(conn, &qvec, company_id, report_id, scope, 40),
            Err(_) => Vec::new(),
        }
    } else {
        Vec::new()
    };

    const RRF_K: f64 = 60.0;
    let mut scores: HashMap<i64, (f64, Option<usize>, Option<usize>)> = HashMap::new();

    for (rank, (cid, _)) in fts_hits.iter().enumerate() {
        let entry = scores.entry(*cid).or_insert((0.0, None, None));
        entry.0 += 1.0 / (RRF_K + (rank + 1) as f64);
        entry.1 = Some(rank + 1);
    }
    for (rank, (cid, _)) in vec_hits.iter().enumerate() {
        let entry = scores.entry(*cid).or_insert((0.0, None, None));
        entry.0 += 1.0 / (RRF_K + (rank + 1) as f64);
        entry.2 = Some(rank + 1);
    }

    let mut ranked: Vec<(i64, f64, Option<usize>, Option<usize>)> = scores
        .into_iter()
        .map(|(cid, (s, br, vr))| (cid, s, br, vr))
        .collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    ranked.truncate(top_k.max(1));

    let mut out = Vec::with_capacity(ranked.len());
    for (cid, score, bm25_rank, vec_rank) in ranked {
        let row = conn
            .query_row(
                "SELECT c.id, c.report_id, r.title, r.fiscal_year, c.page_number,
                        s.title, c.chunk_type, c.content, c.bbox_json
                 FROM report_chunks c
                 JOIN reports r ON r.id = c.report_id
                 LEFT JOIN report_sections s ON s.id = c.section_id
                 WHERE c.id = ?1",
                params![cid],
                |r| {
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
                        score,
                        bm25_rank,
                        vec_rank,
                    })
                },
            )
            .optional()?;
        if let Some(hit) = row {
            out.push(hit);
        }
    }

    Ok(out)
}

pub fn hybrid_search(
    conn: &Connection,
    embedder: Option<&LocalEmbedder>,
    query: &str,
    company_id: Option<&str>,
    report_id: Option<&str>,
    core_chapters_only: bool,
    top_k: usize,
) -> Result<Vec<SearchHit>> {
    let scope = if core_chapters_only {
        SearchScope::CoreChapters
    } else {
        SearchScope::All
    };
    hybrid_search_scoped(conn, embedder, query, company_id, report_id, scope, top_k)
}

/// Load cleaned core chapters (e.g. Chapter/Section 2 financial summary + Chapter/Section 3 MD&A)
/// strictly in page order for long-context playbooks like `first_three_chapters`.
/// Falls back safely to pages 1..=50 (never dumping an entire 350-page report) if no core section exists.
pub fn load_core_chapter_hits(
    conn: &Connection,
    company_id: Option<&str>,
    report_id: Option<&str>,
    max_total_chars: usize,
) -> Result<Vec<SearchHit>> {
    let target_report_id = if let Some(rid) = report_id.filter(|s| !s.trim().is_empty()) {
        Some(rid.to_string())
    } else if let Some(cid) = company_id.filter(|s| !s.trim().is_empty()) {
        conn.query_row(
            "SELECT r.id FROM reports r
             WHERE r.company_id = ?1
               AND EXISTS (SELECT 1 FROM report_chunks c WHERE c.report_id = r.id)
             ORDER BY CASE WHEN COALESCE(r.report_type, 'annual') = 'annual' THEN 0 ELSE 1 END,
                      r.fiscal_year DESC, r.is_revised DESC, r.created_at DESC
             LIMIT 1",
            params![cid],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    } else {
        None
    };

    let Some(rid) = target_report_id else {
        return Ok(Vec::new());
    };

    let core_sections: Vec<ReportSection> = list_report_sections(conn, &rid)?
        .into_iter()
        .filter(|s| s.is_core_chapter && s.section_code != "全文")
        .collect();

    let query_section_chunks = |sec_id: Option<&str>, start_p: i32, end_p: i32, budget: usize| -> Vec<SearchHit> {
        let mut out = Vec::new();
        let mut used = 0usize;
        let sql = if sec_id.is_some() {
            "SELECT c.id, c.report_id, r.title, r.fiscal_year, c.page_number,
                    s.title, c.chunk_type, c.content, c.bbox_json
             FROM report_chunks c
             JOIN reports r ON r.id = c.report_id
             LEFT JOIN report_sections s ON s.id = c.section_id
             WHERE c.report_id = ?1 AND c.section_id = ?2
             ORDER BY c.page_number ASC, c.chunk_index ASC"
        } else {
            "SELECT c.id, c.report_id, r.title, r.fiscal_year, c.page_number,
                    s.title, c.chunk_type, c.content, c.bbox_json
             FROM report_chunks c
             JOIN reports r ON r.id = c.report_id
             LEFT JOIN report_sections s ON s.id = c.section_id
             WHERE c.report_id = ?1 AND c.page_number BETWEEN ?2 AND ?3
             ORDER BY c.page_number ASC, c.chunk_index ASC"
        };
        let Ok(mut stmt) = conn.prepare(sql) else {
            return out;
        };
        let mapper = |r: &rusqlite::Row<'_>| {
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
                score: 1.0,
                bm25_rank: None,
                vec_rank: None,
            })
        };
        let rows: Vec<SearchHit> = if let Some(sid) = sec_id {
            stmt.query_map(params![rid, sid], mapper)
                .ok()
                .map(|it| it.flatten().collect())
                .unwrap_or_default()
        } else {
            stmt.query_map(params![rid, start_p, end_p], mapper)
                .ok()
                .map(|it| it.flatten().collect())
                .unwrap_or_default()
        };

        for hit in rows {
            if is_noise_chunk(&hit.content) {
                continue;
            }
            let len = hit.content.chars().count();
            if used > 0 && used + len > budget {
                break;
            }
            used += len;
            out.push(hit);
        }
        out
    };

    if core_sections.is_empty() {
        // Safe front-window fallback: pages 1..=50 only, never entire 350-page report
        return Ok(query_section_chunks(None, 1, 50, max_total_chars));
    }

    let mut all_hits = Vec::new();
    let total_budget = max_total_chars.max(4000);
    if core_sections.len() == 1 {
        all_hits.extend(query_section_chunks(
            Some(&core_sections[0].id),
            core_sections[0].start_page,
            core_sections[0].end_page,
            total_budget,
        ));
    } else {
        // Give the first core chapter (usually Ch.2 financial summary) ~1/3 budget
        // and share remaining ~2/3 across MD&A / subsequent core chapters so Ch.3 is never starved.
        let first_budget = (total_budget / 3).max(4000);
        let rest_count = core_sections.len() - 1;
        let rest_each = ((total_budget.saturating_sub(first_budget)) / rest_count).max(4000);
        for (idx, sec) in core_sections.iter().enumerate() {
            let b = if idx == 0 { first_budget } else { rest_each };
            all_hits.extend(query_section_chunks(Some(&sec.id), sec.start_page, sec.end_page, b));
        }
    }

    // Deduplicate by chunk_id while preserving page order
    let mut seen = std::collections::HashSet::new();
    all_hits.retain(|h| seen.insert(h.chunk_id));
    all_hits.sort_by_key(|h| (h.page_number, h.chunk_id));
    Ok(all_hits)
}
