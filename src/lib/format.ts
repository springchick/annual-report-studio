import { clsx, type ClassValue } from "clsx";
import { twMerge } from "tailwind-merge";

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

export function formatNum(v: number | null | undefined, digits = 2): string {
  if (v === null || v === undefined || !Number.isFinite(v)) return "--";
  return v.toLocaleString("zh-CN", {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  });
}

export function formatPct(v: number | null | undefined, digits = 2): string {
  if (v === null || v === undefined || !Number.isFinite(v)) return "--";
  return `${v.toFixed(digits)}%`;
}

export function formatMarketCap(v: number | null | undefined): string {
  if (v === null || v === undefined || !Number.isFinite(v) || v <= 0) return "--";
  if (v >= 1e12) return `${(v / 1e12).toFixed(2)} 万亿`;
  if (v >= 1e8) return `${(v / 1e8).toFixed(1)} 亿`;
  return `${(v / 1e4).toFixed(0)} 万`;
}

export function formatMoneyUnit(v: number | null | undefined, unit: string): string {
  if (v === null || v === undefined || !Number.isFinite(v)) return "--";
  if (unit === "元" && Math.abs(v) >= 1e8) {
    return `${(v / 1e8).toFixed(2)} 亿`;
  }
  if (unit === "元" && Math.abs(v) >= 1e4) {
    return `${(v / 1e4).toFixed(2)} 万`;
  }
  return formatNum(v, 2);
}

export function lightMeta(light: string): { label: string; colorClass: string; bgClass: string } {
  switch (light) {
    case "extreme_undervalued":
      return {
        label: "极度低估",
        colorClass: "text-[var(--status-safe)]",
        bgClass: "bg-[var(--status-safe-soft)] border-[var(--status-safe)]/30",
      };
    case "undervalued":
      return {
        label: "低估",
        colorClass: "text-[var(--status-asset)]",
        bgClass: "bg-[var(--status-asset-soft)] border-[var(--status-asset)]/30",
      };
    case "fair":
      return {
        label: "正常",
        colorClass: "text-[var(--fg-secondary)]",
        bgClass: "bg-[var(--bg-surface-2)] border-[var(--border-strong)]",
      };
    case "overvalued":
      return {
        label: "高估",
        colorClass: "text-[var(--status-warn)]",
        bgClass: "bg-[var(--status-warn-soft)] border-[var(--status-warn)]/30",
      };
    case "extreme_overvalued":
      return {
        label: "极度高估",
        colorClass: "text-[var(--status-danger)]",
        bgClass: "bg-[var(--status-danger-soft)] border-[var(--status-danger)]/30",
      };
    default:
      return {
        label: "待拉取",
        colorClass: "text-[var(--fg-muted)]",
        bgClass: "bg-[var(--bg-surface-2)] border-[var(--border-subtle)]",
      };
  }
}
