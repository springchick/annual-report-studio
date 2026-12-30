pub mod usage;

use crate::models::{
    AppSettings, Citation, FinancialMetric, LlmConnectivityResult, QaResult, ResolvedEndpoint,
    SearchHit,
};
use anyhow::{anyhow, Context, Result};
use base64::Engine;
use chrono::Utc;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Default)]
struct BreakerInner {
    consecutive_failures: u32,
    open_until: Option<Instant>,
}

/// Thread-safe circuit breaker guarding paid API endpoints against repeated 429/5xx loops.
pub struct CircuitBreaker {
    failure_threshold: u32,
    cooldown: Duration,
    inner: Mutex<BreakerInner>,
}

impl CircuitBreaker {
    pub fn new(failure_threshold: u32, cooldown: Duration) -> Self {
        Self {
            failure_threshold: failure_threshold.max(1),
            cooldown,
            inner: Mutex::new(BreakerInner::default()),
        }
    }

    pub fn is_open(&self) -> bool {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(until) = guard.open_until {
            return Instant::now() < until;
        }
        false
    }

    pub fn record_success(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        *guard = BreakerInner::default();
    }

    pub fn record_failure(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.consecutive_failures += 1;
        if guard.consecutive_failures >= self.failure_threshold {
            guard.open_until = Some(Instant::now() + self.cooldown);
            guard.consecutive_failures = 0;
        }
    }

    pub fn reset(&self) {
        self.record_success();
    }
}

pub fn global_breaker() -> &'static CircuitBreaker {
    static GLOBAL: OnceLock<CircuitBreaker> = OnceLock::new();
    GLOBAL.get_or_init(|| CircuitBreaker::new(3, Duration::from_secs(60)))
}

#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub max_attempts: usize,
    pub initial_backoff_ms: u64,
    pub max_backoff_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 4,
            initial_backoff_ms: 1500,
            max_backoff_ms: 12000,
        }
    }
}

impl RetryPolicy {
    fn backoff_for_attempt(&self, attempt_zero_based: usize, retry_after_ms: Option<u64>) -> Duration {
        let shift = (attempt_zero_based as u32).min(10);
        let exp = self.initial_backoff_ms.saturating_mul(1u64 << shift);
        let clamped = exp.min(self.max_backoff_ms);
        let effective = retry_after_ms
            .map(|ra| ra.max(clamped).min(self.max_backoff_ms.saturating_mul(2)))
            .unwrap_or(clamped);
        Duration::from_millis(effective)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct L2MetricItem {
    pub metric_key: String,
    pub metric_label: String,
    pub fiscal_year: i32,
    #[serde(default)]
    pub report_year: Option<i32>,
    #[serde(default)]
    pub value_num: Option<f64>,
    #[serde(default)]
    pub value_text: Option<String>,
    #[serde(default)]
    pub unit_scale: Option<String>,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub accounting_standard: Option<String>,
    #[serde(default)]
    pub source_page: Option<i32>,
    #[serde(default)]
    pub source_quote: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct L2ExtractionPayload {
    #[serde(default)]
    pub accounting_standard: Option<String>,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub default_unit_scale: Option<String>,
    #[serde(default)]
    pub metrics: Vec<L2MetricItem>,
}

/// Extract JSON object from raw LLM response (handles optional ```json ... ``` fences).
pub fn parse_l2_json_response(raw: &str) -> Result<L2ExtractionPayload> {
    let trimmed = raw.trim();
    let unfenced = if trimmed.starts_with("```") {
        let without_open = trimmed
            .trim_start_matches("```json")
            .trim_start_matches("```JSON")
            .trim_start_matches("```")
            .trim();
        without_open
            .strip_suffix("```")
            .unwrap_or(without_open)
            .trim()
    } else {
        trimmed
    };

    if let Ok(payload) = serde_json::from_str::<L2ExtractionPayload>(unfenced) {
        return Ok(payload);
    }

    // Fallback: locate the outermost JSON object `{ ... }`
    let start = unfenced
        .find('{')
        .ok_or_else(|| anyhow!("LLM 返回内容不包含有效 JSON 对象"))?;
    let end = unfenced
        .rfind('}')
        .ok_or_else(|| anyhow!("LLM 返回 JSON 对象不完整"))?;
    if end <= start {
        return Err(anyhow!("LLM 返回 JSON 边界异常"));
    }
    let slice = &unfenced[start..=end];
    serde_json::from_str::<L2ExtractionPayload>(slice)
        .with_context(|| "解析 L2/L3 抽取 JSON 失败".to_string())
}

fn parse_retry_after_ms(resp: &reqwest::Response) -> Option<u64> {
    resp.headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(|secs| secs.saturating_mul(1000))
}

fn resolve_openai_base_url(endpoint: &ResolvedEndpoint) -> String {
    if !endpoint.base_url.trim().is_empty() {
        endpoint.base_url.trim().trim_end_matches('/').to_string()
    } else if endpoint.provider == "deepseek" {
        "https://api.deepseek.com/v1".to_string()
    } else {
        "https://api.openai.com/v1".to_string()
    }
}

fn resolve_gemini_base_url(endpoint: &ResolvedEndpoint) -> String {
    let trimmed = endpoint.base_url.trim().trim_end_matches('/');
    if !trimmed.is_empty() && !trimmed.contains("api.deepseek.com") {
        trimmed.to_string()
    } else {
        "https://generativelanguage.googleapis.com/v1beta".to_string()
    }
}

async fn post_with_retry_json(
    client: &Client,
    url: &str,
    bearer_auth: Option<&str>,
    body: &Value,
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
    provider_label: &str,
) -> Result<Value> {
    if breaker.is_open() {
        return Err(anyhow!(
            "{} 熔断保护已触发（连续限流/错误），请稍后再试",
            provider_label
        ));
    }

    let max_attempts = retry.max_attempts.max(1);
    for attempt in 0..max_attempts {
        if breaker.is_open() {
            return Err(anyhow!(
                "{} 熔断保护已触发（连续限流/错误），已停止重试",
                provider_label
            ));
        }

        let mut req = client.post(url).json(body);
        if let Some(key) = bearer_auth {
            req = req.bearer_auth(key);
        }
        let resp = req
            .send()
            .await
            .with_context(|| format!("调用 {} 失败", provider_label))?;

        let status = resp.status();
        if status.as_u16() == 429 || status.is_server_error() {
            let retry_after = parse_retry_after_ms(&resp);
            breaker.record_failure();
            if attempt + 1 < max_attempts && !breaker.is_open() {
                let wait = retry.backoff_for_attempt(attempt, retry_after);
                tokio::time::sleep(wait).await;
                continue;
            }
            return Err(anyhow!(
                "{} 限流或服务异常 ({})，已执行指数退避与熔断保护",
                provider_label,
                status
            ));
        }
        if !status.is_success() {
            let txt = resp.text().await.unwrap_or_default();
            return Err(anyhow!("{} 返回错误 {}: {}", provider_label, status, txt));
        }

        let parsed: Value = resp.json().await.context("解析 API 响应 JSON 失败")?;
        breaker.record_success();
        return Ok(parsed);
    }

    Err(anyhow!("{} 请求重试耗尽", provider_label))
}

async fn call_openai_compatible_text(
    client: &Client,
    endpoint: &ResolvedEndpoint,
    user_content: Value,
    system_prompt: &str,
    json_mode: bool,
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
) -> Result<String> {
    let url = format!("{}/chat/completions", resolve_openai_base_url(endpoint));
    let mut body = json!({
        "model": endpoint.model,
        "temperature": if json_mode { 0.0 } else { 0.2 },
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_content }
        ]
    });
    if json_mode {
        body["response_format"] = json!({ "type": "json_object" });
    }

    let label = if endpoint.provider == "deepseek" {
        "DeepSeek API"
    } else {
        "OpenAI 兼容 API"
    };
    let json = post_with_retry_json(
        client,
        &url,
        Some(&endpoint.api_key),
        &body,
        retry,
        breaker,
        label,
    )
    .await?;

    let stats = parse_llm_usage(&json);
    usage::record_usage_auto(&endpoint.provider, &endpoint.model, &stats);

    let content = json
        .pointer("/choices/0/message/content")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("API 响应缺少 choices[0].message.content"))?;
    Ok(content.to_string())
}

async fn call_gemini_text(
    client: &Client,
    endpoint: &ResolvedEndpoint,
    user_parts: Vec<Value>,
    system_prompt: &str,
    json_mode: bool,
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
) -> Result<String> {
    let base = resolve_gemini_base_url(endpoint);
    let url = format!(
        "{}/models/{}:generateContent?key={}",
        base,
        endpoint.model.trim(),
        endpoint.api_key.trim()
    );
    let mut gen_cfg = json!({
        "temperature": if json_mode { 0.0 } else { 0.2 }
    });
    if json_mode {
        gen_cfg["responseMimeType"] = json!("application/json");
    }
    let body = json!({
        "systemInstruction": { "parts": [{ "text": system_prompt }] },
        "contents": [{ "role": "user", "parts": user_parts }],
        "generationConfig": gen_cfg
    });

    let json =
        post_with_retry_json(client, &url, None, &body, retry, breaker, "Gemini API").await?;
    let stats = parse_llm_usage(&json);
    usage::record_usage_auto(&endpoint.provider, &endpoint.model, &stats);
    let text = json
        .pointer("/candidates/0/content/parts/0/text")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("Gemini 响应为空"))?;
    Ok(text.to_string())
}

/// Structured L2 JSON extraction using the user-configured paid API endpoint.
pub async fn call_llm_json_extraction(
    endpoint: &ResolvedEndpoint,
    system_prompt: &str,
    user_prompt: &str,
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
) -> Result<L2ExtractionPayload> {
    let client = Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .unwrap_or_else(|_| Client::new());

    let raw = match endpoint.provider.as_str() {
        "gemini_api_key" => {
            call_gemini_text(
                &client,
                endpoint,
                vec![json!({ "text": user_prompt })],
                system_prompt,
                true,
                retry,
                breaker,
            )
            .await?
        }
        _ => {
            call_openai_compatible_text(
                &client,
                endpoint,
                json!(user_prompt),
                system_prompt,
                true,
                retry,
                breaker,
            )
            .await?
        }
    };

    parse_l2_json_response(&raw)
}

/// L3 single-page multimodal Vision fallback extraction taking rendered PNG bytes.
pub async fn call_vision_page_extraction(
    endpoint: &ResolvedEndpoint,
    png_bytes: &[u8],
    system_prompt: &str,
    user_prompt: &str,
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
) -> Result<L2ExtractionPayload> {
    let b64 = base64::engine::general_purpose::STANDARD.encode(png_bytes);
    let client = Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .unwrap_or_else(|_| Client::new());

    let raw = match endpoint.provider.as_str() {
        "gemini_api_key" => {
            let parts = vec![
                json!({ "text": user_prompt }),
                json!({
                    "inlineData": {
                        "mimeType": "image/png",
                        "data": b64
                    }
                }),
            ];
            call_gemini_text(&client, endpoint, parts, system_prompt, true, retry, breaker).await?
        }
        _ => {
            let content = json!([
                { "type": "text", "text": user_prompt },
                {
                    "type": "image_url",
                    "image_url": {
                        "url": format!("data:image/png;base64,{}", b64)
                    }
                }
            ]);
            call_openai_compatible_text(
                &client,
                endpoint,
                content,
                system_prompt,
                true,
                retry,
                breaker,
            )
            .await?
        }
    };

    parse_l2_json_response(&raw)
}

fn build_context_and_citations(hits: &[SearchHit]) -> (String, Vec<Citation>) {
    let mut ctx = String::new();
    let mut citations = Vec::new();
    for (idx, h) in hits.iter().enumerate() {
        let label = format!("{}年报 P{}", h.fiscal_year, h.page_number);
        let section = h.section_title.as_deref().unwrap_or("正文");
        ctx.push_str(&format!(
            "\n---\n[引用{}] [{}] ({}) 类型:{}\n{}\n",
            idx + 1,
            label,
            section,
            h.chunk_type,
            h.content
        ));
        citations.push(Citation {
            label,
            report_id: h.report_id.clone(),
            fiscal_year: h.fiscal_year,
            page_number: h.page_number,
            bbox: h.bbox.clone(),
            snippet: h.content.chars().take(160).collect(),
        });
    }
    (ctx, citations)
}

fn local_offline_synthesis(question: &str, hits: &[SearchHit], reason: Option<&str>) -> String {
    let mut md = String::new();
    if let Some(r) = reason {
        md.push_str(&format!("> **离线/检索直出模式**：{}\n\n", r));
    } else {
        md.push_str("> **离线/检索直出模式**：当前未配置付费 API Key，以下为本地混合检索命中的高相关原文证据（可在「设置与 MCP」填入 DeepSeek / Gemini API Key 开启深度归纳）。\n\n");
    }
    md.push_str(&format!("### 问题：{}\n\n", question));
    if hits.is_empty() {
        md.push_str("未检索到匹配的年报切片。请先下载并索引至少一份年报 PDF。\n");
        return md;
    }
    md.push_str("### 命中年报原文证据\n\n");
    for (i, h) in hits.iter().enumerate() {
        let sec = h.section_title.as_deref().unwrap_or("未识别章节");
        let snippet: String = h.content.chars().take(360).collect();
        md.push_str(&format!(
            "{}. **[{}年报 P{}]** · *{}* （RRF 分数 `{:.4}`）\n   > {}\n\n",
            i + 1,
            h.fiscal_year,
            h.page_number,
            sec,
            h.score,
            snippet.replace('\n', " ")
        ));
    }
    md
}

/// Resolve the effective RAG search query for a playbook.
/// Ensures clicking a playbook NEVER accidentally searches using the playbook title
/// (e.g. `"前三章年报全景点评"`) as a literal retrieval query.
pub fn resolve_playbook_search_query(
    question: &str,
    playbook_slug: Option<&str>,
    playbook_name: Option<&str>,
) -> String {
    let q = question.trim();
    let is_title_echo = playbook_name
        .map(|n| n.trim() == q)
        .unwrap_or(false)
        || matches!(
            q,
            "前三章年报全景点评"
                | "三表联动与现金流排雷"
                | "分红与自由现金流覆盖评估"
                | "附注异动与暗雷扫描"
        );

    if playbook_slug.is_some() && (q.is_empty() || is_title_echo) {
        return match playbook_slug {
            Some("first_three_chapters") => {
                "营业收入 归母净利润 扣非净利润 毛利率 净息差 管理层讨论与分析 风险".to_string()
            }
            Some("three_statements_cashflow") => {
                "经营活动产生的现金流量净额 应收账款 存货 资产负债 有息负债 资本开支".to_string()
            }
            Some("dividend_fcf_coverage") => {
                "现金分红 股利支付率 自由现金流 资本开支 回购 利润分配".to_string()
            }
            Some("footnotes_red_flags") => {
                "商誉 减值 前五大客户 关联交易 对外担保 未决诉讼 会计政策变更".to_string()
            }
            _ => "核心财务指标 营业收入 净利润 现金流".to_string(),
        };
    }

    if q.is_empty() {
        "核心财务指标 营业收入 净利润".to_string()
    } else {
        q.to_string()
    }
}

/// Format structured SQLite `financial_metrics` (already restated/sorted) into a compact Markdown table
/// for injection into the LLM prompt so answers cross-verify verified numbers alongside prose.
pub fn format_metrics_context_summary(metrics: &[FinancialMetric]) -> Option<String> {
    if metrics.is_empty() {
        return None;
    }
    let mut md = String::from(
        "| 指标名称 | 财年 | 报告年 | 数值 | 单位 | 核验状态 | 页码 |\n| --- | :---: | :---: | ---: | :---: | :---: | :---: |\n",
    );
    let mut rows_added = 0usize;
    for m in metrics.iter().take(48) {
        let val_str = match m.value_num {
            Some(v) => format!("{:.2}", v),
            None => m.value_text.clone().unwrap_or_else(|| "--".to_string()),
        };
        let status_zh = if m.human_verified {
            "已人工锁定"
        } else if m.check_status.contains("warning") {
            "待复核"
        } else {
            "自动通过"
        };
        let page_str = m
            .source_page
            .map(|p| format!("P{}", p))
            .unwrap_or_else(|| "--".to_string());
        md.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} |\n",
            m.metric_label, m.fiscal_year, m.report_year, val_str, m.unit_scale, status_zh, page_str
        ));
        rows_added += 1;
    }
    if rows_added == 0 {
        None
    } else {
        Some(md)
    }
}

pub async fn test_llm_connectivity(settings: &AppSettings) -> Result<LlmConnectivityResult> {
    let key_source = if settings.dev_env_fallback_active {
        "开发态 .env.local / DEEPSEEK_API_KEY".to_string()
    } else {
        "本地设置 API Key".to_string()
    };
    let endpoint = settings
        .resolve_extraction_endpoint()
        .ok_or_else(|| anyhow!("请先选择提供商并填入有效 API Key（或配置开发态 DEEPSEEK_API_KEY）。"))?;

    let use_model = if !settings.llm_model.trim().is_empty()
        && !settings.llm_model.trim().eq_ignore_ascii_case("deepseek-chat")
    {
        settings.llm_model.trim().to_string()
    } else {
        endpoint.model.clone()
    };
    let ep = ResolvedEndpoint {
        provider: endpoint.provider.clone(),
        api_key: endpoint.api_key.clone(),
        base_url: endpoint.base_url.clone(),
        model: use_model.clone(),
    };

    let client = Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap_or_else(|_| Client::new());

    let start = Instant::now();
    let reply = match ep.provider.as_str() {
        "gemini_api_key" => {
            let base = resolve_gemini_base_url(&ep);
            let url = format!(
                "{}/models/{}:generateContent?key={}",
                base,
                ep.model.trim(),
                ep.api_key.trim()
            );
            let body = json!({
                "contents": [{ "role": "user", "parts": [{ "text": "请仅回复：OK" }] }],
                "generationConfig": { "temperature": 0.0, "maxOutputTokens": 12 }
            });
            let json = post_with_retry_json(
                &client,
                &url,
                None,
                &body,
                RetryPolicy { max_attempts: 1, initial_backoff_ms: 500, max_backoff_ms: 500 },
                global_breaker(),
                "Gemini API",
            )
            .await?;
            json.pointer("/candidates/0/content/parts/0/text")
                .and_then(|v| v.as_str())
                .unwrap_or("OK")
                .to_string()
        }
        _ => {
            let url = format!("{}/chat/completions", resolve_openai_base_url(&ep));
            let body = json!({
                "model": ep.model,
                "temperature": 0.0,
                "max_tokens": 12,
                "messages": [{ "role": "user", "content": "请仅回复：OK" }]
            });
            let label = if ep.provider == "deepseek" {
                "DeepSeek API"
            } else {
                "OpenAI 兼容 API"
            };
            let json = post_with_retry_json(
                &client,
                &url,
                Some(&ep.api_key),
                &body,
                RetryPolicy { max_attempts: 1, initial_backoff_ms: 500, max_backoff_ms: 500 },
                global_breaker(),
                label,
            )
            .await?;
            json.pointer("/choices/0/message/content")
                .and_then(|v| v.as_str())
                .unwrap_or("OK")
                .to_string()
        }
    };
    let elapsed_ms = start.elapsed().as_millis() as u64;
    Ok(LlmConnectivityResult {
        ok: true,
        provider: ep.provider,
        model: ep.model,
        elapsed_ms,
        reply_preview: reply.trim().chars().take(48).collect(),
        key_source,
    })
}

pub async fn run_qa_with_citations(
    settings: &AppSettings,
    mode: &str,
    question: &str,
    playbook_prompt: Option<&str>,
    hits: Vec<SearchHit>,
) -> QaResult {
    run_qa_with_citations_and_metrics(settings, mode, question, playbook_prompt, hits, None).await
}

pub async fn run_qa_with_citations_and_metrics(
    settings: &AppSettings,
    mode: &str,
    question: &str,
    playbook_prompt: Option<&str>,
    hits: Vec<SearchHit>,
    structured_metrics_md: Option<&str>,
) -> QaResult {
    let (ctx, citations) = build_context_and_citations(&hits);
    let now = Utc::now().to_rfc3339();
    let id = format!("qa-{}", uuid::Uuid::new_v4());

    let use_api = settings.llm_provider != "none" && !settings.llm_api_key.trim().is_empty();
    if !use_api {
        let mut answer_md = local_offline_synthesis(question, &hits, None);
        if let Some(met_md) = structured_metrics_md {
            answer_md.push_str("\n### 已入库结构化财务指标参考\n\n");
            answer_md.push_str(met_md);
            answer_md.push('\n');
        }
        return QaResult {
            id,
            mode: mode.to_string(),
            provider_used: "offline_rag".to_string(),
            answer_md,
            citations,
            hits,
            created_at: now,
        };
    }

    let breaker = global_breaker();
    if breaker.is_open() {
        let mut answer_md = local_offline_synthesis(
            question,
            &hits,
            Some("API 熔断保护已触发（连续限流/错误），60秒内自动降级为本地原文直出。"),
        );
        if let Some(met_md) = structured_metrics_md {
            answer_md.push_str("\n### 已入库结构化财务指标参考\n\n");
            answer_md.push_str(met_md);
            answer_md.push('\n');
        }
        return QaResult {
            id,
            mode: mode.to_string(),
            provider_used: "circuit_breaker_fallback".to_string(),
            answer_md,
            citations,
            hits,
            created_at: now,
        };
    }

    let system_prompt = playbook_prompt.unwrap_or(
        "你是严谨的上市企业年报投研分析师。请仅依据提供的年报原文证据与结构化指标作答，每个关键事实和数字后标注引用角标 [YYYY年报 Pxx]，严禁编造数据。",
    );
    let metrics_block = structured_metrics_md
        .map(|m| {
            format!(
                "\n\n### 本地 SQLite 已抽取/复核的结构化财务指标（优先采纳「已人工锁定」数值并与原文核对）\n\n{}\n",
                m
            )
        })
        .unwrap_or_default();
    let user_prompt = format!(
        "分析任务：{}\n{}{}\n请使用专业研报风格的中文 Markdown 回答（善用表格汇总关键财务数据，所有关键数字附带行内引用标记 [YYYY年报 Pxx]）。",
        question,
        metrics_block,
        format!("\n### 年报原文证据（按页序整理）\n{}", ctx)
    );

    let endpoint = ResolvedEndpoint {
        provider: settings.llm_provider.clone(),
        api_key: settings.llm_api_key.clone(),
        base_url: settings.llm_base_url.clone(),
        model: if !settings.llm_model.trim().is_empty()
            && !settings.llm_model.trim().eq_ignore_ascii_case("deepseek-chat")
        {
            settings.llm_model.clone()
        } else if settings.llm_provider == "gemini_api_key" {
            "gemini-3.8-flash".to_string()
        } else {
            "deepseek-flash".to_string()
        },
    };

    let client = Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .unwrap_or_else(|_| Client::new());

    let result = match endpoint.provider.as_str() {
        "gemini_api_key" => {
            call_gemini_text(
                &client,
                &endpoint,
                vec![json!({ "text": user_prompt })],
                system_prompt,
                false,
                RetryPolicy::default(),
                breaker,
            )
            .await
        }
        _ => {
            call_openai_compatible_text(
                &client,
                &endpoint,
                json!(user_prompt),
                system_prompt,
                false,
                RetryPolicy::default(),
                breaker,
            )
            .await
        }
    };

    match result {
        Ok(answer_md) => {
            let tag = if settings.dev_env_fallback_active {
                format!("{} (dev-env)", settings.llm_provider)
            } else {
                settings.llm_provider.clone()
            };
            QaResult {
                id,
                mode: mode.to_string(),
                provider_used: tag,
                answer_md,
                citations,
                hits,
                created_at: now,
            }
        }
        Err(err) => {
            let reason = format!("付费 API 调用失败（{}），已回退为本地原文证据。", err);
            QaResult {
                id,
                mode: mode.to_string(),
                provider_used: "offline_fallback".to_string(),
                answer_md: local_offline_synthesis(question, &hits, Some(&reason)),
                citations,
                hits,
                created_at: now,
            }
        }
    }
}

/// Resolve the general-purpose paid API chat endpoint (defaults to `deepseek-flash`).
pub fn resolve_chat_endpoint(settings: &AppSettings) -> Option<ResolvedEndpoint> {
    let provider = settings.llm_provider.trim().to_string();
    let api_key = settings.llm_api_key.trim().to_string();
    if provider.is_empty() || provider == "none" || api_key.is_empty() {
        return None;
    }
    let model = if !settings.llm_model.trim().is_empty()
        && !settings.llm_model.trim().eq_ignore_ascii_case("deepseek-chat")
    {
        settings.llm_model.trim().to_string()
    } else if provider == "gemini_api_key" {
        "gemini-3.8-flash".to_string()
    } else if provider == "deepseek" {
        "deepseek-flash".to_string()
    } else {
        "gpt-4o-mini".to_string()
    };
    Some(ResolvedEndpoint {
        provider,
        api_key,
        base_url: settings.llm_base_url.trim().to_string(),
        model,
    })
}

/// Parse a JSON `Value` from a raw LLM response, tolerating optional markdown code fences.
pub fn parse_json_value_response(raw: &str) -> Result<Value> {
    let trimmed = raw.trim();
    let unfenced = if trimmed.starts_with("```") {
        let without_open = trimmed
            .trim_start_matches("```json")
            .trim_start_matches("```JSON")
            .trim_start_matches("```")
            .trim();
        without_open
            .strip_suffix("```")
            .unwrap_or(without_open)
            .trim()
    } else {
        trimmed
    };

    if let Ok(val) = serde_json::from_str::<Value>(unfenced) {
        return Ok(val);
    }

    if let (Some(start), Some(end)) = (unfenced.find('{'), unfenced.rfind('}')) {
        if end > start {
            if let Ok(val) = serde_json::from_str::<Value>(&unfenced[start..=end]) {
                return Ok(val);
            }
        }
    }
    if let (Some(start), Some(end)) = (unfenced.find('['), unfenced.rfind(']')) {
        if end > start {
            if let Ok(val) = serde_json::from_str::<Value>(&unfenced[start..=end]) {
                return Ok(val);
            }
        }
    }
    Err(anyhow!("LLM 返回内容不是有效 JSON"))
}

/// Call configured paid API returning parsed JSON, respecting `RetryPolicy` and `CircuitBreaker`.
pub async fn call_llm_json_value(
    endpoint: &ResolvedEndpoint,
    system_prompt: &str,
    user_prompt: &str,
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
) -> Result<Value> {
    let client = Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .unwrap_or_else(|_| Client::new());

    let raw = match endpoint.provider.as_str() {
        "gemini_api_key" => {
            call_gemini_text(
                &client,
                endpoint,
                vec![json!({ "text": user_prompt })],
                system_prompt,
                true,
                retry,
                breaker,
            )
            .await?
        }
        _ => {
            call_openai_compatible_text(
                &client,
                endpoint,
                json!(user_prompt),
                system_prompt,
                true,
                retry,
                breaker,
            )
            .await?
        }
    };
    parse_json_value_response(&raw)
}

/// Call configured paid API returning plain text/Markdown, respecting `RetryPolicy` and `CircuitBreaker`.
pub async fn call_llm_text_raw(
    endpoint: &ResolvedEndpoint,
    system_prompt: &str,
    user_prompt: &str,
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
) -> Result<String> {
    let client = Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .unwrap_or_else(|_| Client::new());

    match endpoint.provider.as_str() {
        "gemini_api_key" => {
            call_gemini_text(
                &client,
                endpoint,
                vec![json!({ "text": user_prompt })],
                system_prompt,
                false,
                retry,
                breaker,
            )
            .await
        }
        _ => {
            call_openai_compatible_text(
                &client,
                endpoint,
                json!(user_prompt),
                system_prompt,
                false,
                retry,
                breaker,
            )
            .await
        }
    }
}

/// Structured tool definition passed to OpenAI-compatible / DeepSeek / Gemini APIs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// A tool call requested by the LLM in a single reasoning step.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

/// Conversation message for multi-turn ReAct tool-calling loops.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LlmChatTurn {
    User(String),
    AssistantText(String),
    AssistantToolCalls {
        content: Option<String>,
        tool_calls: Vec<LlmToolCall>,
    },
    ToolResult {
        tool_call_id: String,
        tool_name: String,
        content: String,
    },
}

/// Token & prefix-cache usage telemetry returned by DeepSeek / OpenAI / Gemini APIs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LlmUsageStats {
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
    pub completion_tokens: u64,
}

impl LlmUsageStats {
    pub fn add_assign(&mut self, other: &LlmUsageStats) {
        self.prompt_tokens = self.prompt_tokens.saturating_add(other.prompt_tokens);
        self.cached_tokens = self.cached_tokens.saturating_add(other.cached_tokens);
        self.completion_tokens = self.completion_tokens.saturating_add(other.completion_tokens);
    }
}

/// Extract standardized token & prefix-cache hit stats from OpenAI / DeepSeek / Gemini responses.
pub fn parse_llm_usage(resp: &Value) -> LlmUsageStats {
    // OpenAI / DeepSeek format
    if let Some(usage) = resp.get("usage") {
        let prompt_tokens = usage
            .get("prompt_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let completion_tokens = usage
            .get("completion_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        // DeepSeek: `prompt_cache_hit_tokens`; OpenAI: `prompt_tokens_details.cached_tokens`
        let cached_tokens = usage
            .get("prompt_cache_hit_tokens")
            .and_then(|v| v.as_u64())
            .or_else(|| {
                usage
                    .pointer("/prompt_tokens_details/cached_tokens")
                    .and_then(|v| v.as_u64())
            })
            .unwrap_or(0);
        return LlmUsageStats {
            prompt_tokens,
            cached_tokens,
            completion_tokens,
        };
    }
    // Gemini format (`usageMetadata`)
    if let Some(meta) = resp.get("usageMetadata") {
        let prompt_tokens = meta
            .get("promptTokenCount")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let completion_tokens = meta
            .get("candidatesTokenCount")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let cached_tokens = meta
            .get("cachedContentTokenCount")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        return LlmUsageStats {
            prompt_tokens,
            cached_tokens,
            completion_tokens,
        };
    }
    LlmUsageStats::default()
}

/// Result of one LLM turn: either final text or one or more tool calls to execute, plus cache usage.
#[derive(Debug, Clone)]
pub struct LlmToolTurnResponse {
    pub content: Option<String>,
    pub tool_calls: Vec<LlmToolCall>,
    pub usage: LlmUsageStats,
}

/// Execute one multi-turn tool-calling step against DeepSeek / OpenAI-compatible / Gemini paid APIs,
/// honoring `RetryPolicy` and `CircuitBreaker`.
pub async fn call_llm_with_tools(
    endpoint: &ResolvedEndpoint,
    system_prompt: &str,
    turns: &[LlmChatTurn],
    tools: &[LlmToolSpec],
    retry: RetryPolicy,
    breaker: &CircuitBreaker,
) -> Result<LlmToolTurnResponse> {
    let client = Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .unwrap_or_else(|_| Client::new());

    if endpoint.provider == "gemini_api_key" {
        let base = resolve_gemini_base_url(endpoint);
        let url = format!(
            "{}/models/{}:generateContent?key={}",
            base,
            endpoint.model.trim(),
            endpoint.api_key.trim()
        );

        let mut contents: Vec<Value> = Vec::new();
        for turn in turns {
            match turn {
                LlmChatTurn::User(txt) => {
                    contents.push(json!({ "role": "user", "parts": [{ "text": txt }] }));
                }
                LlmChatTurn::AssistantText(txt) => {
                    contents.push(json!({ "role": "model", "parts": [{ "text": txt }] }));
                }
                LlmChatTurn::AssistantToolCalls { content, tool_calls } => {
                    let mut parts: Vec<Value> = Vec::new();
                    if let Some(c) = content.as_deref().filter(|s| !s.trim().is_empty()) {
                        parts.push(json!({ "text": c }));
                    }
                    for tc in tool_calls {
                        parts.push(json!({
                            "functionCall": {
                                "name": tc.name,
                                "args": tc.arguments
                            }
                        }));
                    }
                    contents.push(json!({ "role": "model", "parts": parts }));
                }
                LlmChatTurn::ToolResult { tool_name, content, .. } => {
                    let parsed_resp: Value = serde_json::from_str(content)
                        .unwrap_or_else(|_| json!({ "result": content }));
                    let resp_obj = if parsed_resp.is_object() {
                        parsed_resp
                    } else {
                        json!({ "result": parsed_resp })
                    };
                    contents.push(json!({
                        "role": "user",
                        "parts": [{
                            "functionResponse": {
                                "name": tool_name,
                                "response": resp_obj
                            }
                        }]
                    }));
                }
            }
        }

        let func_decls: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters
                })
            })
            .collect();

        let mut body = json!({
            "systemInstruction": { "parts": [{ "text": system_prompt }] },
            "contents": contents,
            "generationConfig": { "temperature": 0.2 }
        });
        if !func_decls.is_empty() {
            body["tools"] = json!([{ "functionDeclarations": func_decls }]);
        }

        let resp =
            post_with_retry_json(&client, &url, None, &body, retry, breaker, "Gemini API").await?;
        let usage = parse_llm_usage(&resp);
        usage::record_usage_auto(&endpoint.provider, &endpoint.model, &usage);
        let parts = resp
            .pointer("/candidates/0/content/parts")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let mut text_buf = String::new();
        let mut tool_calls = Vec::new();
        for (idx, part) in parts.iter().enumerate() {
            if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                if !text_buf.is_empty() {
                    text_buf.push('\n');
                }
                text_buf.push_str(t);
            }
            if let Some(fc) = part.get("functionCall") {
                if let Some(name) = fc.get("name").and_then(|v| v.as_str()) {
                    let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                    tool_calls.push(LlmToolCall {
                        id: format!("gem-call-{}-{}", idx, uuid::Uuid::new_v4()),
                        name: name.to_string(),
                        arguments: args,
                    });
                }
            }
        }
        return Ok(LlmToolTurnResponse {
            content: if text_buf.trim().is_empty() {
                None
            } else {
                Some(text_buf)
            },
            tool_calls,
            usage,
        });
    }

    // OpenAI-compatible / DeepSeek native function calling
    let url = format!("{}/chat/completions", resolve_openai_base_url(endpoint));
    let mut messages: Vec<Value> = vec![json!({ "role": "system", "content": system_prompt })];
    for turn in turns {
        match turn {
            LlmChatTurn::User(txt) => {
                messages.push(json!({ "role": "user", "content": txt }));
            }
            LlmChatTurn::AssistantText(txt) => {
                messages.push(json!({ "role": "assistant", "content": txt }));
            }
            LlmChatTurn::AssistantToolCalls { content, tool_calls } => {
                let tc_json: Vec<Value> = tool_calls
                    .iter()
                    .map(|tc| {
                        json!({
                            "id": tc.id,
                            "type": "function",
                            "function": {
                                "name": tc.name,
                                "arguments": serde_json::to_string(&tc.arguments).unwrap_or_else(|_| "{}".to_string())
                            }
                        })
                    })
                    .collect();
                messages.push(json!({
                    "role": "assistant",
                    "content": content.clone().unwrap_or_default(),
                    "tool_calls": tc_json
                }));
            }
            LlmChatTurn::ToolResult {
                tool_call_id,
                content,
                ..
            } => {
                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": tool_call_id,
                    "content": content
                }));
            }
        }
    }

    let tool_defs: Vec<Value> = tools
        .iter()
        .map(|t| {
            json!({
                "type": "function",
                "function": {
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters
                }
            })
        })
        .collect();

    let mut body = json!({
        "model": endpoint.model,
        "temperature": 0.2,
        "messages": messages
    });
    if !tool_defs.is_empty() {
        body["tools"] = json!(tool_defs);
        body["tool_choice"] = json!("auto");
    }

    let label = if endpoint.provider == "deepseek" {
        "DeepSeek API"
    } else {
        "OpenAI 兼容 API"
    };
    let resp = post_with_retry_json(
        &client,
        &url,
        Some(&endpoint.api_key),
        &body,
        retry,
        breaker,
        label,
    )
    .await?;

    let usage = parse_llm_usage(&resp);
    usage::record_usage_auto(&endpoint.provider, &endpoint.model, &usage);
    let msg = resp
        .pointer("/choices/0/message")
        .ok_or_else(|| anyhow!("API 响应缺少 choices[0].message"))?;

    let content = msg
        .get("content")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty());

    let mut tool_calls = Vec::new();
    if let Some(arr) = msg.get("tool_calls").and_then(|v| v.as_array()) {
        for (idx, item) in arr.iter().enumerate() {
            let id = item
                .get("id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("call-{}", idx));
            let name = item
                .pointer("/function/name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let raw_args = item
                .pointer("/function/arguments")
                .and_then(|v| v.as_str())
                .unwrap_or("{}");
            let parsed_args = serde_json::from_str::<Value>(raw_args).unwrap_or_else(|_| json!({}));
            if !name.is_empty() {
                tool_calls.push(LlmToolCall {
                    id,
                    name,
                    arguments: parsed_args,
                });
            }
        }
    }

    Ok(LlmToolTurnResponse {
        content,
        tool_calls,
        usage,
    })
}
