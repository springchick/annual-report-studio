export interface ParsedReleaseNotes {
  headline: string | null;
  items: string[];
}

/**
 * Parse update release notes into a clean optional headline + bullet items.
 * Handles newline-separated markdown bullets, numbered lists, or single-line
 * Chinese semicolon-delimited release notes like:
 * "年报通 v0.3.3：无边框一体化顶栏；自适应窗口缩放；启动更新弹窗"
 */
export function parseReleaseNotes(raw: string | null | undefined): ParsedReleaseNotes {
  const trimmed = (raw ?? "").trim();
  if (!trimmed) {
    return { headline: null, items: [] };
  }

  const lines = trimmed
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);

  if (lines.length > 1) {
    let headline: string | null = null;
    const items: string[] = [];

    for (const line of lines) {
      const stripped = line.replace(/^([-*•▪◦]|\d+[.)、])\s*/, "").trim();
      const isBullet = stripped !== line;
      if (!isBullet && !headline && items.length === 0) {
        headline = line.replace(/[：:]\s*$/, "");
      } else if (stripped) {
        items.push(stripped);
      }
    }

    return { headline, items };
  }

  // Single-line release notes: split optional "标题：要点1；要点2"
  const single = lines[0];
  let headline: string | null = null;
  let body = single;

  const colonMatch = single.match(/^([^：:]{2,36})[：:]\s*(.+)$/);
  if (colonMatch) {
    headline = colonMatch[1].trim();
    body = colonMatch[2].trim();
  }

  const segments = body
    .split(/[；;]+/)
    .map((seg) => seg.replace(/^([-*•▪◦]|\d+[.)、])\s*/, "").trim())
    .filter(Boolean);

  if (segments.length > 1) {
    return { headline, items: segments };
  }

  return {
    headline: null,
    items: [single],
  };
}

/** Format ISO publication date (e.g. 2026-12-31T01:00:00Z) for UI display. */
export function formatUpdatePubDate(pubDate: string | null | undefined): string | null {
  if (!pubDate?.trim()) return null;
  const d = new Date(pubDate);
  if (Number.isNaN(d.getTime())) return pubDate.trim();
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  return `${y}-${m}-${day} ${hh}:${mm}`;
}

export function formatDownloadBytes(bytes: number | null | undefined): string {
  if (typeof bytes !== "number" || !Number.isFinite(bytes) || bytes < 0) return "";
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${bytes} B`;
}
