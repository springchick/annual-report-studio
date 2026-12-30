use crate::db::{get_company_by_id, upsert_company};
use crate::market::eastmoney::{save_dividend_history, save_valuation_history};
use crate::market::valuation::{load_dividend_events, load_valuation_points};
use crate::metrics::{query_metrics, upsert_metric};
use crate::models::{
    BBox, Company, DividendEvent, FinancialMetric, FinpackSummary, ReportRecord, ReportSection,
    ValuationPoint,
};
use crate::rag::fts::segment_text;
use crate::rag::hybrid::{list_company_reports, list_report_sections};
use anyhow::{anyhow, Context, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

#[derive(Debug, Serialize, Deserialize)]
struct FinpackManifest {
    version: u32,
    company_id: String,
    company_code: String,
    company_name: String,
    report_count: usize,
    chunk_count: usize,
    embedding_count: usize,
    metric_count: usize,
}

#[derive(Debug, Serialize, Deserialize)]
struct ChunkExportRow {
    old_id: i64,
    report_id: String,
    page_number: i32,
    chunk_index: i32,
    section_id: Option<String>,
    chunk_type: String,
    content: String,
    bbox_json: String,
    token_count: i32,
}

#[derive(Debug, Serialize, Deserialize)]
struct EmbeddingExportRow {
    old_chunk_id: i64,
    model_id: String,
    dim: i64,
    vector_b64: String,
}

pub fn export_finpack(
    conn: &Connection,
    company_id: &str,
    out_path: &Path,
) -> Result<FinpackSummary> {
    let company = get_company_by_id(conn, company_id)?
        .ok_or_else(|| anyhow!("公司不存在: {}", company_id))?;
    let valuations = load_valuation_points(conn, company_id)?;
    let dividends = load_dividend_events(conn, company_id)?;
    let reports = list_company_reports(conn, company_id)?;
    let metrics = query_metrics(conn, company_id, true)?;

    let mut sections: Vec<ReportSection> = Vec::new();
    let mut chunks: Vec<ChunkExportRow> = Vec::new();
    let mut embeddings: Vec<EmbeddingExportRow> = Vec::new();

    for r in &reports {
        sections.extend(list_report_sections(conn, &r.id)?);
        let mut stmt = conn.prepare(
            "SELECT id, report_id, page_number, chunk_index, section_id, chunk_type,
                    content, bbox_json, token_count
             FROM report_chunks WHERE report_id = ?1 ORDER BY page_number, chunk_index",
        )?;
        let rows = stmt
            .query_map(params![r.id], |row| {
                Ok(ChunkExportRow {
                    old_id: row.get(0)?,
                    report_id: row.get(1)?,
                    page_number: row.get(2)?,
                    chunk_index: row.get(3)?,
                    section_id: row.get(4)?,
                    chunk_type: row.get(5)?,
                    content: row.get(6)?,
                    bbox_json: row.get(7)?,
                    token_count: row.get(8)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        for ch in &rows {
            if let Ok(Some((model_id, dim, blob))) = conn.query_row(
                "SELECT model_id, dim, vector FROM chunk_embeddings WHERE chunk_id = ?1",
                params![ch.old_id],
                |er| Ok((er.get::<_, String>(0)?, er.get::<_, i64>(1)?, er.get::<_, Vec<u8>>(2)?)),
            ).map(Some).or_else(|e| {
                if matches!(e, rusqlite::Error::QueryReturnedNoRows) { Ok(None) } else { Err(e) }
            }) {
                use base64::Engine;
                embeddings.push(EmbeddingExportRow {
                    old_chunk_id: ch.old_id,
                    model_id,
                    dim,
                    vector_b64: base64::engine::general_purpose::STANDARD.encode(blob),
                });
            }
        }
        chunks.extend(rows);
    }

    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create(out_path)
        .with_context(|| format!("create finpack {}", out_path.display()))?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let manifest = FinpackManifest {
        version: 1,
        company_id: company.id.clone(),
        company_code: company.code.clone(),
        company_name: company.name.clone(),
        report_count: reports.len(),
        chunk_count: chunks.len(),
        embedding_count: embeddings.len(),
        metric_count: metrics.len(),
    };

    zip.start_file("manifest.json", opts)?;
    zip.write_all(&serde_json::to_vec_pretty(&manifest)?)?;

    zip.start_file("company.json", opts)?;
    zip.write_all(&serde_json::to_vec(&company)?)?;

    zip.start_file("valuation_daily.json", opts)?;
    zip.write_all(&serde_json::to_vec(&valuations)?)?;

    zip.start_file("dividend_events.json", opts)?;
    zip.write_all(&serde_json::to_vec(&dividends)?)?;

    zip.start_file("reports.json", opts)?;
    zip.write_all(&serde_json::to_vec(&reports)?)?;

    zip.start_file("sections.json", opts)?;
    zip.write_all(&serde_json::to_vec(&sections)?)?;

    zip.start_file("chunks.json", opts)?;
    zip.write_all(&serde_json::to_vec(&chunks)?)?;

    zip.start_file("embeddings.json", opts)?;
    zip.write_all(&serde_json::to_vec(&embeddings)?)?;

    zip.start_file("metrics.json", opts)?;
    zip.write_all(&serde_json::to_vec(&metrics)?)?;

    for r in &reports {
        let p = Path::new(&r.file_path);
        if p.exists() {
            if let Some(fname) = p.file_name().and_then(|s| s.to_str()) {
                let bytes = std::fs::read(p)?;
                zip.start_file(format!("pdfs/{}", fname), opts)?;
                zip.write_all(&bytes)?;
            }
        }
    }

    zip.finish()?;

    Ok(FinpackSummary {
        company_code: company.code,
        company_name: company.name,
        report_count: reports.len(),
        chunk_count: chunks.len(),
        embedding_count: embeddings.len(),
        metric_count: metrics.len(),
        path: out_path.to_string_lossy().to_string(),
    })
}

pub fn import_finpack(
    conn: &Connection,
    finpack_path: &Path,
    pdfs_dir: &Path,
) -> Result<FinpackSummary> {
    std::fs::create_dir_all(pdfs_dir)?;
    let file = std::fs::File::open(finpack_path)?;
    let mut archive = ZipArchive::new(file)?;

    let read_json = |arch: &mut ZipArchive<std::fs::File>, name: &str| -> Result<Vec<u8>> {
        let mut entry = arch.by_name(name).with_context(|| format!("missing {} in finpack", name))?;
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        Ok(buf)
    };

    let company: Company = serde_json::from_slice(&read_json(&mut archive, "company.json")?)?;
    let valuations: Vec<ValuationPoint> =
        serde_json::from_slice(&read_json(&mut archive, "valuation_daily.json")?)?;
    let dividends: Vec<DividendEvent> =
        serde_json::from_slice(&read_json(&mut archive, "dividend_events.json")?)?;
    let reports: Vec<ReportRecord> =
        serde_json::from_slice(&read_json(&mut archive, "reports.json")?)?;
    let sections: Vec<ReportSection> =
        serde_json::from_slice(&read_json(&mut archive, "sections.json")?)?;
    let chunks: Vec<ChunkExportRow> =
        serde_json::from_slice(&read_json(&mut archive, "chunks.json")?)?;
    let embeddings: Vec<EmbeddingExportRow> =
        serde_json::from_slice(&read_json(&mut archive, "embeddings.json")?)?;
    let metrics: Vec<FinancialMetric> =
        serde_json::from_slice(&read_json(&mut archive, "metrics.json")?)?;

    upsert_company(conn, &company)?;
    save_valuation_history(conn, &company.id, &valuations)?;
    save_dividend_history(conn, &company.id, &dividends)?;

    // Extract bundled PDFs
    let mut extracted_pdfs: HashMap<String, String> = HashMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        if name.starts_with("pdfs/") && name.to_lowercase().ends_with(".pdf") {
            let fname = name.trim_start_matches("pdfs/");
            let dest = pdfs_dir.join(fname);
            let mut out = std::fs::File::create(&dest)?;
            std::io::copy(&mut entry, &mut out)?;
            extracted_pdfs.insert(fname.to_string(), dest.to_string_lossy().to_string());
        }
    }

    for r in &reports {
        let orig_fname = Path::new(&r.file_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let target_path = extracted_pdfs
            .get(orig_fname)
            .cloned()
            .unwrap_or_else(|| r.file_path.clone());
        conn.execute(
            "INSERT INTO reports (
                id, company_id, market, fiscal_year, title, announcement_id, sha256,
                file_path, page_count, is_revised, parse_status, error_message, indexed_at, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
            ON CONFLICT(sha256) DO UPDATE SET
                file_path = excluded.file_path,
                parse_status = excluded.parse_status",
            params![
                r.id,
                r.company_id,
                r.market,
                r.fiscal_year,
                r.title,
                r.announcement_id,
                r.sha256,
                target_path,
                r.page_count,
                if r.is_revised { 1 } else { 0 },
                r.parse_status,
                r.error_message,
                r.indexed_at,
                r.created_at,
            ],
        )?;
    }

    for s in &sections {
        conn.execute(
            "INSERT INTO report_sections (
                id, report_id, section_code, title, level, start_page, end_page, is_core_chapter
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(id) DO NOTHING",
            params![
                s.id,
                s.report_id,
                s.section_code,
                s.title,
                s.level,
                s.start_page,
                s.end_page,
                if s.is_core_chapter { 1 } else { 0 },
            ],
        )?;
    }

    let mut id_map: HashMap<i64, i64> = HashMap::new();
    for ch in &chunks {
        let segmented = segment_text(&ch.content);
        conn.execute(
            "INSERT INTO report_chunks (
                report_id, page_number, chunk_index, section_id, chunk_type,
                content, segmented_content, bbox_json, token_count
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                ch.report_id,
                ch.page_number,
                ch.chunk_index,
                ch.section_id,
                ch.chunk_type,
                ch.content,
                segmented,
                ch.bbox_json,
                ch.token_count,
            ],
        )?;
        id_map.insert(ch.old_id, conn.last_insert_rowid());
    }

    use base64::Engine;
    for emb in &embeddings {
        if let Some(&new_cid) = id_map.get(&emb.old_chunk_id) {
            if let Ok(blob) = base64::engine::general_purpose::STANDARD.decode(&emb.vector_b64) {
                conn.execute(
                    "INSERT INTO chunk_embeddings (chunk_id, model_id, dim, vector)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(chunk_id) DO UPDATE SET vector = excluded.vector",
                    params![new_cid, emb.model_id, emb.dim, blob],
                )?;
            }
        }
    }

    for m in &metrics {
        let _ = upsert_metric(conn, m, m.human_verified);
    }

    let _ = BBox::default();

    Ok(FinpackSummary {
        company_code: company.code,
        company_name: company.name,
        report_count: reports.len(),
        chunk_count: chunks.len(),
        embedding_count: embeddings.len(),
        metric_count: metrics.len(),
        path: finpack_path.to_string_lossy().to_string(),
    })
}
