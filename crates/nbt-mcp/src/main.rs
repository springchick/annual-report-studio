use anyhow::Result;
use nbt_core::db::{get_company_by_code, list_companies, open_database};
use nbt_core::diff::list_promise_audits;
use nbt_core::market::valuation::build_valuation_dashboard;
use nbt_core::matrix::{get_matrix_run_detail, list_matrix_runs};
use nbt_core::metrics::query_metrics;
use nbt_core::rag::embedder::LocalEmbedder;
use nbt_core::rag::fts::{is_financial_report_section_title, SearchScope};
use nbt_core::rag::hybrid::{
    hybrid_search_scoped, list_company_reports, list_report_sections, read_report_page_chunks,
};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;

const MCP_SERVER_INSTRUCTIONS: &str = "\
「年报通 (nianbaotong-mcp)」本地上市公司年报与估值投研知识库使用策略：\n\
1. 摸底目录：分析前先调用 list_companies 与 get_report_outline 确认已入库定期报告及章节页码边界（区分「正文前七节」与「第八节及以后财务报告/附注」）。\n\
2. 叙事与综合研判（默认优先）：分析经营业务、MD&A、公司治理、重要事项（分红承诺/担保/诉讼/合同）、股东变动、债券偿债时，调用 search_annual_reports 并保持默认 scope=\"narrative\"（自动覆盖财务报告之前的前七节正文，避开数百页会计附注噪音）；只需速览业绩摘要与 MD&A 时可用 scope=\"core_chapters\"。\n\
3. 精确数字与多年度对比：核对营收、利润、现金流、分红、重述口径与估值百分位时，优先调用 query_financial_metrics 与 get_valuation_and_dividends 获取本地结构化台账，避免从零散文本手动拼凑数字。\n\
4. 复用已沉淀的矩阵研究与画饼核验：如需查看用户已在「矩阵研究台」跑出的跨年/跨公司结论，调用 query_matrix_runs；如需核查管理层历年经营计划与次年兑现情况，调用 query_promise_audits。\n\
5. 钻取报表附注明细：仅在需要核查应收账龄、存货跌价、商誉减值参数、在建工程、前五大客户金额、会计政策变更等底层数据时，主动切换 scope=\"financial_report\" 或 scope=\"all\" 检索，并配合 read_report_page 逐页核对原表。\n\
6. 引用规范：输出结论时务必附带 [YYYY年报 Pxx] 页码溯源标记。";

fn default_db_path() -> PathBuf {
    if let Ok(p) = std::env::var("NBT_DB_PATH") {
        return PathBuf::from(p);
    }
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(local_app_data)
            .join("com.nianbaotong.desktop")
            .join("app.sqlite");
    }
    PathBuf::from("data/app.sqlite")
}

fn parse_db_arg() -> PathBuf {
    let args: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--db" {
            if let Some(val) = args.get(i + 1) {
                return PathBuf::from(val);
            }
        }
        i += 1;
    }
    default_db_path()
}

fn tools_schema() -> Value {
    json!({
        "tools": [
            {
                "name": "list_companies",
                "description": "列出本地「年报通」数据库中自选股与已缓存公司，含最新价格、PE-TTM、PB-MRQ 与已入库定期报告数量。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "watchlist_only": { "type": "boolean", "description": "是否仅返回自选股，默认 false" }
                    }
                }
            },
            {
                "name": "get_report_outline",
                "description": "查看指定公司已入库定期报告列表及每份报告自动识别的章节目录与页码区间，并标注每个章节属于「narrative（前七节叙事正文）」还是「financial_report（第八节及以后财务报告/附注）」。建议深度分析前先调用。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "code": { "type": "string", "description": "股票代码，如 600900（与 report_id 二选一）" },
                        "report_id": { "type": "string", "description": "可选：指定单份报告 ID" }
                    }
                }
            },
            {
                "name": "get_valuation_and_dividends",
                "description": "获取指定股票的 PE-TTM/PB-MRQ 历史百分位、5档估值灯、静态股息率与 TTM 股息率及分子分母公式明细。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "code": { "type": "string", "description": "股票代码，如 600519" },
                        "window": { "type": "string", "enum": ["3y", "5y", "10y", "all"], "default": "5y" }
                    },
                    "required": ["code"]
                }
            },
            {
                "name": "search_annual_reports",
                "description": "在本地已入库年报/半年报/季报中执行混合检索（jieba-rs FTS5 BM25 + 离线 ONNX 向量 RRF），返回带页码与归一化 bbox 的原文切片。默认 scope=\"narrative\"（覆盖财务报告之前的前七节正文：指标/MD&A/治理/重要事项/股东/债券）；查报表附注明细时请传 scope=\"financial_report\" 或 \"all\"。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "检索关键词或自然语言问题" },
                        "code": { "type": "string", "description": "可选：限定股票代码" },
                        "report_id": { "type": "string", "description": "可选：限定单份报告 ID" },
                        "scope": {
                            "type": "string",
                            "enum": ["narrative", "core_chapters", "financial_report", "all"],
                            "default": "narrative",
                            "description": "检索范围：narrative=财务报告之前的前七节正文(默认推荐)；core_chapters=仅二三章极速；financial_report=仅第八节及以后财务报告与附注；all=全本"
                        },
                        "core_chapters_only": { "type": "boolean", "description": "兼容旧参数：若未传 scope 且为 true 则等价于 scope=core_chapters" },
                        "top_k": { "type": "integer", "default": 8 }
                    },
                    "required": ["query"]
                }
            },
            {
                "name": "query_financial_metrics",
                "description": "查询指定公司多年度结构化财务指标台账，支持切换最新重述口径与当年初报口径，并返回勾稽状态与人工核验标记。做财务数据对比时应优先调用此工具。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "code": { "type": "string", "description": "股票代码" },
                        "restated": { "type": "boolean", "default": true }
                    },
                    "required": ["code"]
                }
            },
            {
                "name": "read_report_page",
                "description": "按 report_id 和页码读取指定年报某一页的全部解析文本块与坐标，适合精读完整财务报表页或关键附注上下文。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "report_id": { "type": "string" },
                        "page_number": { "type": "integer" }
                    },
                    "required": ["report_id", "page_number"]
                }
            },
            {
                "name": "query_matrix_runs",
                "description": "只读查询本地「矩阵研究台 (Matrix)」的历史运行列表或指定 run_id 的全部单元格结论与页码溯源明细。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "run_id": { "type": "string", "description": "可选：指定某次 Matrix 运行 ID；若传入则返回完整行列与单元格结论，省略则返回最近运行列表" },
                        "code": { "type": "string", "description": "可选：按股票代码过滤运行列表（如 600900）" },
                        "limit": { "type": "integer", "default": 10, "description": "返回列表上限（1-50），默认 10" }
                    }
                }
            },
            {
                "name": "query_promise_audits",
                "description": "只读查询指定公司在「对比核验」中沉淀的管理层「画饼核验」对账台账（前一年经营计划 vs 次年实际兑现），返回各兑现状态统计及双年页码溯源。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "code": { "type": "string", "description": "股票代码，如 600900" },
                        "status": {
                            "type": "string",
                            "enum": ["fulfilled", "partial", "unfulfilled", "scope_changed"],
                            "description": "可选：按兑现状态过滤（fulfilled=已兑现, partial=部分兑现, unfulfilled=未兑现, scope_changed=口径变更）"
                        },
                        "base_fiscal_year": { "type": "integer", "description": "可选：按前一年承诺财年过滤" },
                        "target_fiscal_year": { "type": "integer", "description": "可选：按次年兑现财年过滤" }
                    },
                    "required": ["code"]
                }
            }
        ]
    })
}

fn handle_tool_call(
    db_path: &PathBuf,
    embedder: Option<&LocalEmbedder>,
    name: &str,
    args: &Value,
) -> Result<Value> {
    let conn = open_database(db_path)?;
    match name {
        "list_companies" => {
            let wl_only = args
                .get("watchlist_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let comps = list_companies(&conn, wl_only)?;
            let mut items = Vec::new();
            for c in comps {
                let reports = list_company_reports(&conn, &c.id)?;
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
            Ok(json!({ "companies": items }))
        }
        "get_report_outline" => {
            let code = args.get("code").and_then(|v| v.as_str());
            let report_id = args.get("report_id").and_then(|v| v.as_str());
            let mut target_reports = Vec::new();

            if let Some(rid) = report_id.filter(|s| !s.trim().is_empty()) {
                if let Some(rec) = nbt_core::rag::hybrid::get_report_record(&conn, rid)? {
                    target_reports.push(rec);
                }
            } else if let Some(c) = code.filter(|s| !s.trim().is_empty()) {
                if let Some(comp) = get_company_by_code(&conn, c)? {
                    target_reports = list_company_reports(&conn, &comp.id)?;
                } else {
                    return Ok(json!({ "error": format!("未在本地库找到股票: {}", c) }));
                }
            } else {
                return Ok(json!({ "error": "请提供 code 或 report_id 参数" }));
            }

            let mut out = Vec::new();
            for rec in target_reports {
                let secs = list_report_sections(&conn, &rec.id)?;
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
                    "parse_status": rec.parse_status,
                    "financial_report_start_page": fin_start,
                    "sections": sec_items,
                }));
            }
            Ok(json!({ "reports": out }))
        }
        "get_valuation_and_dividends" => {
            let code = args
                .get("code")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let window = args.get("window").and_then(|v| v.as_str()).unwrap_or("5y");
            let Some(comp) = get_company_by_code(&conn, code)? else {
                return Ok(json!({ "error": format!("未在本地库找到股票: {}", code) }));
            };
            let dash = build_valuation_dashboard(&conn, &comp.id, window, "month", true, None)?;
            Ok(serde_json::to_value(dash)?)
        }
        "search_annual_reports" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let code = args.get("code").and_then(|v| v.as_str());
            let report_id = args.get("report_id").and_then(|v| v.as_str());
            let scope_arg = args.get("scope").and_then(|v| v.as_str());
            let legacy_core = args.get("core_chapters_only").and_then(|v| v.as_bool());
            let scope = if scope_arg.is_some() {
                SearchScope::from_str_opt(scope_arg, false)
            } else if let Some(c) = legacy_core {
                if c {
                    SearchScope::CoreChapters
                } else {
                    SearchScope::All
                }
            } else {
                SearchScope::Narrative
            };
            let top_k = args
                .get("top_k")
                .and_then(|v| v.as_u64())
                .unwrap_or(8)
                .clamp(1, 20) as usize;
            let company_id = if let Some(c) = code {
                get_company_by_code(&conn, c)?.map(|comp| comp.id)
            } else {
                None
            };
            let hits = hybrid_search_scoped(
                &conn,
                embedder,
                query,
                company_id.as_deref(),
                report_id,
                scope,
                top_k,
            )?;
            Ok(json!({
                "mode": if embedder.is_some() { "hybrid_fts5_onnx_rrf" } else { "fts5_only" },
                "scope": scope.as_str(),
                "hits": hits
            }))
        }
        "query_financial_metrics" => {
            let code = args.get("code").and_then(|v| v.as_str()).unwrap_or("");
            let restated = args.get("restated").and_then(|v| v.as_bool()).unwrap_or(true);
            let Some(comp) = get_company_by_code(&conn, code)? else {
                return Ok(json!({ "error": format!("未找到股票: {}", code) }));
            };
            let metrics = query_metrics(&conn, &comp.id, restated)?;
            Ok(json!({
                "company": { "id": comp.id, "code": comp.code, "name": comp.name },
                "restated": restated,
                "metrics": metrics
            }))
        }
        "read_report_page" => {
            let report_id = args.get("report_id").and_then(|v| v.as_str()).unwrap_or("");
            let page_number = args.get("page_number").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
            let chunks = read_report_page_chunks(&conn, report_id, page_number)?;
            Ok(json!({ "report_id": report_id, "page_number": page_number, "chunks": chunks }))
        }
        "query_matrix_runs" => {
            let run_id = args.get("run_id").and_then(|v| v.as_str()).map(|s| s.trim()).filter(|s| !s.is_empty());
            if let Some(rid) = run_id {
                let Some(detail) = get_matrix_run_detail(&conn, rid)? else {
                    return Ok(json!({ "error": format!("未找到 Matrix 运行记录: {}", rid) }));
                };
                return Ok(serde_json::to_value(detail)?);
            }
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(10)
                .clamp(1, 50) as usize;
            let code_filter = args.get("code").and_then(|v| v.as_str()).map(|s| s.trim()).filter(|s| !s.is_empty());
            let mut runs = list_matrix_runs(&conn, limit)?;
            if let Some(code) = code_filter {
                runs.retain(|r| r.rows.iter().any(|row| row.company_code == code));
            }
            Ok(json!({ "runs": runs }))
        }
        "query_promise_audits" => {
            let code = args.get("code").and_then(|v| v.as_str()).unwrap_or("").trim();
            if code.is_empty() {
                return Ok(json!({ "error": "请提供股票代码 code" }));
            }
            let Some(comp) = get_company_by_code(&conn, code)? else {
                return Ok(json!({ "error": format!("未在本地库找到股票: {}", code) }));
            };
            let status_filter = args.get("status").and_then(|v| v.as_str()).map(|s| s.trim()).filter(|s| !s.is_empty());
            let base_year_filter = args.get("base_fiscal_year").and_then(|v| v.as_i64()).map(|y| y as i32);
            let target_year_filter = args.get("target_fiscal_year").and_then(|v| v.as_i64()).map(|y| y as i32);

            let mut items = list_promise_audits(&conn, &comp.id, None, None)?;
            if let Some(st) = status_filter {
                items.retain(|it| it.status == st);
            }
            if let Some(by) = base_year_filter {
                items.retain(|it| it.base_fiscal_year == by);
            }
            if let Some(ty) = target_year_filter {
                items.retain(|it| it.target_fiscal_year == ty);
            }

            let mut fulfilled = 0usize;
            let mut partial = 0usize;
            let mut unfulfilled = 0usize;
            let mut scope_changed = 0usize;
            for it in &items {
                match it.status.as_str() {
                    "fulfilled" => fulfilled += 1,
                    "partial" => partial += 1,
                    "unfulfilled" => unfulfilled += 1,
                    "scope_changed" => scope_changed += 1,
                    _ => {}
                }
            }

            Ok(json!({
                "company": { "id": comp.id, "code": comp.code, "name": comp.name },
                "summary": {
                    "total": items.len(),
                    "fulfilled": fulfilled,
                    "partial": partial,
                    "unfulfilled": unfulfilled,
                    "scope_changed": scope_changed
                },
                "audits": items
            }))
        }
        _ => Ok(json!({ "error": format!("未知工具: {}", name) })),
    }
}

fn handle_jsonrpc(
    db_path: &PathBuf,
    embedder: Option<&LocalEmbedder>,
    req: &Value,
) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(json!({}));

    if method.starts_with("notifications/") || id.is_none() {
        return None;
    }
    let id_val = id.unwrap();

    let result = match method {
        "initialize" => json!({
            "protocolVersion": "2024-11-05",
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": {
                "name": "nianbaotong-mcp",
                "version": env!("CARGO_PKG_VERSION")
            },
            "instructions": MCP_SERVER_INSTRUCTIONS
        }),
        "ping" => json!({}),
        "tools/list" => tools_schema(),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            match handle_tool_call(db_path, embedder, name, &args) {
                Ok(payload) => json!({
                    "content": [{
                        "type": "text",
                        "text": serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
                    }],
                    "isError": false
                }),
                Err(err) => json!({
                    "content": [{
                        "type": "text",
                        "text": format!("工具执行错误: {}", err)
                    }],
                    "isError": true
                }),
            }
        }
        _ => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id_val,
                "error": { "code": -32601, "message": format!("Method not found: {}", method) }
            }));
        }
    };

    Some(json!({
        "jsonrpc": "2.0",
        "id": id_val,
        "result": result
    }))
}

fn main() -> Result<()> {
    let db_path = parse_db_arg();
    let _ = open_database(&db_path);
    let embedder = LocalEmbedder::load_default().ok().map(Arc::new);

    let stdin = io::stdin();
    let mut stdout = io::stdout();

    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else { break };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if let Some(resp) = handle_jsonrpc(&db_path, embedder.as_deref(), &req) {
            let out = serde_json::to_string(&resp)?;
            writeln!(stdout, "{}", out)?;
            stdout.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nbt_core::db::upsert_company;
    use nbt_core::models::Company;

    #[test]
    fn mcp_exposes_phase2_matrix_and_promise_audit_tools() {
        let schema = tools_schema();
        let names: Vec<&str> = schema["tools"]
            .as_array()
            .expect("tools array")
            .iter()
            .filter_map(|t| t.get("name").and_then(|n| n.as_str()))
            .collect();
        assert!(names.contains(&"query_matrix_runs"));
        assert!(names.contains(&"query_promise_audits"));

        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp = std::env::temp_dir().join(format!(
            "nbt_mcp_phase2_test_{}_{}.sqlite",
            std::process::id(),
            ts
        ));
        let conn = open_database(&tmp).expect("open temp db");
        let now = "2026-12-30T00:00:00Z".to_string();
        upsert_company(
            &conn,
            &Company {
                id: "CN:600900".to_string(),
                market: "CN_SH".to_string(),
                code: "600900".to_string(),
                name: "长江电力".to_string(),
                pinyin: "cjdl".to_string(),
                org_id: None,
                industry: None,
                currency: "CNY".to_string(),
                accounting_standard: "CAS".to_string(),
                in_watchlist: true,
                latest_price: None,
                latest_pe_ttm: None,
                latest_pb_mrq: None,
                total_market_cap: None,
                updated_at: now.clone(),
            },
        )
        .expect("upsert company");
        conn.execute(
            "INSERT INTO promise_audits (
                id, company_id, base_report_id, target_report_id, base_fiscal_year, target_fiscal_year,
                category, promise_title, promise_text, target_metric_hint, actual_result_text,
                metric_snapshot_json, status, verdict_reason, base_source_page, base_source_bbox_json,
                base_source_snippet, target_source_page, target_source_bbox_json, target_source_snippet,
                provider_used, created_at, updated_at
            ) VALUES (
                'pa-1', 'CN:600900', 'r2024', 'r2025', 2024, 2025,
                'dividend', '现金分红承诺', '承诺分红比例不低于70%', 'dividend_payout_ratio', '实际分红比例72.5%',
                '[]', 'fulfilled', '实际超额兑现分红承诺', 32, NULL, '承诺原文', 28, NULL, '次年原文',
                'mock', ?1, ?1
            )",
            rusqlite::params![now],
        )
        .expect("insert promise audit");
        drop(conn);

        let res_matrix = handle_tool_call(&tmp, None, "query_matrix_runs", &json!({ "limit": 5 }))
            .expect("query_matrix_runs");
        assert!(res_matrix["runs"].is_array());

        let res_audits = handle_tool_call(
            &tmp,
            None,
            "query_promise_audits",
            &json!({ "code": "600900" }),
        )
        .expect("query_promise_audits");
        assert_eq!(res_audits["summary"]["total"], 1);
        assert_eq!(res_audits["summary"]["fulfilled"], 1);
        assert_eq!(res_audits["audits"][0]["promise_title"], "现金分红承诺");

        let _ = std::fs::remove_file(&tmp);
    }
}
