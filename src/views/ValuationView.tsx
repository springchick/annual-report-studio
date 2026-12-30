import * as React from "react";
import {
  CartesianGrid,
  Line,
  LineChart,
  ReferenceLine,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import { ChevronDown, ChevronUp, RefreshCw } from "lucide-react";
import { toast } from "sonner";
import { BentoCard } from "@/components/shared/BentoCard";
import { cn, formatMarketCap, formatNum, formatPct, lightMeta } from "@/lib/format";
import { apiGetValuationDashboard, apiRefreshMarketData } from "@/lib/tauri";
import type { Company, DividendFormulaBreakdown, ValuationDashboard } from "@/lib/types";

interface ValuationViewProps {
  company: Company | null;
}

function DividendCard({
  title,
  badge,
  accentClass,
  breakdown,
}: {
  title: string;
  badge: string;
  accentClass: string;
  breakdown: DividendFormulaBreakdown;
}) {
  const [expanded, setExpanded] = React.useState(true);
  return (
    <BentoCard padding="md" className="space-y-3">
      <div className="flex items-start justify-between">
        <div>
          <span className="rounded-full border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2 py-0.5 text-[10px] font-medium text-[var(--fg-secondary)]">
            {badge}
          </span>
          <h3 className="mt-2 text-sm font-medium text-[var(--fg-secondary)]">{title}</h3>
        </div>
        <div className={cn("font-mono text-3xl font-semibold tabular-nums", accentClass)}>
          {formatPct(breakdown.yield_pct)}
        </div>
      </div>

      <div className="rounded-[10px] border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-3 py-2 text-xs text-[var(--fg-secondary)] font-mono">
        {breakdown.formula_text}
      </div>

      <button
        type="button"
        onClick={() => setExpanded((v) => !v)}
        className="flex w-full items-center justify-between text-xs text-[var(--fg-muted)] hover:text-[var(--fg-primary)]"
      >
        <span>
          公式与分子分母明细（计入 {breakdown.included_events.length} 笔 · {breakdown.window_label}）
        </span>
        {expanded ? <ChevronUp className="h-3.5 w-3.5" /> : <ChevronDown className="h-3.5 w-3.5" />}
      </button>

      {expanded && (
        <div className="overflow-auto rounded-[10px] border border-[var(--border-subtle)]">
          <table className="w-full text-left text-xs">
            <thead className="bg-[var(--bg-surface-2)] text-[11px] text-[var(--fg-muted)]">
              <tr>
                <th className="px-2.5 py-1.5 font-medium">报告期</th>
                <th className="px-2.5 py-1.5 font-medium">分红方案</th>
                <th className="px-2.5 py-1.5 font-medium text-right">每股(元)</th>
                <th className="px-2.5 py-1.5 font-medium">除权除息日</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-[var(--border-subtle)]">
              {breakdown.included_events.length === 0 ? (
                <tr>
                  <td colSpan={4} className="px-2.5 py-3 text-center text-[var(--fg-muted)]">
                    当前口径下无已实施现金分红记录
                  </td>
                </tr>
              ) : (
                breakdown.included_events.map((ev) => (
                  <tr key={ev.id}>
                    <td className="px-2.5 py-1.5 font-mono tabular-nums text-[var(--fg-secondary)]">
                      {ev.report_date}
                    </td>
                    <td className="px-2.5 py-1.5 text-[var(--fg-primary)]">{ev.plan_profile}</td>
                    <td className="px-2.5 py-1.5 text-right font-mono tabular-nums text-[var(--status-safe)]">
                      {formatNum(ev.per_share_rmb, 4)}
                    </td>
                    <td className="px-2.5 py-1.5 font-mono tabular-nums text-[var(--fg-muted)]">
                      {ev.ex_dividend_date || "待定"}
                    </td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </div>
      )}
    </BentoCard>
  );
}

export function ValuationView({ company }: ValuationViewProps) {
  const [windowKey, setWindowKey] = React.useState<"3y" | "5y" | "10y" | "all">("5y");
  const [period, setPeriod] = React.useState<"day" | "week" | "month" | "quarter" | "year">("month");
  const [dashboard, setDashboard] = React.useState<ValuationDashboard | null>(null);
  const [loading, setLoading] = React.useState(false);

  const load = React.useCallback(async () => {
    if (!company) return;
    setLoading(true);
    try {
      const data = await apiGetValuationDashboard(company.id, windowKey, period);
      setDashboard(data);
    } catch (e) {
      toast.error(`加载估值数据失败：${String(e)}`);
    } finally {
      setLoading(false);
    }
  }, [company, windowKey, period]);

  React.useEffect(() => {
    void load();
  }, [load]);

  const handleRefresh = async () => {
    if (!company) return;
    setLoading(true);
    const toastId = `val-refresh-${company.id}`;
    toast.loading(`正在刷新 ${company.name} 估值与分红…`, {
      id: toastId,
      description: "阶段：拉取实时行情 / PE-PB 历史曲线 / 现金分红方案 / 巨潮公告",
      duration: Infinity,
    });
    try {
      const res = await apiRefreshMarketData(company.id);
      toast.success(`${company.name} 估值数据已更新`, {
        id: toastId,
        description: `估值 ${res.valuation_rows_saved} 条 · 分红 ${res.dividend_rows_saved} 条 · 新公告 ${res.new_events_saved} 条`,
        duration: 4000,
      });
      await load();
    } catch (e) {
      toast.error(String(e), { id: toastId, duration: 6000 });
      setLoading(false);
    }
  };

  if (!company) {
    return (
      <BentoCard padding="lg" className="text-center text-sm text-[var(--fg-muted)]">
        请先在「自选与总览」中选择或添加一家 A 股公司。
      </BentoCard>
    );
  }

  const peMeta = lightMeta(dashboard?.pe_summary.light ?? "unknown");
  const pbMeta = lightMeta(dashboard?.pb_summary.light ?? "unknown");

  return (
    <div className="space-y-5">
      {/* Header Controls */}
      <BentoCard padding="md" className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <div className="flex items-center gap-2.5">
            <h1 className="text-lg font-semibold text-[var(--fg-primary)]">{company.name}</h1>
            <span className="font-mono text-sm text-[var(--status-safe)] tabular-nums">
              {company.code}
            </span>
            <span className="text-xs text-[var(--fg-muted)]">
              总市值 {formatMarketCap(dashboard?.company.total_market_cap ?? company.total_market_cap)}
            </span>
          </div>
          <p className="mt-0.5 text-xs text-[var(--fg-muted)]">
            理杏仁式 PE-TTM / PB-MRQ 历史百分位与透明股息率公式拆解 · 截止 {dashboard?.as_of_date ?? "--"}
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="flex rounded-[10px] border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-0.5 text-xs">
            {(
              [
                { id: "3y", label: "3年" },
                { id: "5y", label: "5年" },
                { id: "10y", label: "10年" },
                { id: "all", label: "全部" },
              ] as const
            ).map((w) => (
              <button
                key={w.id}
                type="button"
                onClick={() => setWindowKey(w.id)}
                className={cn(
                  "rounded-md px-2.5 py-1 transition-colors",
                  windowKey === w.id
                    ? "bg-[var(--bg-surface-2)] font-medium text-[var(--fg-primary)]"
                    : "text-[var(--fg-muted)] hover:text-[var(--fg-primary)]",
                )}
              >
                {w.label}
              </button>
            ))}
          </div>

          <div className="flex rounded-[10px] border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-0.5 text-xs">
            {(
              [
                { id: "day", label: "日" },
                { id: "week", label: "周" },
                { id: "month", label: "月" },
                { id: "quarter", label: "季" },
                { id: "year", label: "年" },
              ] as const
            ).map((p) => (
              <button
                key={p.id}
                type="button"
                onClick={() => setPeriod(p.id)}
                className={cn(
                  "rounded-md px-2 py-1 transition-colors",
                  period === p.id
                    ? "bg-[var(--bg-surface-2)] font-medium text-[var(--fg-primary)]"
                    : "text-[var(--fg-muted)] hover:text-[var(--fg-primary)]",
                )}
              >
                {p.label}
              </button>
            ))}
          </div>

          <button
            type="button"
            disabled={loading}
            onClick={handleRefresh}
            className="inline-flex h-8 items-center gap-1.5 rounded-[10px] border border-[var(--border-strong)] bg-[var(--bg-surface-2)] px-3 text-xs font-medium text-[var(--fg-primary)] hover:bg-[var(--bg-surface-elevated)] disabled:opacity-50"
          >
            <RefreshCw className="h-3.5 w-3.5" />
            <span>刷新</span>
          </button>
        </div>
      </BentoCard>

      {/* Dividend Cards */}
      {dashboard && (
        <div className="grid grid-cols-1 gap-5 lg:grid-cols-2">
          <DividendCard
            title="静态股息率（最近完整财年）"
            badge="Static Yield"
            accentClass="text-[var(--status-safe)]"
            breakdown={dashboard.static_dividend}
          />
          <DividendCard
            title="TTM 股息率（近 12 个月已除权）"
            badge="TTM Yield"
            accentClass="text-[var(--status-asset)]"
            breakdown={dashboard.ttm_dividend}
          />
        </div>
      )}

      {/* PE-TTM & PB-MRQ Charts */}
      <div className="grid grid-cols-1 gap-5 lg:grid-cols-2">
        <BentoCard padding="md" className="space-y-3">
          <div className="flex items-center justify-between">
            <div>
              <h2 className="text-sm font-medium text-[var(--fg-secondary)]">PE-TTM 估值走势与分位带</h2>
              <div className="mt-1 flex items-baseline gap-2.5">
                <span className="font-mono text-2xl font-semibold text-[var(--fg-primary)] tabular-nums">
                  {formatNum(dashboard?.pe_summary.current)}
                </span>
                <span className="font-mono text-xs text-[var(--fg-muted)] tabular-nums">
                  分位 {formatPct(dashboard?.pe_summary.percentile, 1)}
                </span>
              </div>
            </div>
            <span className={cn("rounded-full border px-2.5 py-0.5 text-xs font-medium", peMeta.colorClass, peMeta.bgClass)}>
              {peMeta.label}
            </span>
          </div>
          <div className="h-[260px] w-full">
            <ResponsiveContainer width="100%" height="100%">
              <LineChart data={dashboard?.series ?? []}>
                <CartesianGrid strokeDasharray="3 3" stroke="rgba(161,161,170,0.14)" />
                <XAxis dataKey="trade_date" tick={{ fontSize: 10, fill: "#71717a" }} minTickGap={30} />
                <YAxis tick={{ fontSize: 10, fill: "#71717a" }} width={42} domain={["auto", "auto"]} />
                <Tooltip
                  contentStyle={{
                    background: "var(--bg-surface-elevated)",
                    border: "1px solid var(--border-strong)",
                    borderRadius: 10,
                    fontSize: 12,
                  }}
                />
                {dashboard?.pe_summary.bands && (
                  <>
                    <ReferenceLine y={dashboard.pe_summary.bands.p10} stroke="#34d399" strokeDasharray="4 4" label={{ value: "10%", fill: "#34d399", fontSize: 10 }} />
                    <ReferenceLine y={dashboard.pe_summary.bands.p50} stroke="#a1a1aa" strokeDasharray="4 4" label={{ value: "50%", fill: "#a1a1aa", fontSize: 10 }} />
                    <ReferenceLine y={dashboard.pe_summary.bands.p90} stroke="#fb7185" strokeDasharray="4 4" label={{ value: "90%", fill: "#fb7185", fontSize: 10 }} />
                  </>
                )}
                <Line type="monotone" dataKey="pe_ttm" name="PE-TTM" stroke="#34d399" strokeWidth={2} dot={false} />
              </LineChart>
            </ResponsiveContainer>
          </div>
        </BentoCard>

        <BentoCard padding="md" className="space-y-3">
          <div className="flex items-center justify-between">
            <div>
              <h2 className="text-sm font-medium text-[var(--fg-secondary)]">PB-MRQ 估值走势与分位带</h2>
              <div className="mt-1 flex items-baseline gap-2.5">
                <span className="font-mono text-2xl font-semibold text-[var(--fg-primary)] tabular-nums">
                  {formatNum(dashboard?.pb_summary.current)}
                </span>
                <span className="font-mono text-xs text-[var(--fg-muted)] tabular-nums">
                  分位 {formatPct(dashboard?.pb_summary.percentile, 1)}
                </span>
              </div>
            </div>
            <span className={cn("rounded-full border px-2.5 py-0.5 text-xs font-medium", pbMeta.colorClass, pbMeta.bgClass)}>
              {pbMeta.label}
            </span>
          </div>
          <div className="h-[260px] w-full">
            <ResponsiveContainer width="100%" height="100%">
              <LineChart data={dashboard?.series ?? []}>
                <CartesianGrid strokeDasharray="3 3" stroke="rgba(161,161,170,0.14)" />
                <XAxis dataKey="trade_date" tick={{ fontSize: 10, fill: "#71717a" }} minTickGap={30} />
                <YAxis tick={{ fontSize: 10, fill: "#71717a" }} width={42} domain={["auto", "auto"]} />
                <Tooltip
                  contentStyle={{
                    background: "var(--bg-surface-elevated)",
                    border: "1px solid var(--border-strong)",
                    borderRadius: 10,
                    fontSize: 12,
                  }}
                />
                {dashboard?.pb_summary.bands && (
                  <>
                    <ReferenceLine y={dashboard.pb_summary.bands.p10} stroke="#38bdf8" strokeDasharray="4 4" label={{ value: "10%", fill: "#38bdf8", fontSize: 10 }} />
                    <ReferenceLine y={dashboard.pb_summary.bands.p50} stroke="#a1a1aa" strokeDasharray="4 4" label={{ value: "50%", fill: "#a1a1aa", fontSize: 10 }} />
                    <ReferenceLine y={dashboard.pb_summary.bands.p90} stroke="#fbbf24" strokeDasharray="4 4" label={{ value: "90%", fill: "#fbbf24", fontSize: 10 }} />
                  </>
                )}
                <Line type="monotone" dataKey="pb_mrq" name="PB-MRQ" stroke="#38bdf8" strokeWidth={2} dot={false} />
              </LineChart>
            </ResponsiveContainer>
          </div>
        </BentoCard>
      </div>
    </div>
  );
}
