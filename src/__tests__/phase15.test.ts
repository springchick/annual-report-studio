import { describe, expect, it } from "vitest";
import { parseCitationTokens, resolveCitationTarget } from "../lib/citations";
import {
  computePresetYearRange,
  filterCandidatesByYearRange,
} from "../lib/report-filters";
import {
  applyApiKeyAutoDetect,
  applyProviderSwitch,
  hasEffectiveLlmConfig,
} from "../lib/settings-helpers";
import type { AppSettings, Citation, CninfoReportCandidate, ReportRecord } from "../lib/types";

function makeSettings(overrides: Partial<AppSettings> = {}): AppSettings {
  return {
    llm_provider: "none",
    llm_api_key: "",
    llm_base_url: "https://api.deepseek.com/v1",
    llm_model: "deepseek-flash",
    llm_fast_model: "deepseek-flash",
    vision_enabled: false,
    vision_provider: "",
    vision_api_key: "",
    vision_base_url: "",
    vision_model: "",
    theme: "dark",
    pdf_filter: "original",
    updater_endpoint: "",
    onboarding_completed: false,
    dev_env_fallback_active: false,
    dev_env_fallback_provider: "",
    ...overrides,
  };
}

describe("Phase 1.5 citation parser & resolver", () => {
  it("parses inline annual, semi-annual, quarterly, and bare page citations", () => {
    const segments = parseCitationTokens(
      "营收达3374.88亿元[2025年报 P21]，分红率35%[2024半年报 P12]，见[P8]。",
    );
    const citations = segments.filter((s) => s.kind === "citation").map((s) => s.token!);
    expect(citations).toHaveLength(3);
    expect(citations[0]).toMatchObject({
      fiscalYear: 2025,
      reportTypeHint: "annual",
      page: 21,
      label: "2025年报 P21",
    });
    expect(citations[1]).toMatchObject({
      fiscalYear: 2024,
      reportTypeHint: "semi_annual",
      page: 12,
      label: "2024半年报 P12",
    });
    expect(citations[2]).toMatchObject({
      fiscalYear: null,
      page: 8,
      label: "P8",
    });
  });

  it("resolves citation tokens against QA citations and local reports", () => {
    const cits: Citation[] = [
      {
        label: "2025年报 P21",
        report_id: "rep-2025",
        fiscal_year: 2025,
        page_number: 21,
        bbox: { x: 0.1, y: 0.2, w: 0.8, h: 0.1 },
        snippet: "营业收入",
      },
    ];
    const reports: ReportRecord[] = [
      {
        id: "rep-2024-semi",
        company_id: "A_SH:600036",
        market: "A_SH",
        fiscal_year: 2024,
        report_type: "semi_annual",
        title: "2024半年度报告",
        announcement_id: null,
        sha256: "abc",
        file_path: "a.pdf",
        page_count: 100,
        is_revised: false,
        parse_status: "indexed",
        error_message: null,
        indexed_at: null,
        created_at: "",
        chunk_count: 50,
      },
    ];
    const [tok1] = parseCitationTokens("[2025年报 P21]").filter((s) => s.kind === "citation");
    expect(resolveCitationTarget(tok1.token!, cits, reports, null)).toMatchObject({
      reportId: "rep-2025",
      page: 21,
      bbox: { x: 0.1, y: 0.2, w: 0.8, h: 0.1 },
    });

    const [tok2] = parseCitationTokens("[2024半年报 P15]").filter((s) => s.kind === "citation");
    expect(resolveCitationTarget(tok2.token!, cits, reports, null)).toMatchObject({
      reportId: "rep-2024-semi",
      page: 15,
      bbox: null,
    });
  });
});

describe("Phase 1.5 settings auto-detect & presets", () => {
  it("switches to deepseek/gemini automatically when entering API key with provider=none", () => {
    const ds = applyApiKeyAutoDetect(makeSettings(), "sk-123456");
    expect(ds.llm_provider).toBe("deepseek");
    expect(ds.llm_model).toBe("deepseek-flash");
    expect(ds.llm_fast_model).toBe("deepseek-flash");

    const gm = applyApiKeyAutoDetect(makeSettings(), "AIzaSy-test");
    expect(gm.llm_provider).toBe("gemini_api_key");
    expect(gm.llm_model).toBe("gemini-3.8-flash");
    expect(gm.llm_fast_model).toBe("gemini-3.8-flash");
  });

  it("fills recommended URL and model on provider switch", () => {
    const gm = applyProviderSwitch(makeSettings({ llm_provider: "deepseek" }), "gemini_api_key");
    expect(gm.llm_base_url).toBe("https://generativelanguage.googleapis.com/v1beta");
    expect(gm.llm_model).toBe("gemini-3.8-flash");

    const ds = applyProviderSwitch(gm, "deepseek");
    expect(ds.llm_base_url).toBe("https://api.deepseek.com/v1");
    expect(ds.llm_model).toBe("deepseek-flash");
  });

  it("treats dev env fallback as effective LLM config", () => {
    expect(hasEffectiveLlmConfig(makeSettings())).toBe(false);
    expect(hasEffectiveLlmConfig(makeSettings({ dev_env_fallback_active: true }))).toBe(true);
    expect(
      hasEffectiveLlmConfig(makeSettings({ llm_provider: "deepseek", llm_api_key: "sk-x" })),
    ).toBe(true);
  });
});

describe("Phase 1.5 periodic report year filters", () => {
  const cands: CninfoReportCandidate[] = [2025, 2024, 2023, 2022, 2021, 2019].map((y) => ({
    announcement_id: String(y),
    title: `${y}年年度报告`,
    fiscal_year: y,
    report_type: "annual",
    adjunct_url: "",
    download_url: "",
    announced_at: `${y + 1}-03-28`,
    is_revised: false,
    already_downloaded: false,
    local_report_id: null,
  }));

  it("computes preset year ranges and filters candidates accurately", () => {
    const yrs = cands.map((c) => c.fiscal_year);
    const r3 = computePresetYearRange("3y", yrs);
    expect(r3).toEqual({ startYear: 2023, endYear: 2025 });
    expect(filterCandidatesByYearRange(cands, r3.startYear, r3.endYear).map((c) => c.fiscal_year)).toEqual([
      2025, 2024, 2023,
    ]);

    const r5 = computePresetYearRange("5y", yrs);
    expect(r5).toEqual({ startYear: 2021, endYear: 2025 });
    expect(filterCandidatesByYearRange(cands, r5.startYear, r5.endYear)).toHaveLength(5);

    const rAll = computePresetYearRange("all", yrs);
    expect(filterCandidatesByYearRange(cands, rAll.startYear, rAll.endYear)).toHaveLength(6);
  });
});
