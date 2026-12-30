<div align="center">

<img src="src-tauri/icons/128x128@2x.png" alt="年报通 Logo" width="88" height="88" />

# 年报通 · Annual Report Studio

**纯本地、零外部依赖的开源 A 股估值与多年度年报深度 AI 投研台**

*100% Pure Rust + Tauri v2 · 内置 PDFium + 离线多语种 ONNX 向量引擎 · 精准 PDF 原文框选溯源 · 内置纯只读投研智能体 & 本地 MCP Server*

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
  <b>简体中文</b> · <a href="./README_EN.md">English</a>
</p>

<p>
  <a href="#-核心亮点">核心亮点</a> •
  <a href="#-实机界面一览">实机截图</a> •
  <a href="#-系统架构">系统架构</a> •
  <a href="#-本地构建与运行">本地构建</a> •
  <a href="#-本地-mcp-server-接入">MCP 接入</a> •
  <a href="#-隐私与安全边界">安全边界</a>
</p>

<br />

<img src="docs/screenshots/01-watchlist.png" alt="年报通 · 自选与总览" width="96%" />

</div>

---

## 目录

- [为什么做年报通？](#为什么做年报通)
- [核心亮点](#-核心亮点)
- [实机界面一览](#-实机界面一览)
- [系统架构](#-系统架构)
- [技术栈与目录结构](#技术栈与目录结构)
- [本地构建与运行](#-本地构建与运行)
- [环境变量与配置](#环境变量与配置)
- [本地 MCP Server 接入](#-本地-mcp-server-接入)
- [测试与验证](#测试与验证)
- [打包发布与签名静默更新](#打包发布与签名静默更新)
- [隐私与安全边界](#-隐私与安全边界)
- [常见问题排查](#常见问题排查)
- [开源协议](#开源协议)

---

## 为什么做年报通？

做上市公司基本面研究时，往往要在多个网站与工具之间来回切换：查估值分位与股息率开一个站，去巨潮下历年 300 页年报 PDF 开一个站，翻年报附注、核对跨年口径重述、对比管理层去年“画的饼”今年兑现了多少又得手动复制粘贴。

**年报通（Annual Report Studio）** 将「理杏仁式估值与股息率 + 巨潮定期报告自动入库 + 本地离线混合 RAG + Hebbia 式 Matrix 矩阵 + 见微式红绿 Diff & 画饼核验 + 内置纯只读投研智能体 + 本地 MCP Server」合而为一：
- **纯单机、免登录、零 Python / 零 PostgreSQL**：核心引擎 100% 纯 Rust，单文件 SQLite + 内置 `pdfium.dll` 与量化 ONNX 模型，断网也能离线建库与混合检索；
- **每一个数字与观点都能回跳 PDF 原页框选**：拒绝黑盒 AI 幻觉，点击任意 `[2025年报 P40]` 角标或指标数值即可在右侧 PDF 精准跳页并框选高亮；
- **数据主权完全归你**：支持 `.finpack` 单公司知识包跨机迁移、带真实 Excel 公式的 `.xlsx` 底稿导出，以及本地 `stdio` MCP Server 零风控直连外部 AI 编程助手。

---

## ✨ 核心亮点

| 模块 | 核心能力 |
| --- | --- |
| **自选总览 & 重大事件** | A 股代码/简称/拼音本地模糊搜索、5 档估值灯、静态/TTM 股息率卡片，以及巨潮资讯年报/分红/业绩快报红点提醒与多维度筛选 |
| **估值与股息（理杏仁体验）** | PE-TTM / PB-MRQ 历史 3 年/5 年/10 年/全周期分位带走势图；静态股息率与近 12 个月 TTM 股息率**透明公式与逐笔除权分红明细拆解** |
| **年报研读台（离线混合 RAG）** | 巨潮历年年报/半年报/季报批量拉取（自动过滤摘要与英文版、优选修订版、SHA-256 去重）与港/美股本地 PDF 拖入；PDFium 自动识别章节目录与归一化 `bbox`；`jieba-rs` FTS5 BM25 + DirectML/CPU 离线多语种 ONNX 向量 RRF 混合检索，默认 `SearchScope::Narrative`（正文前七节，自动跳过后半本百页会计附注噪音） |
| **指标台账与复核闭环** | L1 离线规则 + L2 付费 API 结构化三表抽取 + 自动会计勾稽校验（异常标黄）+ L3 单页视觉兜底；一键切换**最新追溯重述口径 / 当年初报口径**；人工核对锁定 `human_verified` 永不覆盖；支持带真实 Excel 公式的 `.xlsx` 导出 |
| **Matrix 矩阵研究台** | 借鉴 Hebbia，支持「单公司多年度」与「多家自选公司同年度」双行模式；内置 A 股五维研究模板且可自定义自然语言问题列；智能区分正文/附注范围、受控并发填充、点击任意单元格直达 PDF 框选，一键导出双工作表 `.xlsx` |
| **同章节红绿 Diff & 画饼核验** | 借鉴见微数据，跨年自动对齐 MD&A、重要事项、风险提示等前七节正文，高亮展示新增（绿）/ 删减（红）/ 改写（琥珀）与「仅看变动段落」过滤；**管理层「画饼核验」**自动抽取前一年经营计划与次年披露及 SQLite 财务指标逐条对账，标注 `已兑现 / 部分兑现 / 未兑现 / 口径变更`，双年原页直达核对 |
| **AI 投研（内置纯只读智能体）** | 借鉴 `pi` / Claude Code 极简理念的纯 Rust 多步自主投研智能体：配备透明可审阅的 [`AGENT_SKILL.md`](crates/nbt-core/src/agent/AGENT_SKILL.md)，**结构性锁死 8 个本地只读工具**；支持全库跨公司对比与单标的锁定、后台运行切页不断流、SQLite 多会话持久化、前缀上下文缓存优化（实时显示 `⚡ 缓存命中率`）与 `/` 斜杠指令（`/前三章`、`/现金流`、`/分红`、`/附注暗雷`、`/compact`、`/export`） |
| **本地 MCP Server & `.finpack`** | 内置纯 Rust `nianbaotong-mcp`（8 个只读工具），设置页一键复制 JSON 配置即可直连 Antigravity / Claude Code / Codex；支持 `.finpack` 单公司完整知识包导出导入 |

---

## 🖼️ 实机界面一览

### 1. 估值与股息（PE/PB 历史分位带 + 股息率透明公式拆解）
<div align="center">
  <img src="docs/screenshots/02-valuation.png" alt="估值与股息" width="94%" />
</div>

### 2. 年报研读台（多周期报告入库 + 自动识别章节目录 + 柔光护眼 PDF）
<div align="center">
  <img src="docs/screenshots/03-reader.png" alt="年报研读台" width="94%" />
</div>

### 3. 财务指标台账（追溯重述口径 + 自动会计勾稽 + 人工锁定 + 公式 `.xlsx`）
<div align="center">
  <img src="docs/screenshots/04-metrics.png" alt="财务指标台账" width="94%" />
</div>

### 4. Matrix 矩阵研究台（单公司多年度 / 多公司同年批量并行抽取）
<div align="center">
  <img src="docs/screenshots/05-matrix.png" alt="Matrix 矩阵研究台" width="94%" />
</div>

### 5. 同章节红绿 Diff & 管理层「画饼核验」
<table>
  <tr>
    <td width="50%" align="center">
      <b>同章节红绿 Diff（自动对齐前七节正文）</b><br />
      <img src="docs/screenshots/06-diff.png" alt="同章节红绿 Diff" />
    </td>
    <td width="50%" align="center">
      <b>管理层「画饼核验」（双年原页直达对账）</b><br />
      <img src="docs/screenshots/07-promise-audit.png" alt="管理层画饼核验" />
    </td>
  </tr>
</table>

### 6. AI 投研（纯只读内置智能体 + SQLite 多会话 + 原文引用溯源）
<div align="center">
  <img src="docs/screenshots/08-ai-agent.png" alt="AI 投研纯只读智能体" width="94%" />
</div>

---

## 🏗️ 系统架构

```mermaid
flowchart TB
    subgraph Desktop["年报通桌面端 (Tauri v2 · Windows x64 · 纯单机零外部运行时)"]
        subgraph UI["前端界面 (React 19 · TypeScript · Tailwind v4 · Radix · Motion · PDF.js)"]
            V1["自选总览"]
            V2["估值股息"]
            V3["年报研读"]
            V4["指标台账"]
            V5["矩阵研究"]
            V6["对比核验"]
            V7["AI 投研 (只读智能体)"]
        end

        subgraph Core["纯 Rust 核心引擎 (crates/nbt-core + src-tauri)"]
            Market["行情/估值/分红/巨潮公告拉取器"]
            PDF["PDFium 原生解析器 (章节树 + bbox + 表格还原)"]
            RAG["jieba-rs FTS5 BM25 + 离线 ONNX 向量 (DirectML/CPU) + RRF"]
            Metrics["L1/L2/L3 财务抽取与会计勾稽引擎"]
            Matrix["Matrix 受控并发引擎 + rust_xlsxwriter 导出"]
            Diff["同章节段落级 Diff + 画饼核验引擎"]
            Agent["纯只读投研 Agent Loop (8 工具 + 前缀缓存 + /compact)"]
            LLM["付费 API 代理 (429 指数退避 + 熔断保护)"]
        end

        MCP["本地 MCP Server (crates/nbt-mcp · stdio 8 只读工具)"]
        DB[("单目录本地存储\napp.sqlite (WAL · FTS5 · 向量 · 指标 · Matrix · Diff · 会话)\npdfs/ (历年年报归档)")]
    end

    CNINFO["公开信披与行情源 (巨潮资讯等)"]
    API["用户自行配置的正规付费 API\nDeepSeek / Gemini / OpenAI 兼容"]
    External["外部 AI 客户端\nAntigravity / Claude Code / Codex"]

    UI <-->|"Tauri IPC + 实时事件流"| Core
    Core <--> DB
    Core <-->|"按需拉取 + 本地缓存降级"| CNINFO
    LLM <-->|"HTTPS (JSON / Tool-Calling)"| API
    MCP <-->|"只读查询"| DB
    MCP <-->|"本地 stdio MCP"| External
```

### 核心数据表概览（SQLite `app.sqlite`）

所有数据保存在单个本地 SQLite 数据库（开启 `WAL` 模式）与同级 `pdfs/` 目录中：
- **行情与事件**：`companies`、`valuation_daily`、`dividend_events`、`major_events`
- **年报解析与混合检索**：`reports`、`report_sections`、`report_chunks`、`report_chunks_fts`（FTS5 全文索引）、`chunk_embeddings`（384 维量化语义向量）
- **结构化财务台账**：`financial_metrics`（含 `fiscal_year` / `report_year` 重述维度与 `human_verified` 人工锁定标记）
- **Phase 2 深度投研**：`matrix_templates`、`matrix_runs`、`matrix_cells`、`promise_audits`
- **内置只读智能体与设置**：`agent_sessions`、`agent_messages`（含 `prompt_tokens` / `cached_tokens` 缓存遥测与 `/compact` 摘要锚点）、`playbooks`、`app_settings`、`qa_history`

---

## 技术栈与目录结构

- **桌面宿主与核心**：Rust (Edition 2021)、Tauri v2、`rusqlite` (bundled SQLite + FTS5)、`pdfium-render`、`ort` (ONNX Runtime + Windows DirectML GPU 加速)、`jieba-rs`、`rust_xlsxwriter`、`tokio`、`reqwest`
- **前端界面**：React 19、TypeScript 5、Tailwind CSS v4、Radix UI、Motion（纯 GPU 合成 + 原生 View Transitions + 静止零重绘纪律）、Recharts、`pdfjs-dist`、Sonner
- **本地 MCP Server**：独立 Rust 二进制 `nianbaotong-mcp`（JSON-RPC 2.0 over stdio）

```text
├── crates/
│   ├── nbt-core/                 # 纯 Rust 投研核心引擎库
│   │   ├── src/
│   │   │   ├── agent/            # 内置纯只读投研智能体 (AGENT_SKILL.md + 8 只读工具 + 循环)
│   │   │   ├── db/               # SQLite Schema、幂等迁移、设置与种子数据
│   │   │   ├── diff/             # 同章节红绿 Diff 与管理层「画饼核验」引擎
│   │   │   ├── export/           # 带公式 .xlsx 导出与 .finpack 跨机知识包
│   │   │   ├── llm/              # 付费 API 代理、Tool-Calling、缓存统计、429 退避与熔断
│   │   │   ├── market/           # 巨潮资讯定期报告/重大事件、估值分位与股息率计算
│   │   │   ├── matrix/           # Hebbia 式 Matrix 矩阵研究引擎与双表 .xlsx 导出
│   │   │   ├── metrics/          # L1/L2/L3 财务指标抽取与会计勾稽校验
│   │   │   ├── pdf/              # PDFium 解析、章节目录识别、噪音过滤与报表页定位
│   │   │   └── rag/              # jieba-rs FTS5、DirectML/CPU ONNX 向量与 RRF 混合检索
│   │   └── tests/                # Rust 单元与端到端 Mock 集成测试
│   └── nbt-mcp/                  # 独立本地只读 MCP Server (nianbaotong-mcp)
├── src-tauri/                    # Tauri v2 桌面宿主与模块化 IPC 命令
│   └── src/
│       ├── commands.rs           # 行情、研读、指标、导出、设置与更新命令
│       ├── commands_agent.rs     # 后台投研智能体命令与事件流
│       ├── commands_diff.rs      # 同章节 Diff 与画饼核验命令
│       └── commands_matrix.rs    # Matrix 受控并发命令与事件流
├── src/                          # React 19 + TypeScript 前端
│   ├── components/               # 顶栏导航、PdfBboxViewer、ResearchMarkdown、BentoCard 等
│   ├── lib/                      # Tauri IPC 封装、类型定义、引用解析与纯函数工具
│   ├── views/                    # 七大业务视图 + 设置视图
│   └── __tests__/                # Vitest 前端单元测试
├── scripts/                      # 原生资源拉取、图标生成与签名更新打包脚本
└── docs/screenshots/             # 实机界面截图
```

---

## 🚀 本地构建与运行

### 环境要求（Windows 10/11 x64）
- **Rust 工具链**：`rustup` stable（建议 1.82+）+ Visual Studio C++ Build Tools
- **Node.js**：v20+ 与 **pnpm**（`corepack enable` 或 `npm i -g pnpm`）
- **WebView2 Runtime**：Windows 11 默认内置，Windows 10 如缺失请安装 Microsoft Edge WebView2

### 1. 克隆仓库并安装前端依赖

```powershell
git clone https://github.com/springchick/annual-report-studio.git
cd annual-report-studio
pnpm install
```

### 2. 下载离线原生资源（`pdfium.dll` + 量化 ONNX 模型）

运行内置脚本自动拉取 `pdfium.dll`（约 5 MB）与 `multilingual-e5-small` INT8 量化模型（约 118 MB，下载到 `src-tauri/resources/`，该目录已配置 `.gitignore` 不会进入 Git）：

```powershell
.\scripts\fetch-assets.ps1
```

> 即使跳过 ONNX 模型，软件也会自动优雅降级为纯 `jieba-rs` FTS5 BM25 全文检索；拉齐后即可开启完整离线语义向量混合检索（Windows 自动优先尝试 DirectML GPU 加速）。

### 3. 启动本地开发模式

```powershell
pnpm tauri dev
```

启动后将自动拉起 Vite 前端热重载服务与 Rust Tauri 桌面窗口。

### 4. 编译独立 MCP Server（可选）

```powershell
cargo build --release -p nbt-mcp
```

产物位于 `target\release\nianbaotong-mcp.exe`。

---

## 环境变量与配置

本软件支持**零配置离线启动**（行情缓存、年报解析、章节目录、BM25+ONNX 混合检索、同章节红绿 Diff 均 100% 离线可用）。

如需开启 **AI 投研智能体、L2 指标深度抽取、Matrix 批量总结与画饼核验**，请在软件右上角 **⚙ 设置与 MCP** 中填入你自己的正规按量付费 API Key（支持 **DeepSeek**、**Gemini API Key** 或任意 **OpenAI 兼容接口**，默认推荐 `deepseek-flash`）。

开发态如需免手填调试，可复制 `.env.example` 为 `.env.local`（仅 `debug` 构建生效，**Release 安装包绝不读取 `.env.local`**）：

| 变量名 | 说明 | 默认值 / 示例 |
| --- | --- | --- |
| `DEEPSEEK_API_KEY` | 开发态兜底 API Key（仅 debug 构建） | `your_deepseek_api_key_here` |
| `DEEPSEEK_BASE_URL` | OpenAI 兼容接口地址 | `https://api.deepseek.com/v1` |
| `DEEPSEEK_MODEL` | 默认推理模型 | `deepseek-flash` |
| `NBT_DB_PATH` | 独立运行 `nianbaotong-mcp` 时指定 SQLite 路径 | `%LOCALAPPDATA%\com.nianbaotong.desktop\app.sqlite` |
| `NBT_UPDATER_ENDPOINT` | 构建期烘焙进客户端的默认更新清单 URL | `http://127.0.0.1:8787/latest.json` |

---

## 🔌 本地 MCP Server 接入

「年报通」内置独立的纯 Rust 只读 MCP Server（`nianbaotong-mcp`），可在软件 **⚙ 设置与 MCP** 中一键复制配置 JSON，直接接入 **Antigravity / Claude Code / Codex** 等支持 MCP 的外部客户端：

```json
{
  "mcpServers": {
    "nianbaotong": {
      "command": "C:\\Path\\To\\nianbaotong-mcp.exe",
      "args": [
        "--db",
        "C:\\Users\\<YourUser>\\AppData\\Local\\com.nianbaotong.desktop\\app.sqlite"
      ]
    }
  }
}
```

### 暴露的 8 个只读 MCP 工具

| 工具名 | 功能说明 |
| --- | --- |
| `list_companies` | 列出自选股与本地已缓存公司、最新价、PE/PB 与入库报告数 |
| `get_report_outline` | 查看报告章节目录与页码边界（明确区分 `narrative` 前七节与 `financial_report` 财务附注） |
| `get_valuation_and_dividends` | 获取 PE/PB 历史百分位、5 档估值灯、静态/TTM 股息率及公式明细 |
| `search_annual_reports` | 混合检索年报切片（默认 `scope="narrative"` 覆盖前七节正文；查附注时可切 `financial_report` / `all`） |
| `query_financial_metrics` | 查询多年度结构化财务指标台账（支持最新重述与当年初报口径、含 `human_verified` 标记） |
| `read_report_page` | 按 `report_id` 与页码精读整页解析文本块与坐标 |
| `query_matrix_runs` | 查询「矩阵研究台」的历史运行与完整单元格结论 |
| `query_promise_audits` | 查询「对比核验」中沉淀的管理层画饼核验台账与兑现状态汇总 |

---

## 🧪 测试与验证

项目包含完整的 Rust 单元测试、Mock HTTP 集成测试、PDFium/ONNX 冒烟测试、MCP stdio 端到端测试以及前端 Vitest 单测：

```powershell
# 1. Rust 全工作区测试（35 项测试覆盖 RAG/L2-L3/Matrix/Diff/Agent/MCP）
cargo test --workspace

# 2. TypeScript 严格类型检查
pnpm typecheck

# 3. 前端 Vitest 单元测试（26 项测试）
pnpm test

# 4. 前端生产构建
pnpm build
```

---

## 📦 打包发布与签名静默更新

### 构建单文件 Windows NSIS 安装包

```powershell
# 1. 确保已运行 .\scripts\fetch-assets.ps1 并编译好 nbt-mcp
cargo build --release -p nbt-mcp
Copy-Item -Force target\release\nianbaotong-mcp.exe src-tauri\resources\nianbaotong-mcp.exe

# 2. 构建 Windows NSIS 安装包
pnpm tauri build --bundles nsis
```

### 内网 / 自托管签名静默更新（minisign）

```powershell
# 首次生成 minisign 密钥对（私钥保存在 gitignored 的 .updater-keys/，公钥填入 src-tauri/tauri.conf.json）
pnpm tauri signer generate --ci -w .updater-keys\nianbaotong.key

# 一键构建、签名、生成 latest.json 并将更新源烘焙进安装包
.\scripts\publish-update.ps1 -BaseUrl "http://<YOUR_UPDATE_HOST>:8787"
```

---

## 🔒 隐私与安全边界

1. **纯本地存储，零账号上报**：所有行情缓存、年报 PDF、向量索引、财务台账与 AI 会话均保存在本机 SQLite，不上传任何第三方遥测服务器。
2. **内置智能体严格只读**：内置「AI 投研」智能体配备明确的行为守则 [`AGENT_SKILL.md`](crates/nbt-core/src/agent/AGENT_SKILL.md)，底层代码仅注册 8 个 `SELECT` 只读工具，物理上无法修改软件配置、API Key、文件或已锁定的 `human_verified` 历史财务指标。
3. **合规 API 调用**：仅直连用户自行配置的正规按量付费 API，内置 `RetryPolicy` 429 指数退避与 `CircuitBreaker` 熔断保护，绝不依赖消费级个人登录态或非官方爬虫绕过机制。
4. **免责声明**：本软件及内置 AI 分析仅用于上市公司公开信息披露的本地检索与辅助研究，**不构成任何投资建议**。所有关键数据请通过点击页码角标核对法定信披 PDF 原文。

---

## 常见问题排查

- **提示缺少 `pdfium.dll` 或离线 ONNX 模型**：请在项目根目录重新运行 `.\scripts\fetch-assets.ps1`；如网络拉取 HuggingFace 受限，可手动下载 `Xenova/multilingual-e5-small` 的 `model_quantized.onnx` 与 `tokenizer.json` 放入 `src-tauri/resources/models/multilingual-e5-small/`。
- **未配置 API Key 时能否使用？**：可以。估值分位、股息率公式拆解、巨潮年报拉取、PDF 章节目录、BM25+ONNX 混合检索、同章节红绿 Diff 全部 100% 离线可用；AI 投研与 Matrix 在无 Key 时也会安全降级为本地只读原文证据直出。
- **如何把一家公司的数据迁移到另一台电脑？**：在「设置与 MCP」点击导出 `.finpack` 知识包（打包 PDF、切片、向量、指标与人工复核锁定记录），在另一台电脑一键导入即可秒级复用。

---

## 开源协议

本项目基于 [MIT License](./LICENSE) 开源。欢迎提交 Issue 与 Pull Request！
