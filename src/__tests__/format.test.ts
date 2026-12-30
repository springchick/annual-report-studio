import { describe, expect, it } from "vitest";
import { formatMarketCap, formatMoneyUnit, formatPct, lightMeta } from "../lib/format";

describe("format utilities", () => {
  it("formats market cap cleanly in Chinese units", () => {
    expect(formatMarketCap(1.96e12)).toBe("1.96 万亿");
    expect(formatMarketCap(3.5e10)).toBe("350.0 亿");
    expect(formatMarketCap(null)).toBe("--");
  });

  it("formats percentages and money units", () => {
    expect(formatPct(3.456)).toBe("3.46%");
    expect(formatMoneyUnit(170800000000, "元")).toBe("1708.00 亿");
    expect(formatMoneyUnit(68.25, "元/股")).toBe("68.25");
  });

  it("maps 5-tier valuation light labels", () => {
    expect(lightMeta("extreme_undervalued").label).toBe("极度低估");
    expect(lightMeta("undervalued").label).toBe("低估");
    expect(lightMeta("fair").label).toBe("正常");
    expect(lightMeta("overvalued").label).toBe("高估");
    expect(lightMeta("extreme_overvalued").label).toBe("极度高估");
  });
});
