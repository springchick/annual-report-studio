<div align="center">

<img src="src-tauri/icons/128x128@2x.png" alt="Annual Report Studio Logo" width="88" height="88" />

# Annual Report Studio · 年报通

**Local-First, Zero-Runtime-Dependency Desktop AI Workstation for Equity Valuation & Multi-Year Annual Report Research**

*100% Pure Rust + Tauri v2 · Embedded PDFium + Offline Multilingual ONNX Embeddings · Pixel-Accurate PDF BBox Citations · Built-in Read-Only Research Agent & Local MCP Server*

<p>
  <a href="https://github.com/springchick/annual-report-studio/blob/main/LICENSE"><img src="https://img.shields.io/badge/License-MIT-34d399?style=flat-square" alt="License: MIT" /></a>
  <img src="https://img.shields.io/badge/Version-v0.3.1-38bdf8?style=flat-square" alt="Version v0.3.1" />
  <img src="https://img.shields.io/badge/Tauri-v2-FFC131?style=flat-square&logo=tauri&logoColor=black" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/Rust-2021-DEA584?style=flat-square&logo=rust&logoColor=black" alt="Rust" />
  <img src="https://img.shields.io/badge/React-19-61DAFB?style=flat-square&logo=react&logoColor=black" alt="React 19" />
  <img src="https://img.shields.io/badge/Platform-Windows%20x64-0078D6?style=flat-square&logo=windows&logoColor=white" alt="Windows x64" />
  <img src="https://img.shields.io/badge/MCP-8%20Read--Only%20Tools-a78bfa?style=flat-square" alt="MCP Server" />
</p>

<p>
  <a href="./README.md">简体中文</a> · <b>English</b>
</p>

<p>
  <a href="#-key-features">Features</a> •
  <a href="#-screenshots">Screenshots</a> •
  <a href="#-architecture">Architecture</a> •
  <a href="#-build-from-source">Build from Source</a> •
  <a href="#-local-mcp-server">MCP Server</a> •
  <a href="#-security--privacy">Security</a>
</p>

<br />

<img src="docs/screenshots/01-watchlist.png" alt="Annual Report Studio Watchlist Overview" width="96%" />

</div>

---

## Overview

**Annual Report Studio (年报通)** is a local-first Windows desktop workstation built with **100% pure Rust + Tauri v2 + React 19** — zero Python, zero PostgreSQL, zero cloud accounts required. It unifies historical valuation percentiles, transparent dividend yield breakdowns, multi-year PDF ingestion, offline hybrid RAG, Hebbia-style Matrix research, year-over-year narrative red/green diffs, management promise auditing, a strict **read-only built-in AI Research Agent**, and a local **MCP Server**.

Every AI claim and extracted metric stays grounded with clickable `[YYYY Report Pxx]` badges that jump straight to the exact PDF page and highlight the source bounding box.

---

## ✨ Key Features

- **Watchlist, Valuation Percentiles & Transparent Dividend Yields**: Historical PE-TTM & PB-MRQ quantile bands (3y/5y/10y/all), 5-tier valuation traffic lights, Static & TTM dividend yields with expandable per-event ex-dividend formula breakdowns, and CNINFO major announcement feeds.
- **Offline Hybrid RAG & PDF BBox Reader**: Automated CNINFO periodic report fetching (filters summaries/English filings, prefers revised editions, SHA-256 deduplication) plus drag-and-drop local PDF import (HK/US 10-K/A-share). Embedded **PDFium** extracts section trees and normalized bounding boxes; **jieba-rs FTS5 BM25 + offline `multilingual-e5-small` INT8 ONNX vectors (DirectML/CPU) + RRF** power hybrid search with `SearchScope::Narrative` (front 7 narrative sections, skipping hundreds of pages of accounting footnote noise by default).
- **Financial Metrics Ledger & Human Verification Loop**: Multi-layer L1/L2/L3 extraction with automatic accounting reconciliation checks, one-click **Restated vs. As-Reported** toggling, immutable `human_verified` locking, side-by-side PDF verification, and real-formula `.xlsx` workbook export via `rust_xlsxwriter`.
- **Matrix Research Workbench (Hebbia-inspired)**: Run structured natural-language research columns across single-company multi-year filings or multi-company same-year filings with controlled concurrency, smart narrative/footnote scope routing, clickable cell-to-PDF highlighting, and styled `.xlsx` export.
- **Narrative Red/Green Diff & Management Promise Audits**: Automatic year-over-year section alignment across MD&A, risks, and governance with paragraph-level add/remove/rewrite highlighting. **Promise Audits** extract prior-year guidance/targets and reconcile them against next-year disclosures and SQLite `financial_metrics`, tagging each item as *Fulfilled / Partial / Unfulfilled / Scope Changed* with dual-year PDF page jumps.
- **Built-in Read-Only AI Research Agent**: Pure Rust multi-step tool-calling loop inspired by `pi` & Claude Code — governed by an inspectable [`AGENT_SKILL.md`](crates/nbt-core/src/agent/AGENT_SKILL.md) and **structurally locked to 8 read-only SQLite tools**. Features background execution across tab switches, SQLite multi-session persistence, prefix prompt caching optimization (static system prompt + fixed tool order + append-only history + `/compact` frozen summary anchor + live cache-hit telemetry), cross-company comparison by default, and `/` slash commands.
- **Local Stdio MCP Server & `.finpack` Portability**: Ships a standalone `nianbaotong-mcp` binary exposing 8 read-only tools for Antigravity, Claude Code, and Codex, plus single-file `.finpack` bundles for migrating an entire company's PDFs, embeddings, and verified metrics across machines.

---

## 🖼️ Screenshots

<table>
  <tr>
    <td width="50%" align="center">
      <b>Valuation Bands & Dividend Formula Breakdown</b><br />
      <img src="docs/screenshots/02-valuation.png" alt="Valuation & Dividends" />
    </td>
    <td width="50%" align="center">
      <b>PDF Reader, Auto-TOC & Warm Paper Filter</b><br />
      <img src="docs/screenshots/03-reader.png" alt="PDF Reader" />
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <b>Restated Financial Metrics Ledger & Checks</b><br />
      <img src="docs/screenshots/04-metrics.png" alt="Financial Metrics Ledger" />
    </td>
    <td width="50%" align="center">
      <b>Hebbia-Style Matrix Research Workbench</b><br />
      <img src="docs/screenshots/05-matrix.png" alt="Matrix Workbench" />
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <b>Section-Aligned Narrative Red/Green Diff</b><br />
      <img src="docs/screenshots/06-diff.png" alt="Narrative Red/Green Diff" />
    </td>
    <td width="50%" align="center">
      <b>Management Promise Audit (Dual-Year Proof)</b><br />
      <img src="docs/screenshots/07-promise-audit.png" alt="Management Promise Audit" />
    </td>
  </tr>
</table>

<div align="center">
  <b>Built-in Read-Only AI Research Agent (Multi-Session SQLite + Inline PDF Citations)</b><br /><br />
  <img src="docs/screenshots/08-ai-agent.png" alt="Built-in Read-Only AI Research Agent" width="94%" />
</div>

---

## 🏗️ Architecture

```mermaid
flowchart TB
    UI["React 19 + TypeScript + Tailwind v4 + Radix + PDF.js"]
    Core["Pure Rust Core (crates/nbt-core + Tauri v2)\nPDFium · ONNX (DirectML/CPU) · FTS5 · Matrix · Diff · Read-Only Agent"]
    DB[("Local Single-Folder Storage\napp.sqlite (WAL) + pdfs/")]
    MCP["Standalone Rust MCP Server (nianbaotong-mcp)\n8 Read-Only Tools over stdio"]
    LLM["User-Configured Paid API\nDeepSeek / Gemini / OpenAI-Compatible"]

    UI <-->|"Tauri IPC + Events"| Core
    Core <--> DB
    Core <-->|"429 Backoff + Circuit Breaker"| LLM
    MCP <-->|"Read-Only SQLite"| DB
```

---

## 🛠️ Build from Source

### Prerequisites (Windows 10/11 x64)
- **Rust** (`rustup` stable, 1.82+) with MSVC C++ Build Tools
- **Node.js** 20+ and **pnpm**
- **WebView2 Runtime** (pre-installed on Windows 11)

### Setup & Run

```powershell
# 1. Clone and install frontend packages
git clone https://github.com/springchick/annual-report-studio.git
cd annual-report-studio
pnpm install

# 2. Fetch offline native binaries (pdfium.dll + multilingual-e5-small INT8 ONNX model)
.\scripts\fetch-assets.ps1

# 3. Launch in development mode
pnpm tauri dev
```

### Run Tests & Production Build

```powershell
cargo test --workspace
pnpm typecheck
pnpm test
pnpm build
cargo build --release -p nbt-mcp
```

---

## 🔌 Local MCP Server

Copy the generated JSON snippet from **Settings → Local MCP Server** to connect external agents (Antigravity, Claude Code, Codex) directly to your local SQLite research library:

```json
{
  "mcpServers": {
    "nianbaotong": {
      "command": "C:\\Path\\To\\nianbaotong-mcp.exe",
      "args": ["--db", "C:\\Users\\<YourUser>\\AppData\\Local\\com.nianbaotong.desktop\\app.sqlite"]
    }
  }
}
```

Exposes 8 strictly read-only tools: `list_companies`, `get_report_outline`, `get_valuation_and_dividends`, `search_annual_reports`, `query_financial_metrics`, `read_report_page`, `query_matrix_runs`, and `query_promise_audits`.

---

## 🔒 Security & Privacy

- **Local-First by Design**: All PDFs, SQLite databases, vector embeddings, and AI chat histories stay strictly on your local disk.
- **Structurally Read-Only Built-in Agent**: Governed by [`AGENT_SKILL.md`](crates/nbt-core/src/agent/AGENT_SKILL.md) and hard-limited to 8 `SELECT`-only database tools — impossible to modify app settings, API keys, local files, or `human_verified` financial records.
- **Compliant Paid API Routing**: Only calls user-configured paid API keys with exponential 429 backoff and circuit breaking. Release builds never read `.env.local`.
- **Disclaimer**: This software is an open-source research productivity tool for public financial filings and does not constitute investment advice.

---

## License

Licensed under the [MIT License](./LICENSE).
