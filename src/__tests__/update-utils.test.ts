import { describe, expect, it } from "vitest";
import {
  formatDownloadBytes,
  formatUpdatePubDate,
  parseReleaseNotes,
} from "@/lib/update-utils";

describe("update-utils", () => {
  it("parses multi-line bullet release notes with headline", () => {
    const raw = [
      "年报通 v0.3.3：",
      "- 无边框一体化标题栏：融合窗口拖拽与控制按钮",
      "- 跨屏幕自适应 UI 缩放：随窗口尺寸平滑缩放",
      "• 启动更新弹窗：支持立即更新与稍后提醒",
    ].join("\n");

    const parsed = parseReleaseNotes(raw);
    expect(parsed.headline).toBe("年报通 v0.3.3");
    expect(parsed.items).toEqual([
      "无边框一体化标题栏：融合窗口拖拽与控制按钮",
      "跨屏幕自适应 UI 缩放：随窗口尺寸平滑缩放",
      "启动更新弹窗：支持立即更新与稍后提醒",
    ]);
  });

  it("parses single-line semicolon-delimited Chinese release notes", () => {
    const parsed = parseReleaseNotes(
      "年报通 v0.3.3：无边框一体化顶栏；窗口自适应缩放；启动弹出更新内容提示",
    );
    expect(parsed.headline).toBe("年报通 v0.3.3");
    expect(parsed.items).toEqual([
      "无边框一体化顶栏",
      "窗口自适应缩放",
      "启动弹出更新内容提示",
    ]);
  });

  it("handles empty or plain single-sentence release notes", () => {
    expect(parseReleaseNotes("")).toEqual({ headline: null, items: [] });
    expect(parseReleaseNotes("常规体验优化与问题修复")).toEqual({
      headline: null,
      items: ["常规体验优化与问题修复"],
    });
  });

  it("formats download bytes and valid publication dates cleanly", () => {
    expect(formatDownloadBytes(512)).toBe("512 B");
    expect(formatDownloadBytes(24 * 1024)).toBe("24 KB");
    expect(formatDownloadBytes(18.5 * 1024 * 1024)).toBe("18.5 MB");
    expect(formatDownloadBytes(null)).toBe("");

    const formatted = formatUpdatePubDate("2026-12-31T01:00:00Z");
    expect(formatted).toMatch(/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}$/);
    expect(formatUpdatePubDate(null)).toBeNull();
  });
});
