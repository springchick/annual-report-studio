import type { AgentSession, AgentToolCallTrace, Citation } from "./types";

export interface ToolDisplayMeta {
  name: string;
  label: string;
  category: string;
}

const TOOL_LABELS: Record<string, ToolDisplayMeta> = {
  list_companies: { name: "list_companies", label: "查询自选与公司列表", category: "总览" },
  get_report_outline: { name: "get_report_outline", label: "读取年报章节目录", category: "目录" },
  get_valuation_and_dividends: {
    name: "get_valuation_and_dividends",
    label: "核查估值分位与股息率",
    category: "估值",
  },
  search_annual_reports: {
    name: "search_annual_reports",
    label: "检索年报原文切片",
    category: "检索",
  },
  query_financial_metrics: {
    name: "query_financial_metrics",
    label: "核对结构化财务台账",
    category: "指标",
  },
  read_report_page: { name: "read_report_page", label: "精读年报指定原页", category: "原页" },
  query_matrix_runs: { name: "query_matrix_runs", label: "复用 Matrix 矩阵结论", category: "矩阵" },
  query_promise_audits: {
    name: "query_promise_audits",
    label: "核查管理层画饼台账",
    category: "核验",
  },
};

export function getAgentToolMeta(toolName: string): ToolDisplayMeta {
  return (
    TOOL_LABELS[toolName] ?? {
      name: toolName,
      label: toolName,
      category: "只读",
    }
  );
}

export function formatToolArgumentsBrief(argumentsJson: string): string {
  try {
    const parsed = JSON.parse(argumentsJson) as Record<string, unknown>;
    const pairs = Object.entries(parsed)
      .filter(([, v]) => v !== null && v !== undefined && String(v).trim() !== "")
      .slice(0, 4)
      .map(([k, v]) => {
        const val = typeof v === "string" ? v : JSON.stringify(v);
        const clipped = val.length > 26 ? `${val.slice(0, 26)}…` : val;
        return `${k}=${clipped}`;
      });
    return pairs.length > 0 ? pairs.join(" · ") : "默认参数";
  } catch {
    return argumentsJson.slice(0, 60) || "默认参数";
  }
}

export function getSessionStatusMeta(status: AgentSession["status"]): {
  label: string;
  colorClass: string;
  dotClass: string;
} {
  switch (status) {
    case "running":
      return {
        label: "分析中",
        colorClass: "text-[var(--status-safe)]",
        dotClass: "bg-[var(--status-safe)]",
      };
    case "cancelled":
      return {
        label: "已停止",
        colorClass: "text-[var(--status-warn)]",
        dotClass: "bg-[var(--status-warn)]",
      };
    case "failed":
      return {
        label: "异常",
        colorClass: "text-[var(--status-danger)]",
        dotClass: "bg-[var(--status-danger)]",
      };
    default:
      return {
        label: "就绪",
        colorClass: "text-[var(--fg-muted)]",
        dotClass: "bg-[var(--fg-muted)]/60",
      };
  }
}

export function mergeToolTrace(
  existing: AgentToolCallTrace[],
  incoming: AgentToolCallTrace,
): AgentToolCallTrace[] {
  const idx = existing.findIndex((t) => t.call_id === incoming.call_id);
  if (idx >= 0) {
    const next = existing.slice();
    next[idx] = incoming;
    return next;
  }
  return [...existing, incoming];
}

export function findCitationForToken(
  year: number | null,
  page: number,
  citations: Citation[],
): Citation | null {
  if (year !== null) {
    const exact = citations.find((c) => c.fiscal_year === year && c.page_number === page);
    if (exact) return exact;
  }
  const byPage = citations.find((c) => c.page_number === page);
  return byPage ?? null;
}

export function buildSuggestedPrompts(companyName: string | null, scopeMode: "company" | "global"): string[] {
  if (scopeMode === "global") {
    return [
      "对比自选股中所有已入库公司的估值百分位与静态/TTM 股息率，按红利性价比排序",
      "汇总自选股里最近一次 Matrix 矩阵研究和画饼核验中发现的核心风险点",
      "横向比较自选公司最近一年的营收增速、净现比与资本开支强度",
    ];
  }
  const name = companyName || "当前公司";
  return [
    `结合已入库年报、财务指标台账与估值分位，给 ${name} 出一份核心基本面体检摘要`,
    `核查 ${name} 最新年报中管理层提及的核心经营风险与分红承诺，并标注原页出处`,
    `对比 ${name} 的静态股息率与自由现金流覆盖情况，评估高股息是否可持续`,
  ];
}

export interface SlashCommandItem {
  cmd: string;
  label: string;
  description: string;
  kind: "builtin" | "skill";
  actionId: string;
}

export function buildSlashCommands(
  playbooks: { slug: string; name: string; description: string }[],
): SlashCommandItem[] {
  const skillShortcuts: Record<string, string> = {
    first_three_chapters: "/前三章",
    three_statements_cashflow: "/现金流",
    dividend_fcf_coverage: "/分红",
    footnotes_red_flags: "/附注暗雷",
  };
  const skills: SlashCommandItem[] = playbooks.map((pb) => ({
    cmd: skillShortcuts[pb.slug] ?? `/${pb.slug}`,
    label: pb.name,
    description: pb.description,
    kind: "skill",
    actionId: pb.slug,
  }));
  const builtins: SlashCommandItem[] = [
    {
      cmd: "/compact",
      label: "压缩历史上下文",
      description: "将当前长会话提炼为冻结摘要锚点，降低 Token 成本并保持前缀缓存命中",
      kind: "builtin",
      actionId: "compact",
    },
    {
      cmd: "/export",
      label: "导出研报 Markdown",
      description: "将当前会话的提问、只读工具轨迹与带页码结论导出为 .md 文件",
      kind: "builtin",
      actionId: "export",
    },
    {
      cmd: "/clear",
      label: "开启新会话",
      description: "保留当前历史在左侧，立即新建一段干净的投研对话",
      kind: "builtin",
      actionId: "clear",
    },
    {
      cmd: "/skill",
      label: "查看 AGENT_SKILL.md",
      description: "查看内置智能体的纯只读能力清单与硬性安全禁止边界",
      kind: "builtin",
      actionId: "skill_doc",
    },
  ];
  return [...skills, ...builtins];
}

export function filterSlashCommands(
  input: string,
  commands: SlashCommandItem[],
): SlashCommandItem[] {
  const trimmed = input.trimStart();
  if (!trimmed.startsWith("/")) return [];
  const token = trimmed.split(/\s+/)[0].toLowerCase();
  if (token === "/") return commands;
  return commands.filter(
    (c) =>
      c.cmd.toLowerCase().includes(token) ||
      c.label.toLowerCase().includes(token.slice(1)) ||
      c.actionId.toLowerCase().includes(token.slice(1)),
  );
}

export function formatTokenCompact(n: number): string {
  if (n >= 10000) return `${(n / 1000).toFixed(1)}k`;
  if (n >= 1000) return `${(n / 1000).toFixed(2)}k`;
  return String(n);
}

export function formatCacheHitSummary(
  promptTokens: number,
  cachedTokens: number,
): { pct: number; text: string; hit: boolean } | null {
  if (!promptTokens || promptTokens <= 0) return null;
  const pct = Math.min(100, Math.round((cachedTokens / promptTokens) * 100));
  if (cachedTokens > 0) {
    return {
      pct,
      hit: true,
      text: `缓存命中 ${pct}% (${formatTokenCompact(cachedTokens)}/${formatTokenCompact(promptTokens)})`,
    };
  }
  return {
    pct: 0,
    hit: false,
    text: `冷启动 ${formatTokenCompact(promptTokens)} tok`,
  };
}
