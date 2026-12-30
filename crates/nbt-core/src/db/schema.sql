PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA temp_store = MEMORY;
PRAGMA cache_size = -32000;
PRAGMA busy_timeout = 5000;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS companies (
    id TEXT PRIMARY KEY,
    market TEXT NOT NULL,
    code TEXT NOT NULL,
    name TEXT NOT NULL,
    pinyin TEXT NOT NULL DEFAULT '',
    org_id TEXT,
    industry TEXT,
    currency TEXT NOT NULL DEFAULT 'CNY',
    accounting_standard TEXT NOT NULL DEFAULT 'CAS',
    in_watchlist INTEGER NOT NULL DEFAULT 0,
    latest_price REAL,
    latest_pe_ttm REAL,
    latest_pb_mrq REAL,
    total_market_cap REAL,
    updated_at TEXT NOT NULL,
    UNIQUE(market, code)
);

CREATE INDEX IF NOT EXISTS idx_companies_code ON companies(code);
CREATE INDEX IF NOT EXISTS idx_companies_watchlist ON companies(in_watchlist);

CREATE TABLE IF NOT EXISTS valuation_daily (
    company_id TEXT NOT NULL,
    trade_date TEXT NOT NULL,
    close_price REAL,
    pe_ttm REAL,
    pb_mrq REAL,
    total_market_cap REAL,
    PRIMARY KEY(company_id, trade_date),
    FOREIGN KEY(company_id) REFERENCES companies(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS dividend_events (
    id TEXT PRIMARY KEY,
    company_id TEXT NOT NULL,
    report_date TEXT NOT NULL,
    fiscal_year INTEGER NOT NULL,
    plan_profile TEXT NOT NULL,
    pretax_bonus_per_10 REAL,
    per_share_rmb REAL,
    ex_dividend_date TEXT,
    equity_record_date TEXT,
    plan_notice_date TEXT,
    assign_progress TEXT NOT NULL,
    UNIQUE(company_id, report_date, plan_profile),
    FOREIGN KEY(company_id) REFERENCES companies(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_dividends_company ON dividend_events(company_id, ex_dividend_date);

CREATE TABLE IF NOT EXISTS major_events (
    id TEXT PRIMARY KEY,
    company_id TEXT NOT NULL,
    announcement_id TEXT NOT NULL UNIQUE,
    event_type TEXT NOT NULL,
    title TEXT NOT NULL,
    adjunct_url TEXT,
    announced_at TEXT NOT NULL,
    fiscal_year INTEGER,
    is_read INTEGER NOT NULL DEFAULT 0,
    FOREIGN KEY(company_id) REFERENCES companies(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_events_company ON major_events(company_id, announced_at DESC);

CREATE TABLE IF NOT EXISTS reports (
    id TEXT PRIMARY KEY,
    company_id TEXT NOT NULL,
    market TEXT NOT NULL,
    fiscal_year INTEGER NOT NULL,
    report_type TEXT NOT NULL DEFAULT 'annual',
    title TEXT NOT NULL,
    announcement_id TEXT,
    sha256 TEXT NOT NULL UNIQUE,
    file_path TEXT NOT NULL,
    page_count INTEGER NOT NULL DEFAULT 0,
    is_revised INTEGER NOT NULL DEFAULT 0,
    parse_status TEXT NOT NULL DEFAULT 'pending',
    error_message TEXT,
    indexed_at TEXT,
    created_at TEXT NOT NULL,
    FOREIGN KEY(company_id) REFERENCES companies(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_reports_company_year ON reports(company_id, fiscal_year DESC);

CREATE TABLE IF NOT EXISTS report_sections (
    id TEXT PRIMARY KEY,
    report_id TEXT NOT NULL,
    section_code TEXT NOT NULL,
    title TEXT NOT NULL,
    level INTEGER NOT NULL DEFAULT 1,
    start_page INTEGER NOT NULL,
    end_page INTEGER NOT NULL,
    is_core_chapter INTEGER NOT NULL DEFAULT 0,
    FOREIGN KEY(report_id) REFERENCES reports(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_sections_report ON report_sections(report_id, start_page);

CREATE TABLE IF NOT EXISTS report_chunks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    report_id TEXT NOT NULL,
    page_number INTEGER NOT NULL,
    chunk_index INTEGER NOT NULL,
    section_id TEXT,
    chunk_type TEXT NOT NULL DEFAULT 'paragraph',
    content TEXT NOT NULL,
    segmented_content TEXT NOT NULL,
    bbox_json TEXT NOT NULL,
    token_count INTEGER NOT NULL DEFAULT 0,
    FOREIGN KEY(report_id) REFERENCES reports(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_chunks_report_page ON report_chunks(report_id, page_number);

CREATE VIRTUAL TABLE IF NOT EXISTS report_chunks_fts USING fts5(
    segmented_content,
    content='report_chunks',
    content_rowid='id',
    tokenize='unicode61'
);

CREATE TRIGGER IF NOT EXISTS report_chunks_ai AFTER INSERT ON report_chunks BEGIN
    INSERT INTO report_chunks_fts(rowid, segmented_content)
    VALUES (new.id, new.segmented_content);
END;

CREATE TRIGGER IF NOT EXISTS report_chunks_ad AFTER DELETE ON report_chunks BEGIN
    INSERT INTO report_chunks_fts(report_chunks_fts, rowid, segmented_content)
    VALUES ('delete', old.id, old.segmented_content);
END;

CREATE TRIGGER IF NOT EXISTS report_chunks_au AFTER UPDATE ON report_chunks BEGIN
    INSERT INTO report_chunks_fts(report_chunks_fts, rowid, segmented_content)
    VALUES ('delete', old.id, old.segmented_content);
    INSERT INTO report_chunks_fts(rowid, segmented_content)
    VALUES (new.id, new.segmented_content);
END;

CREATE TABLE IF NOT EXISTS chunk_embeddings (
    chunk_id INTEGER PRIMARY KEY,
    model_id TEXT NOT NULL,
    dim INTEGER NOT NULL,
    vector BLOB NOT NULL,
    FOREIGN KEY(chunk_id) REFERENCES report_chunks(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS financial_metrics (
    id TEXT PRIMARY KEY,
    company_id TEXT NOT NULL,
    metric_key TEXT NOT NULL,
    metric_label TEXT NOT NULL,
    fiscal_year INTEGER NOT NULL,
    report_year INTEGER NOT NULL,
    accounting_standard TEXT NOT NULL DEFAULT 'CAS',
    currency TEXT NOT NULL DEFAULT 'CNY',
    unit_scale TEXT NOT NULL DEFAULT '元',
    value_num REAL,
    value_text TEXT,
    source_report_id TEXT,
    source_page INTEGER,
    source_bbox_json TEXT,
    check_status TEXT NOT NULL DEFAULT 'ok',
    check_note TEXT,
    human_verified INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL,
    UNIQUE(company_id, metric_key, fiscal_year, report_year),
    FOREIGN KEY(company_id) REFERENCES companies(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_metrics_company ON financial_metrics(company_id, fiscal_year DESC);

CREATE TABLE IF NOT EXISTS playbooks (
    id TEXT PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    category TEXT NOT NULL,
    description TEXT NOT NULL,
    prompt_template TEXT NOT NULL,
    is_builtin INTEGER NOT NULL DEFAULT 1,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS qa_history (
    id TEXT PRIMARY KEY,
    company_id TEXT,
    report_id TEXT,
    mode TEXT NOT NULL,
    question TEXT NOT NULL,
    answer_md TEXT NOT NULL,
    citations_json TEXT NOT NULL,
    created_at TEXT NOT NULL
);

-- Phase 2: Hebbia-style Matrix Research Workbench
CREATE TABLE IF NOT EXISTS matrix_templates (
    id TEXT PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    description TEXT NOT NULL,
    columns_json TEXT NOT NULL,
    is_builtin INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS matrix_runs (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    row_mode TEXT NOT NULL,
    template_id TEXT,
    company_id TEXT,
    fiscal_year INTEGER,
    columns_json TEXT NOT NULL,
    rows_json TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'running',
    total_cells INTEGER NOT NULL DEFAULT 0,
    completed_cells INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_matrix_runs_updated ON matrix_runs(updated_at DESC);

CREATE TABLE IF NOT EXISTS matrix_cells (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    row_key TEXT NOT NULL,
    col_key TEXT NOT NULL,
    report_id TEXT NOT NULL,
    company_id TEXT NOT NULL,
    fiscal_year INTEGER NOT NULL,
    scope_used TEXT NOT NULL DEFAULT 'narrative',
    status TEXT NOT NULL DEFAULT 'pending',
    answer_summary TEXT NOT NULL DEFAULT '',
    answer_detail TEXT NOT NULL DEFAULT '',
    source_report_id TEXT,
    source_page INTEGER,
    source_bbox_json TEXT,
    source_snippet TEXT,
    citations_json TEXT NOT NULL DEFAULT '[]',
    provider_used TEXT,
    error_message TEXT,
    updated_at TEXT NOT NULL,
    UNIQUE(run_id, row_key, col_key),
    FOREIGN KEY(run_id) REFERENCES matrix_runs(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_matrix_cells_run ON matrix_cells(run_id, row_key, col_key);

-- Phase 2: Narrative Red/Green Diff & Management Promise Audits
CREATE TABLE IF NOT EXISTS promise_audits (
    id TEXT PRIMARY KEY,
    company_id TEXT NOT NULL,
    base_report_id TEXT NOT NULL,
    target_report_id TEXT NOT NULL,
    base_fiscal_year INTEGER NOT NULL,
    target_fiscal_year INTEGER NOT NULL,
    category TEXT NOT NULL,
    promise_title TEXT NOT NULL,
    promise_text TEXT NOT NULL,
    target_metric_hint TEXT,
    actual_result_text TEXT NOT NULL DEFAULT '',
    metric_snapshot_json TEXT,
    status TEXT NOT NULL DEFAULT 'partial',
    verdict_reason TEXT NOT NULL DEFAULT '',
    base_source_page INTEGER,
    base_source_bbox_json TEXT,
    base_source_snippet TEXT,
    target_source_page INTEGER,
    target_source_bbox_json TEXT,
    target_source_snippet TEXT,
    provider_used TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY(company_id) REFERENCES companies(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_promise_audits_pair
    ON promise_audits(company_id, base_report_id, target_report_id);

-- Phase 2.5: Built-in Read-Only Research Agent Sessions & Messages
CREATE TABLE IF NOT EXISTS agent_sessions (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    scope_mode TEXT NOT NULL DEFAULT 'global', -- 'company' | 'global'
    company_id TEXT,
    company_name TEXT,
    status TEXT NOT NULL DEFAULT 'idle', -- 'idle' | 'running' | 'completed' | 'cancelled' | 'failed'
    compacted_summary TEXT NOT NULL DEFAULT '',
    compacted_before_rowid INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_agent_sessions_updated ON agent_sessions(updated_at DESC);

CREATE TABLE IF NOT EXISTS agent_messages (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL,
    role TEXT NOT NULL, -- 'user' | 'assistant'
    content_md TEXT NOT NULL DEFAULT '',
    skill_slug TEXT,
    tool_calls_json TEXT NOT NULL DEFAULT '[]',
    citations_json TEXT NOT NULL DEFAULT '[]',
    provider_used TEXT,
    status TEXT NOT NULL DEFAULT 'done', -- 'running' | 'done' | 'cancelled' | 'failed'
    error_message TEXT,
    prompt_tokens INTEGER NOT NULL DEFAULT 0,
    cached_tokens INTEGER NOT NULL DEFAULT 0,
    completion_tokens INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY(session_id) REFERENCES agent_sessions(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_agent_messages_session ON agent_messages(session_id, created_at ASC);

-- Phase 2.6: Local API Usage & Peak/Off-Peak Cost Ledger
CREATE TABLE IF NOT EXISTS api_usage_logs (
    id TEXT PRIMARY KEY,
    module TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    prompt_tokens INTEGER NOT NULL DEFAULT 0,
    cached_tokens INTEGER NOT NULL DEFAULT 0,
    cache_miss_tokens INTEGER NOT NULL DEFAULT 0,
    completion_tokens INTEGER NOT NULL DEFAULT 0,
    is_off_peak INTEGER NOT NULL DEFAULT 0,
    estimated_cost_cny REAL NOT NULL DEFAULT 0.0,
    cache_saved_cny REAL NOT NULL DEFAULT 0.0,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_api_usage_created ON api_usage_logs(created_at DESC);
