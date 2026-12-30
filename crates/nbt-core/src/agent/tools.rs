//! Strict read-only local tool definitions and execution for the built-in Research Agent.
//! Every tool here ONLY performs SELECT queries against SQLite — never mutates config, metrics, or files.

use crate::db::{get_company_by_code, get_company_by_id, list_companies};
use crate::diff::list_promise_audits;
use crate::market::valuation::build_valuation_dashboard;
use crate::matrix::{get_matrix_run_detail, list_matrix_runs};
use crate::metrics::query_metrics;
use crate::models::{BBox, Citation};
use crate::rag::embedder::LocalEmbedder;
use crate::rag::fts::{is_financial_report_section_title, SearchScope};
use crate::rag::hybrid::{
    get_report_record, hybrid_search_scoped, list_company_reports, list_report_sections,
    read_report_page_chunks,
};
use crate::llm::LlmToolSpec;
use anyhow::Result;
use rusqlite::Connection;
use serde_json::{json, Value};

pub const ALLOWED_READ_ONLY_TOOLS: &[&str] = &[
    "list_companies",
    "get_report_outline",
    "get_valuation_and_dividends",
    "search_annual_reports",
    "query_financial_metrics",
    "read_report_page",
    "query_matrix_runs",
    "query_promise_audits",
];

pub fn read_only_tool_specs() -> Vec<LlmToolSpec> {
    vec![
        LlmToolSpec {
            name: "list_companies".to_string(),
            description: "列出本地「年报通」数据库中自选股与已缓存公司，含最新价格、PE-TTM、PB-MRQ 与已入库定期报告数量。".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "watchlist_only": {
                        "type": "boolean",
                        "description": "是否仅返回自选股，默认 false"
                    }
                }
            }),
        },
        LlmToolSpec {
            name: "get_report_outline".to_string(),
            description: "查看指定公司已入库定期报告列表及自动识别的章节目录与页码区间，并区分 narrative（前七节正文）与 financial_report（第八节及以后财务报告/附注）。".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "code": { "type": "string", "description": "股票代码，如 600036 或 600900" },
                    "report_id": { "type": "string", "description": "可选：指定单份报告 ID" }
                }
            }),
        },
        LlmToolSpec {
            name: "get_valuation_and_dividends".to_string(),
            description: "获取指定股票的 PE-TTM/PB-MRQ 历史百分位、5档估值灯、静态股息率与 TTM 股息率及分子分母公式明细。".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "code": { "type": "string", "description": "股票代码，如 600519" },
                    "window": {
                        "type": "string",
                        "enum": ["3y", "5y", "10y", "all"],
                        "description": "估值百分位统计窗口，默认 5y"
                    }
                },
                "required": ["code"]
            }),
        },
        LlmToolSpec {
            name: "search_annual_reports".to_string(),
            description: "在本地已入库年报/半年报/季报中执行混合检索（jieba-rs FTS5 BM25 + 离线 ONNX 向量 RRF），返回带页码与 bbox 的原文切片。默认 scope=\"narrative\"（前七节正文），查附注明细时传 financial_report 或 all。".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "检索关键词或自然语言问题" },
                    "code": { "type": "string", "description": "可选：限定股票代码" },
                    "report_id": { "type": "string", "description": "可选：限定单份报告 ID" },
                    "scope": {
                        "type": "string",
                        "enum": ["narrative", "core_chapters", "financial_report", "all"],
                        "description": "默认 narrative（前七节正文）；core_chapters=二三章；financial_report=第八节及以后财务报告与附注；all=全本"
                    },
                    "top_k": { "type": "integer", "description": "返回切片条数（1-16），默认 8" }
                },
                "required": ["query"]
            }),
        },
        LlmToolSpec {
            name: "query_financial_metrics".to_string(),
            description: "只读查询指定公司多年度结构化财务指标台账，支持最新重述与当年初报口径，并返回勾稽状态与 human_verified 人工锁定标记。".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "code": { "type": "string", "description": "股票代码" },
                    "restated": { "type": "boolean", "description": "是否按最新重述口径返回，默认 true" }
                },
                "required": ["code"]
            }),
        },
        LlmToolSpec {
            name: "read_report_page".to_string(),
            description: "按 report_id 和页码精读某份报告指定页面的全部文本块，适合核对完整财务报表页或关键附注上下文。".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "report_id": { "type": "string", "description": "报告 ID" },
                    "page_number": { "type": "integer", "description": "页码（从 1 开始）" }
                },
                "required": ["report_id", "page_number"]
            }),
        },
        LlmToolSpec {
            name: "query_matrix_runs".to_string(),
            description: "只读查询用户在「矩阵研究台」已跑出的跨年/跨公司研究矩阵列表或指定 run_id 的完整单元格结论与页码溯源。".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "run_id": { "type": "string", "description": "可选：指定某次运行 ID 查看全部单元格" },
                    "code": { "type": "string", "description": "可选：按股票代码过滤" },
                    "limit": { "type": "integer", "description": "列表上限，默认 8" }
                }
            }),
        },
        LlmToolSpec {
            name: "query_promise_audits".to_string(),
            description: "只读查询指定公司在「对比核验」中沉淀的管理层「画饼核验」台账（前一年经营计划 vs 次年兑现情况及双年页码）。".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "code": { "type": "string", "description": "股票代码" },
                    "status": {
                        "type": "string",
                        "enum": ["fulfilled", "partial", "unfulfilled", "scope_changed"],
                        "description": "可选：按兑现状态过滤"
                    }
                },
                "required": ["code"]
            }),
        },
    ]
}

pub struct ToolExecutionOutcome {
    pub payload_json: String,
    pub summary: String,
    pub citations: Vec<Citation>,
    pub ok: bool,
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut out: String = text.chars().take(max_chars).collect();
    if text.chars().count() > max_chars {
        out.push('…');
    }
    out
}

fn resolve_company_by_code_or_default(
    conn: &Connection,
    code_arg: Option<&str>,
    default_company_id: Option<&str>,
) -> Result<Option<crate::models::Company>> {
    if let Some(code) = code_arg.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(c) = get_company_by_code(conn, code)? {
            return Ok(Some(c));
        }
        if let Some(c) = get_company_by_id(conn, code)? {
            return Ok(Some(c));
        }
    }
    if let Some(cid) = default_company_id.map(str::trim).filter(|s| !s.is_empty()) {
        return get_company_by_id(conn, cid);
    }
    Ok(None)
}

/// Execute one read-only tool call locally against SQLite + optional ONNX embedder.
/// Rejects any tool name outside `ALLOWED_READ_ONLY_TOOLS`.
pub fn execute_read_only_tool(
    conn: &Connection,
    embedder: Option<&LocalEmbedder>,
    tool_name: &str,
    args: &Value,
    default_company_id: Option<&str>,
    locked_company_only: bool,
) -> ToolExecutionOutcome {
    if !ALLOWED_READ_ONLY_TOOLS.contains(&tool_name) {
        let msg = format!(
            "安全拦截：内置投研智能体仅允许调用 8 个只读查询工具，拒绝未知或写操作工具 `{}`。",
            tool_name
        );
        return ToolExecutionOutcome {
            payload_json: json!({ "error": msg }).to_string(),
            summary: msg,
            citations: Vec::new(),
            ok: false,
        };
    }

    match execute_inner(
        conn,
        embedder,
        tool_name,
        args,
        default_company_id,
        locked_company_only,
    ) {
        Ok(outcome) => outcome,
        Err(err) => {
            let msg = format!("工具 `{}` 查询失败：{}", tool_name, err);
            ToolExecutionOutcome {
                payload_json: json!({ "error": msg }).to_string(),
                summary: msg,
                citations: Vec::new(),
                ok: false,
            }
        }
    }
}

fn execute_inner(
    conn: &Connection,
    embedder: Option<&LocalEmbedder>,
    tool_name: &str,
    args: &Value,
    default_company_id: Option<&str>,
    locked_company_only: bool,
) -> Result<ToolExecutionOutcome> {
    let mut citations = Vec::new();
    match tool_name {
        "list_companies" => {
            let wl_only = args
                .get("watchlist_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let comps = list_companies(conn, wl_only)?;
            let mut items = Vec::new();
            for c in comps {
                let reports = list_company_reports(conn, &c.id)?;
                items.push(json!({
                    "id": c.id,
                    "code": c.code,
                    "name": c.name,
                    "market": c.market,
                    "in_watchlist": c.in_watchlist,
                    "latest_price": c.latest_price,
                    "latest_pe_ttm": c.latest_pe_ttm,
                    "latest_pb_mrq": c.latest_pb_mrq,
                    "report_count": reports.len(),
                }));
            }
            let summary = format!("共找到 {} 家本地公司记录", items.len());
            Ok(ToolExecutionOutcome {
                payload_json: json!({ "companies": items }).to_string(),
                summary,
                citations,
                ok: true,
            })
        }
        "get_report_outline" => {
            let code = args.get("code").and_then(|v| v.as_str());
            let report_id = args.get("report_id").and_then(|v| v.as_str());
            let mut target_reports = Vec::new();

            if let Some(rid) = report_id.map(str::trim).filter(|s| !s.is_empty()) {
                if let Some(rec) = get_report_record(conn, rid)? {
                    target_reports.push(rec);
                }
            } else if let Some(comp) =
                resolve_company_by_code_or_default(conn, code, default_company_id)?
            {
                target_reports = list_company_reports(conn, &comp.id)?;
            } else {
                let msg = "未找到对应公司，请先调用 list_companies 确认股票代码。".to_string();
                return Ok(ToolExecutionOutcome {
                    payload_json: json!({ "error": msg }).to_string(),
                    summary: msg,
                    citations,
                    ok: false,
                });
            }

            let mut out = Vec::new();
            for rec in target_reports {
                let secs = list_report_sections(conn, &rec.id)?;
                let fin_start = secs
                    .iter()
                    .find(|s| is_financial_report_section_title(&s.title))
                    .map(|s| s.start_page);
                let sec_items: Vec<Value> = secs
                    .iter()
                    .map(|s| {
                        let zone = if let Some(fp) = fin_start {
                            if s.start_page >= fp {
                                "financial_report"
                            } else {
                                "narrative"
                            }
                        } else if is_financial_report_section_title(&s.title) {
                            "financial_report"
                        } else {
                            "narrative"
                        };
                        json!({
                            "section_code": s.section_code,
                            "title": s.title,
                            "start_page": s.start_page,
                            "end_page": s.end_page,
                            "is_core_chapter": s.is_core_chapter,
                            "zone": zone,
                        })
                    })
                    .collect();
                out.push(json!({
                    "report_id": rec.id,
                    "fiscal_year": rec.fiscal_year,
                    "report_type": rec.report_type,
                    "title": rec.title,
                    "page_count": rec.page_count,
                    "chunk_count": rec.chunk_count,
                    "financial_report_start_page": fin_start,
                    "sections": sec_items,
                }));
            }
            let summary = format!("返回 {} 份已入库报告及章节目录", out.len());
            Ok(ToolExecutionOutcome {
                payload_json: json!({ "reports": out }).to_string(),
                summary,
                citations,
                ok: true,
            })
        }
        "get_valuation_and_dividends" => {
            let code = args.get("code").and_then(|v| v.as_str());
            let window = args.get("window").and_then(|v| v.as_str()).unwrap_or("5y");
            let Some(comp) = resolve_company_by_code_or_default(conn, code, default_company_id)?
            else {
                let msg = "未在本地库找到目标股票估值数据。".to_string();
                return Ok(ToolExecutionOutcome {
                    payload_json: json!({ "error": msg }).to_string(),
                    summary: msg,
                    citations,
                    ok: false,
                });
            };
            let dash = build_valuation_dashboard(conn, &comp.id, window, "month", true, None)?;
            // Return compact summary (avoid flooding LLM context with 1200 daily valuation points)
            let payload = json!({
                "company": { "code": dash.company.code, "name": dash.company.name, "latest_price": dash.company.latest_price },
                "window": dash.window,
                "as_of_date": dash.as_of_date,
                "pe_summary": dash.pe_summary,
                "pb_summary": dash.pb_summary,
                "static_dividend": dash.static_dividend,
                "ttm_dividend": dash.ttm_dividend,
                "recent_dividends": dash.dividends.iter().take(6).collect::<Vec<_>>(),
            });
            let summary = format!(
                "{}({}) 估值灯：PE {} · 静态股息率 {}%",
                dash.company.name,
                dash.company.code,
                dash.pe_summary.light_label,
                dash.static_dividend
                    .yield_pct
                    .map(|v| format!("{:.2}", v))
                    .unwrap_or_else(|| "--".to_string())
            );
            Ok(ToolExecutionOutcome {
                payload_json: payload.to_string(),
                summary,
                citations,
                ok: true,
            })
        }
        "search_annual_reports" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let code = args.get("code").and_then(|v| v.as_str());
            let report_id = args
                .get("report_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let scope_arg = args.get("scope").and_then(|v| v.as_str());
            let scope = if scope_arg.is_some() {
                SearchScope::from_str_opt(scope_arg, false)
            } else {
                SearchScope::Narrative
            };
            let top_k = args
                .get("top_k")
                .and_then(|v| v.as_u64())
                .unwrap_or(8)
                .clamp(1, 16) as usize;

            let effective_company_id = if locked_company_only && default_company_id.is_some() {
                default_company_id.map(|s| s.to_string())
            } else if let Some(c) = code.map(str::trim).filter(|s| !s.is_empty()) {
                resolve_company_by_code_or_default(conn, Some(c), None)?.map(|comp| comp.id)
            } else {
                default_company_id.map(|s| s.to_string())
            };

            let mut actual_scope = scope;
            let mut hits = hybrid_search_scoped(
                conn,
                embedder,
                query,
                effective_company_id.as_deref(),
                report_id,
                actual_scope,
                top_k,
            )?;
            if hits.is_empty() && actual_scope == SearchScope::Narrative {
                actual_scope = SearchScope::All;
                hits = hybrid_search_scoped(
                    conn,
                    embedder,
                    query,
                    effective_company_id.as_deref(),
                    report_id,
                    actual_scope,
                    top_k,
                )?;
            }

            let compact_hits: Vec<Value> = hits
                .iter()
                .map(|h| {
                    let label = format!("{}年报 P{}", h.fiscal_year, h.page_number);
                    citations.push(Citation {
                        label: label.clone(),
                        report_id: h.report_id.clone(),
                        fiscal_year: h.fiscal_year,
                        page_number: h.page_number,
                        bbox: h.bbox.clone(),
                        snippet: truncate_chars(&h.content, 160),
                    });
                    json!({
                        "citation": label,
                        "report_id": h.report_id,
                        "fiscal_year": h.fiscal_year,
                        "page_number": h.page_number,
                        "section_title": h.section_title,
                        "content": truncate_chars(&h.content, 650),
                        "score": (h.score * 10000.0).round() / 10000.0,
                    })
                })
                .collect();

            let summary = format!(
                "范围 {} 命中 {} 条原文切片",
                actual_scope.as_str(),
                compact_hits.len()
            );
            Ok(ToolExecutionOutcome {
                payload_json: json!({
                    "scope": actual_scope.as_str(),
                    "hits": compact_hits
                })
                .to_string(),
                summary,
                citations,
                ok: true,
            })
        }
        "query_financial_metrics" => {
            let code = args.get("code").and_then(|v| v.as_str());
            let restated = args.get("restated").and_then(|v| v.as_bool()).unwrap_or(true);
            let Some(comp) = resolve_company_by_code_or_default(conn, code, default_company_id)?
            else {
                let msg = "未找到对应公司的结构化财务指标台账。".to_string();
                return Ok(ToolExecutionOutcome {
                    payload_json: json!({ "error": msg }).to_string(),
                    summary: msg,
                    citations,
                    ok: false,
                });
            };
            let metrics = query_metrics(conn, &comp.id, restated)?;
            for m in &metrics {
                if let (Some(rid), Some(pg)) = (&m.source_report_id, m.source_page) {
                    citations.push(Citation {
                        label: format!("{}年报 P{}", m.report_year, pg),
                        report_id: rid.clone(),
                        fiscal_year: m.report_year,
                        page_number: pg,
                        bbox: m.source_bbox.clone().unwrap_or_default(),
                        snippet: format!(
                            "{} ({}财年): {} {}",
                            m.metric_label,
                            m.fiscal_year,
                            m.value_num
                                .map(|v| format!("{:.2}", v))
                                .or_else(|| m.value_text.clone())
                                .unwrap_or_else(|| "--".to_string()),
                            m.unit_scale
                        ),
                    });
                }
            }
            let compact: Vec<Value> = metrics
                .iter()
                .take(80)
                .map(|m| {
                    json!({
                        "metric_key": m.metric_key,
                        "metric_label": m.metric_label,
                        "fiscal_year": m.fiscal_year,
                        "report_year": m.report_year,
                        "value_num": m.value_num,
                        "value_text": m.value_text,
                        "unit_scale": m.unit_scale,
                        "currency": m.currency,
                        "check_status": m.check_status,
                        "human_verified": m.human_verified,
                        "source_page": m.source_page,
                    })
                })
                .collect();
            let summary = format!("{}({}) 返回 {} 条结构化指标", comp.name, comp.code, compact.len());
            Ok(ToolExecutionOutcome {
                payload_json: json!({
                    "company": { "code": comp.code, "name": comp.name },
                    "restated": restated,
                    "metrics": compact
                })
                .to_string(),
                summary,
                citations,
                ok: true,
            })
        }
        "read_report_page" => {
            let report_id = args.get("report_id").and_then(|v| v.as_str()).unwrap_or("").trim();
            let page_number = args.get("page_number").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
            let rec = get_report_record(conn, report_id)?;
            let fiscal_year = rec.as_ref().map(|r| r.fiscal_year).unwrap_or(0);
            let chunks = read_report_page_chunks(conn, report_id, page_number)?;
            if let Some(first) = chunks.first() {
                citations.push(Citation {
                    label: format!("{}年报 P{}", fiscal_year, page_number),
                    report_id: report_id.to_string(),
                    fiscal_year,
                    page_number,
                    bbox: first.bbox.clone(),
                    snippet: truncate_chars(&first.content, 160),
                });
            }
            let compact: Vec<Value> = chunks
                .iter()
                .map(|c| {
                    json!({
                        "chunk_index": c.chunk_index,
                        "chunk_type": c.chunk_type,
                        "content": truncate_chars(&c.content, 800)
                    })
                })
                .collect();
            let summary = format!("读取 {} P{}（{} 个文本块）", report_id, page_number, compact.len());
            Ok(ToolExecutionOutcome {
                payload_json: json!({
                    "report_id": report_id,
                    "fiscal_year": fiscal_year,
                    "page_number": page_number,
                    "chunks": compact
                })
                .to_string(),
                summary,
                citations,
                ok: true,
            })
        }
        "query_matrix_runs" => {
            let run_id = args
                .get("run_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(rid) = run_id {
                let Some(detail) = get_matrix_run_detail(conn, rid)? else {
                    let msg = format!("未找到 Matrix 运行记录: {}", rid);
                    return Ok(ToolExecutionOutcome {
                        payload_json: json!({ "error": msg }).to_string(),
                        summary: msg,
                        citations,
                        ok: false,
                    });
                };
                for cell in &detail.cells {
                    if let (Some(rep_id), Some(pg)) = (&cell.source_report_id, cell.source_page) {
                        citations.push(Citation {
                            label: format!("{}年报 P{}", cell.fiscal_year, pg),
                            report_id: rep_id.clone(),
                            fiscal_year: cell.fiscal_year,
                            page_number: pg,
                            bbox: cell.source_bbox.clone().unwrap_or_default(),
                            snippet: truncate_chars(&cell.answer_summary, 160),
                        });
                    }
                }
                let summary = format!(
                    "读取 Matrix「{}」（{} 个单元格）",
                    detail.run.title,
                    detail.cells.len()
                );
                return Ok(ToolExecutionOutcome {
                    payload_json: serde_json::to_string(&detail)?,
                    summary,
                    citations,
                    ok: true,
                });
            }
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(8)
                .clamp(1, 20) as usize;
            let code_filter = args
                .get("code")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let mut runs = list_matrix_runs(conn, limit)?;
            if let Some(code) = code_filter {
                runs.retain(|r| r.rows.iter().any(|row| row.company_code == code));
            }
            let summary = format!("找到 {} 条 Matrix 矩阵运行记录", runs.len());
            Ok(ToolExecutionOutcome {
                payload_json: json!({ "runs": runs }).to_string(),
                summary,
                citations,
                ok: true,
            })
        }
        "query_promise_audits" => {
            let code = args.get("code").and_then(|v| v.as_str());
            let status_filter = args
                .get("status")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let Some(comp) = resolve_company_by_code_or_default(conn, code, default_company_id)?
            else {
                let msg = "未找到对应公司的画饼核验台账。".to_string();
                return Ok(ToolExecutionOutcome {
                    payload_json: json!({ "error": msg }).to_string(),
                    summary: msg,
                    citations,
                    ok: false,
                });
            };
            let mut items = list_promise_audits(conn, &comp.id, None, None)?;
            if let Some(st) = status_filter {
                items.retain(|it| it.status == st);
            }
            for it in &items {
                if let Some(bp) = it.base_source_page {
                    citations.push(Citation {
                        label: format!("{}年报 P{}", it.base_fiscal_year, bp),
                        report_id: it.base_report_id.clone(),
                        fiscal_year: it.base_fiscal_year,
                        page_number: bp,
                        bbox: it.base_source_bbox.clone().unwrap_or_else(BBox::default),
                        snippet: truncate_chars(&it.promise_text, 160),
                    });
                }
                if let Some(tp) = it.target_source_page {
                    citations.push(Citation {
                        label: format!("{}年报 P{}", it.target_fiscal_year, tp),
                        report_id: it.target_report_id.clone(),
                        fiscal_year: it.target_fiscal_year,
                        page_number: tp,
                        bbox: it.target_source_bbox.clone().unwrap_or_else(BBox::default),
                        snippet: truncate_chars(&it.actual_result_text, 160),
                    });
                }
            }
            let summary = format!("{}({}) 返回 {} 条画饼核验记录", comp.name, comp.code, items.len());
            Ok(ToolExecutionOutcome {
                payload_json: json!({
                    "company": { "code": comp.code, "name": comp.name },
                    "audits": items
                })
                .to_string(),
                summary,
                citations,
                ok: true,
            })
        }
        _ => unreachable!(),
    }
}
