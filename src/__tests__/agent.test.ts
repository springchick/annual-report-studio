import { describe, expect, it } from "vitest";
import {
  buildSlashCommands,
  buildSuggestedPrompts,
  filterSlashCommands,
  findCitationForToken,
  formatCacheHitSummary,
  formatToolArgumentsBrief,
  getAgentToolMeta,
  getSessionStatusMeta,
  mergeToolTrace,
} from "@/lib/agent-utils";
import type { AgentToolCallTrace, Citation } from "@/lib/types";

describe("agent-utils", () => {
  it("maps known read-only tool names to Chinese metadata", () => {
    const m1 = getAgentToolMeta("search_annual_reports");
    expect(m1.label).toBe("检索年报原文切片");
    expect(m1.category).toBe("检索");

    const unknown = getAgentToolMeta("custom_tool");
    expect(unknown.label).toBe("custom_tool");
  });

  it("formats tool arguments compactly and handles invalid JSON", () => {
    expect(
      formatToolArgumentsBrief(JSON.stringify({ code: "600036", scope: "narrative" })),
    ).toBe("code=600036 · scope=narrative");
    expect(formatToolArgumentsBrief("{}")).toBe("默认参数");
    expect(formatToolArgumentsBrief("not-json")).toBe("not-json");
  });

  it("merges running -> ok tool traces in place by call_id", () => {
    const running: AgentToolCallTrace = {
      call_id: "c1",
      tool_name: "get_report_outline",
      arguments_json: "{}",
      status: "running",
      elapsed_ms: 0,
      result_summary: "查询中",
    };
    const done: AgentToolCallTrace = {
      ...running,
      status: "ok",
      elapsed_ms: 12,
      result_summary: "返回 1 份报告",
    };
    const afterStart = mergeToolTrace([], running);
    expect(afterStart).toHaveLength(1);
    expect(afterStart[0].status).toBe("running");

    const afterFinish = mergeToolTrace(afterStart, done);
    expect(afterFinish).toHaveLength(1);
    expect(afterFinish[0].status).toBe("ok");
    expect(afterFinish[0].elapsed_ms).toBe(12);
  });

  it("resolves citations by year+page and builds mode-specific prompts", () => {
    const cits: Citation[] = [
      {
        label: "2025年报 P22",
        report_id: "rep-2025",
        fiscal_year: 2025,
        page_number: 22,
        bbox: { x: 0.1, y: 0.2, w: 0.8, h: 0.1 },
        snippet: "分红率35%",
      },
    ];
    expect(findCitationForToken(2025, 22, cits)?.report_id).toBe("rep-2025");
    expect(findCitationForToken(2024, 99, cits)).toBeNull();

    const compPrompts = buildSuggestedPrompts("招商银行", "company");
    expect(compPrompts[0]).toContain("招商银行");
    const globalPrompts = buildSuggestedPrompts("招商银行", "global");
    expect(globalPrompts[0]).toContain("自选股");
    expect(getSessionStatusMeta("running").label).toBe("分析中");
  });

  it("filters slash commands and formats prefix cache hit telemetry", () => {
    const cmds = buildSlashCommands([
      { slug: "first_three_chapters", name: "前三章年报全景点评", description: "极速精读" },
    ]);
    expect(filterSlashCommands("/", cmds).length).toBeGreaterThanOrEqual(5);
    expect(filterSlashCommands("/com", cmds).map((c) => c.cmd)).toContain("/compact");
    expect(filterSlashCommands("/前三", cmds).map((c) => c.actionId)).toContain(
      "first_three_chapters",
    );
    expect(filterSlashCommands("普通提问", cmds)).toHaveLength(0);

    const hit = formatCacheHitSummary(5000, 4100);
    expect(hit?.hit).toBe(true);
    expect(hit?.pct).toBe(82);
    expect(hit?.text).toContain("82%");

    const cold = formatCacheHitSummary(1200, 0);
    expect(cold?.hit).toBe(false);
    expect(cold?.text).toContain("冷启动");
    expect(formatCacheHitSummary(0, 0)).toBeNull();
  });
});
