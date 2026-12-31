import { describe, expect, it } from "vitest";
import { clampSplitPct } from "@/components/shared/ResizableSplitPane";

describe("ResizableSplitPane helpers", () => {
  it("clamps split percentages safely within min and max bounds", () => {
    expect(clampSplitPct(10, 24, 70)).toBe(24);
    expect(clampSplitPct(88, 24, 70)).toBe(70);
    expect(clampSplitPct(42.36, 24, 70)).toBe(42.4);
    expect(clampSplitPct(Number.NaN, 24, 70)).toBe(47);
  });
});
