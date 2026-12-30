import * as React from "react";
import {
  ArrowUpRight,
  Bell,
  CheckCheck,
  FileText,
  Loader2,
  Plus,
  RefreshCw,
  Search,
  Trash2,
} from "lucide-react";
import { toast } from "sonner";
import { BentoCard } from "@/components/shared/BentoCard";
import { cn, formatMarketCap, formatNum, formatPct, lightMeta } from "@/lib/format";
import {
  apiAddToWatchlist,
  apiMarkAllEventsRead,
  apiMarkEventRead,
  apiRefreshMarketData,
  apiRemoveFromWatchlist,
  apiSearchStocks,
} from "@/lib/tauri";
import type { Company, MajorEvent, WatchlistItem } from "@/lib/types";

interface WatchlistViewProps {
  watchlist: WatchlistItem[];
  events: MajorEvent[];
  activeCompanyId: string | null;
  onSelectCompany: (company: Company, gotoView?: "valuation" | "reader" | "metrics") => void;
  onRefreshAll: () => Promise<void>;
}

export function WatchlistView({
  watchlist,
  events,
  activeCompanyId,
  onSelectCompany,
  onRefreshAll,
}: WatchlistViewProps) {
  const [query, setQuery] = React.useState("");
  const [results, setResults] = React.useState<Company[]>([]);
  const [searching, setSearching] = React.useState(false);
  const [busyId, setBusyId] = React.useState<string | null>(null);
  const [syncingList, setSyncingList] = React.useState(false);
  const [markingAllRead, setMarkingAllRead] = React.useState(false);
  const [eventCompanyFilter, setEventCompanyFilter] = React.useState<string>("all");
  const [eventTypeFilter, setEventTypeFilter] = React.useState<
    "all" | "annual_report" | "dividend" | "earnings"
  >("all");
  const [onlyUnreadEvents, setOnlyUnreadEvents] = React.useState(false);

  const watchlistById = React.useMemo(() => {
    const map = new Map<string, WatchlistItem>();
    for (const item of watchlist) {
      map.set(item.company.id, item);
    }
    return map;
  }, [watchlist]);

  const eventCompanyOptions = React.useMemo(() => {
    const map = new Map<string, { id: string; label: string; count: number; unread: number }>();
    for (const item of watchlist) {
      map.set(item.company.id, {
        id: item.company.id,
        label: `${item.company.name} ${item.company.code}`,
        count: 0,
        unread: 0,
      });
    }
    for (const ev of events) {
      const existing = map.get(ev.company_id);
      if (existing) {
        existing.count += 1;
        if (!ev.is_read) existing.unread += 1;
      } else {
        map.set(ev.company_id, {
          id: ev.company_id,
          label: `${ev.company_name || ev.company_code} ${ev.company_code}`,
          count: 1,
          unread: ev.is_read ? 0 : 1,
        });
      }
    }
    return Array.from(map.values());
  }, [watchlist, events]);

  React.useEffect(() => {
    if (
      eventCompanyFilter !== "all" &&
      eventCompanyFilter !== "active" &&
      !eventCompanyOptions.some((o) => o.id === eventCompanyFilter)
    ) {
      setEventCompanyFilter("all");
    }
  }, [eventCompanyFilter, eventCompanyOptions]);

  const filteredEvents = React.useMemo(() => {
    return events.filter((ev) => {
      if (eventCompanyFilter === "active") {
        if (activeCompanyId && ev.company_id !== activeCompanyId) return false;
      } else if (eventCompanyFilter !== "all" && ev.company_id !== eventCompanyFilter) {
        return false;
      }
      if (eventTypeFilter === "annual_report" && ev.event_type !== "annual_report") return false;
      if (eventTypeFilter === "dividend" && ev.event_type !== "dividend") return false;
      if (
        eventTypeFilter === "earnings" &&
        (ev.event_type === "annual_report" || ev.event_type === "dividend")
      ) {
        return false;
      }
      if (onlyUnreadEvents && ev.is_read) return false;
      return true;
    });
  }, [events, eventCompanyFilter, activeCompanyId, eventTypeFilter, onlyUnreadEvents]);

  const hasEventFilter =
    eventCompanyFilter !== "all" || eventTypeFilter !== "all" || onlyUnreadEvents;

  const unreadEventsCount = React.useMemo(
    () => events.filter((e) => !e.is_read).length,
    [events],
  );

  React.useEffect(() => {
    let alive = true;
    const timer = window.setTimeout(() => {
      setSearching(true);
      apiSearchStocks(query, false)
        .then((rows) => {
          if (alive) setResults(rows);
        })
        .catch(() => {})
        .finally(() => {
          if (alive) setSearching(false);
        });
    }, 180);
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [query]);

  const handleAddOrOpen = async (c: Company) => {
    const existing = watchlistById.get(c.id);
    if (existing) {
      onSelectCompany(existing.company, "valuation");
      return;
    }

    setBusyId(c.id);
    const toastId = `add-wl-${c.id}`;
    toast.loading(`正在添加 ${c.name}（${c.code}）…`, {
      id: toastId,
      description: "阶段：拉取实时行情 → 历史 PE/PB → 历年分红 → 巨潮重大公告",
      duration: Infinity,
    });
    try {
      const added = await apiAddToWatchlist(c.code, c.name, c.org_id);
      await onRefreshAll();
      toast.success(`已加入自选并完成配置：${added.name} (${added.code})`, {
        id: toastId,
        description: "行情、估值分位、分红及巨潮公告已同步到本地 SQLite",
        duration: 4000,
      });
      onSelectCompany(added);
    } catch (e) {
      toast.error(`添加失败：${String(e)}`, { id: toastId, duration: 6000 });
    } finally {
      setBusyId(null);
    }
  };

  const handleSyncStockList = async () => {
    setSyncingList(true);
    const toastId = "sync-cninfo-stock-list";
    toast.loading("正在同步全量 A 股代码表…", {
      id: toastId,
      description: "阶段：连接巨潮资讯 szse_stock.json 并写入本地索引",
      duration: Infinity,
    });
    try {
      const rows = await apiSearchStocks(query, true);
      setResults(rows);
      toast.success("已同步巨潮资讯全量 A 股代码表", {
        id: toastId,
        description: "现在支持全市场代码、简称与拼音极速搜索",
        duration: 4000,
      });
    } catch (e) {
      toast.error(`同步失败：${String(e)}`, { id: toastId, duration: 6000 });
    } finally {
      setSyncingList(false);
    }
  };

  const handleRefreshCompany = async (item: WatchlistItem, e: React.MouseEvent) => {
    e.stopPropagation();
    setBusyId(item.company.id);
    const toastId = `refresh-wl-${item.company.id}`;
    toast.loading(`正在更新 ${item.company.name}（${item.company.code}）…`, {
      id: toastId,
      description: "阶段：同步实时行情 / 历史 PE-PB / 分红明细 / 巨潮公告",
      duration: Infinity,
    });
    try {
      const res = await apiRefreshMarketData(item.company.id);
      await onRefreshAll();
      if (res.warnings.length > 0) {
        toast.warning(`${item.company.name} 部分数据回退缓存`, {
          id: toastId,
          description: res.warnings[0],
          duration: 5000,
        });
      } else {
        toast.success(`${item.company.name} 已更新`, {
          id: toastId,
          description: `估值 ${res.valuation_rows_saved} 条 · 分红 ${res.dividend_rows_saved} 条 · 新事件 ${res.new_events_saved} 条`,
          duration: 4500,
        });
      }
    } catch (err) {
      toast.error(String(err), { id: toastId, duration: 6000 });
    } finally {
      setBusyId(null);
    }
  };

  const handleRemove = async (id: string, e: React.MouseEvent) => {
    e.stopPropagation();
    try {
      await apiRemoveFromWatchlist(id);
      await onRefreshAll();
      toast.success("已从自选移除");
    } catch (err) {
      toast.error(String(err));
    }
  };

  const handleReadEvent = async (ev: MajorEvent) => {
    if (!ev.is_read) {
      await apiMarkEventRead(ev.id).catch(() => {});
      await onRefreshAll();
    }
    const target = watchlistById.get(ev.company_id);
    if (target) {
      onSelectCompany(target.company, ev.event_type === "annual_report" ? "reader" : "valuation");
    }
  };

  const handleMarkAllRead = async () => {
    if (unreadEventsCount === 0) return;
    setMarkingAllRead(true);
    try {
      const count = await apiMarkAllEventsRead(null);
      await onRefreshAll();
      toast.success(`已将 ${count} 条未读公告全部标为已读`);
    } catch (err) {
      toast.error(String(err));
    } finally {
      setMarkingAllRead(false);
    }
  };

  return (
    <div className="space-y-5">
      {/* Search Bar */}
      <BentoCard padding="md" className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h1 className="text-lg font-semibold tracking-tight text-[var(--fg-primary)]">
              自选与总览
            </h1>
            <p className="text-xs text-[var(--fg-muted)]">
              A 股代码/拼音/简称模糊搜索 · 估值灯 · 静态/TTM 股息率 · 巨潮重大事件红点提醒
            </p>
          </div>
          <button
            type="button"
            disabled={syncingList}
            onClick={handleSyncStockList}
            className="inline-flex h-8 items-center gap-1.5 rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--bg-surface-2)] px-3 text-xs font-medium text-[var(--fg-primary)] hover:bg-[var(--bg-surface-elevated)] disabled:opacity-60"
          >
            <RefreshCw className={cn("h-3.5 w-3.5", syncingList && "animate-spin")} />
            <span>{syncingList ? "同步中…" : "同步全量 A 股代码"}</span>
          </button>
        </div>

        <div className="relative">
          <Search className="pointer-events-none absolute top-1/2 left-3.5 h-4 w-4 -translate-y-1/2 text-[var(--fg-muted)]" />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="输入股票代码、简称或拼音，例如：600519 / 茅台 / gzmt / 招商银行"
            className="h-11 w-full rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--bg-canvas)] pr-4 pl-10 text-sm text-[var(--fg-primary)] placeholder:text-[var(--fg-muted)] focus:border-[var(--status-safe)] focus:outline-none"
          />
        </div>

        {query.trim().length > 0 && (
          <div className="max-h-64 overflow-auto rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--bg-surface-2)]/50">
            {searching ? (
              <div className="flex items-center gap-2 p-3 text-xs text-[var(--fg-muted)]">
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
                <span>搜索中…</span>
              </div>
            ) : results.length === 0 ? (
              <div className="p-3 text-xs text-[var(--fg-muted)]">
                未找到匹配股票，可点击右上角「同步全量 A 股代码」拉取最新列表。
              </div>
            ) : (
              <div className="divide-y divide-[var(--border-subtle)]">
                {results.slice(0, 12).map((c) => {
                  const alreadyInWatchlist = watchlistById.has(c.id);
                  const isBusy = busyId === c.id;
                  return (
                    <div
                      key={c.id}
                      className="flex items-center justify-between gap-3 px-3.5 py-2.5 text-sm hover:bg-[var(--bg-surface-2)]"
                    >
                      <div className="flex items-center gap-2.5">
                        <span className="font-mono text-xs text-[var(--status-safe)] tabular-nums">
                          {c.code}
                        </span>
                        <span className="font-medium text-[var(--fg-primary)]">{c.name}</span>
                        <span className="text-[11px] text-[var(--fg-muted)] uppercase">
                          {c.market} · {c.pinyin}
                        </span>
                      </div>
                      <button
                        type="button"
                        disabled={isBusy}
                        onClick={() => handleAddOrOpen(c)}
                        className={cn(
                          "inline-flex h-7 items-center gap-1 rounded-full border px-2.5 text-xs font-medium transition-opacity hover:opacity-90 disabled:opacity-60",
                          alreadyInWatchlist
                            ? "border-[var(--status-asset)]/45 bg-[var(--status-asset-soft)] text-[var(--status-asset)]"
                            : "border-[var(--status-safe)]/40 bg-[var(--status-safe-soft)] text-[var(--status-safe)]",
                        )}
                      >
                        {isBusy ? (
                          <>
                            <Loader2 className="h-3.5 w-3.5 animate-spin" />
                            <span>配置中…</span>
                          </>
                        ) : alreadyInWatchlist ? (
                          <>
                            <ArrowUpRight className="h-3.5 w-3.5" />
                            <span>已加自选 · 查看</span>
                          </>
                        ) : (
                          <>
                            <Plus className="h-3.5 w-3.5" />
                            <span>加自选</span>
                          </>
                        )}
                      </button>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </BentoCard>

      {/* Main Grid: Watchlist + Events */}
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-3">
        {/* Watchlist Cards */}
        <div className="space-y-3 xl:col-span-2">
          <div className="flex items-center justify-between">
            <h2 className="text-sm font-medium text-[var(--fg-secondary)]">
              我的自选（{watchlist.length}）
            </h2>
          </div>

          {watchlist.length === 0 ? (
            <BentoCard padding="lg" className="text-center text-sm text-[var(--fg-muted)]">
              <p className="mb-3">尚未添加自选股。点击下方热门标的即可快速体验完整估值与年报闭环：</p>
              <div className="flex flex-wrap justify-center gap-2">
                {[
                  { code: "600519", name: "贵州茅台", org_id: "gssh0600519" },
                  { code: "600036", name: "招商银行", org_id: "gssh0600036" },
                  { code: "600900", name: "长江电力", org_id: "gssh0600900" },
                  { code: "000333", name: "美的集团", org_id: "gssz0000333" },
                ].map((s) => {
                  const id = s.code.startsWith("6") ? `A_SH:${s.code}` : `A_SZ:${s.code}`;
                  const isBusy = busyId === id;
                  return (
                    <button
                      key={s.code}
                      type="button"
                      disabled={isBusy}
                      onClick={() =>
                        handleAddOrOpen({
                          id,
                          market: s.code.startsWith("6") ? "A_SH" : "A_SZ",
                          code: s.code,
                          name: s.name,
                          pinyin: "",
                          org_id: s.org_id,
                          industry: null,
                          currency: "CNY",
                          accounting_standard: "CAS",
                          in_watchlist: false,
                          latest_price: null,
                          latest_pe_ttm: null,
                          latest_pb_mrq: null,
                          total_market_cap: null,
                          updated_at: "",
                        })
                      }
                      className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-strong)] bg-[var(--bg-surface-2)] px-3.5 py-1.5 text-xs font-medium text-[var(--fg-primary)] hover:border-[var(--status-safe)] disabled:opacity-60"
                    >
                      {isBusy ? (
                        <>
                          <Loader2 className="h-3.5 w-3.5 animate-spin text-[var(--status-safe)]" />
                          <span>配置中…</span>
                        </>
                      ) : (
                        <span>
                          + {s.name} ({s.code})
                        </span>
                      )}
                    </button>
                  );
                })}
              </div>
            </BentoCard>
          ) : (
            <div className="grid grid-cols-1 gap-3.5 md:grid-cols-2">
              {watchlist.map((item) => {
                const lm = lightMeta(item.valuation_light);
                const selected = item.company.id === activeCompanyId;
                const isBusy = busyId === item.company.id;
                return (
                  <BentoCard
                    key={item.company.id}
                    interactive
                    padding="md"
                    onClick={() => onSelectCompany(item.company, "valuation")}
                    className={cn(
                      "cursor-pointer",
                      selected && "border-[var(--status-safe)]/60 bg-[var(--bg-surface-2)]/40",
                    )}
                  >
                    <div className="flex items-start justify-between gap-2">
                      <div>
                        <div className="flex items-center gap-2">
                          <span className="text-[15px] font-semibold text-[var(--fg-primary)]">
                            {item.company.name}
                          </span>
                          <span className="font-mono text-xs text-[var(--fg-muted)] tabular-nums">
                            {item.company.code}
                          </span>
                          {item.unread_events > 0 && (
                            <span
                              title="有未读重大公告"
                              className="h-2 w-2 rounded-full bg-[var(--status-danger)]"
                            />
                          )}
                        </div>
                        <p className="mt-0.5 text-[11px] text-[var(--fg-muted)]">
                          市值 {formatMarketCap(item.company.total_market_cap)} · 报告 {item.report_count} 份
                        </p>
                      </div>
                      <span
                        className={cn(
                          "rounded-full border px-2 py-0.5 text-[11px] font-medium",
                          lm.colorClass,
                          lm.bgClass,
                        )}
                      >
                        {lm.label}
                      </span>
                    </div>

                    <div className="mt-4 grid grid-cols-4 gap-2 text-xs">
                      <div>
                        <div className="text-[var(--fg-muted)]">现价</div>
                        <div className="mt-0.5 font-mono text-sm font-semibold text-[var(--fg-primary)] tabular-nums">
                          {formatNum(item.company.latest_price)}
                        </div>
                      </div>
                      <div>
                        <div className="text-[var(--fg-muted)]">PE 分位</div>
                        <div className="mt-0.5 font-mono text-sm font-semibold text-[var(--fg-primary)] tabular-nums">
                          {formatPct(item.pe_percentile, 0)}
                        </div>
                      </div>
                      <div>
                        <div className="text-[var(--fg-muted)]">静态股息</div>
                        <div className="mt-0.5 font-mono text-sm font-semibold text-[var(--status-safe)] tabular-nums">
                          {formatPct(item.static_dividend_yield)}
                        </div>
                      </div>
                      <div>
                        <div className="text-[var(--fg-muted)]">TTM 股息</div>
                        <div className="mt-0.5 font-mono text-sm font-semibold text-[var(--status-asset)] tabular-nums">
                          {formatPct(item.ttm_dividend_yield)}
                        </div>
                      </div>
                    </div>

                    <div className="mt-4 flex items-center justify-between border-t border-[var(--border-subtle)] pt-3">
                      <div className="flex items-center gap-2">
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            onSelectCompany(item.company, "reader");
                          }}
                          className="inline-flex items-center gap-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2 py-1 text-[11px] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]"
                        >
                          <FileText className="h-3 w-3" />
                          研读年报
                        </button>
                        <button
                          type="button"
                          disabled={isBusy}
                          onClick={(e) => handleRefreshCompany(item, e)}
                          className="inline-flex items-center gap-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2 py-1 text-[11px] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)] disabled:opacity-60"
                        >
                          <RefreshCw className={cn("h-3 w-3", isBusy && "animate-spin")} />
                          <span>{isBusy ? "更新中…" : "更新"}</span>
                        </button>
                      </div>
                      <button
                        type="button"
                        onClick={(e) => handleRemove(item.company.id, e)}
                        className="rounded-md p-1 text-[var(--fg-muted)] hover:bg-[var(--status-danger-soft)] hover:text-[var(--status-danger)]"
                        title="移除自选"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  </BentoCard>
                );
              })}
            </div>
          )}
        </div>

        {/* Major Event Feed */}
        <div className="space-y-3">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Bell className="h-4 w-4 text-[var(--status-danger)]" />
              <h2 className="text-sm font-medium text-[var(--fg-secondary)]">
                重大事件提醒（巨潮资讯）
              </h2>
              {unreadEventsCount > 0 && (
                <span className="rounded-full bg-[var(--status-danger-soft)] px-1.5 py-0.5 font-mono text-[10px] font-semibold text-[var(--status-danger)] tabular-nums">
                  {unreadEventsCount} 未读
                </span>
              )}
            </div>

            <button
              type="button"
              disabled={unreadEventsCount === 0 || markingAllRead}
              onClick={handleMarkAllRead}
              className="inline-flex h-7 items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-2 text-[11px] font-medium text-[var(--fg-secondary)] transition-colors hover:border-[var(--status-safe)] hover:text-[var(--status-safe)] disabled:opacity-40"
            >
              {markingAllRead ? (
                <Loader2 className="h-3 w-3 animate-spin" />
              ) : (
                <CheckCheck className="h-3 w-3" />
              )}
              <span>全部已读</span>
            </button>
          </div>
          <BentoCard padding="none" className="overflow-hidden">
            {events.length > 0 && (
              <div className="space-y-2 border-b border-[var(--border-subtle)] bg-[var(--bg-surface-2)]/40 px-3.5 py-2.5">
                <div className="flex flex-wrap items-center gap-2">
                  <select
                    aria-label="按标的筛选重大事件"
                    value={eventCompanyFilter}
                    onChange={(e) => setEventCompanyFilter(e.target.value)}
                    className="h-7 min-w-[150px] flex-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2 text-[11px] text-[var(--fg-primary)] focus:border-[var(--status-safe)] focus:outline-none"
                  >
                    <option value="all">全部标的（{events.length}）</option>
                    {activeCompanyId && <option value="active">仅当前选中标的</option>}
                    {eventCompanyOptions.map((opt) => (
                      <option key={opt.id} value={opt.id}>
                        {opt.label}（{opt.count}
                        {opt.unread > 0 ? ` · ${opt.unread}未读` : ""}）
                      </option>
                    ))}
                  </select>

                  <button
                    type="button"
                    onClick={() => setOnlyUnreadEvents((v) => !v)}
                    className={cn(
                      "h-7 rounded-md border px-2 text-[11px] font-medium transition-colors",
                      onlyUnreadEvents
                        ? "border-[var(--status-danger)]/50 bg-[var(--status-danger-soft)] text-[var(--status-danger)]"
                        : "border-[var(--border-subtle)] bg-[var(--bg-canvas)] text-[var(--fg-muted)] hover:text-[var(--fg-primary)]",
                    )}
                  >
                    仅未读
                  </button>
                </div>

                <div className="flex flex-wrap items-center gap-1.5">
                  {(
                    [
                      { id: "all", label: "全部类型" },
                      { id: "annual_report", label: "年报" },
                      { id: "dividend", label: "分红" },
                      { id: "earnings", label: "业绩" },
                    ] as const
                  ).map((tab) => (
                    <button
                      key={tab.id}
                      type="button"
                      onClick={() => setEventTypeFilter(tab.id)}
                      className={cn(
                        "rounded-full border px-2.5 py-0.5 text-[10px] font-medium transition-colors",
                        eventTypeFilter === tab.id
                          ? "border-[var(--status-safe)]/50 bg-[var(--status-safe-soft)] text-[var(--status-safe)]"
                          : "border-[var(--border-subtle)] bg-[var(--bg-canvas)] text-[var(--fg-muted)] hover:text-[var(--fg-primary)]",
                      )}
                    >
                      {tab.label}
                    </button>
                  ))}
                  {hasEventFilter && (
                    <button
                      type="button"
                      onClick={() => {
                        setEventCompanyFilter("all");
                        setEventTypeFilter("all");
                        setOnlyUnreadEvents(false);
                      }}
                      className="ml-auto text-[10px] text-[var(--fg-muted)] underline-offset-2 hover:text-[var(--fg-primary)] hover:underline"
                    >
                      重置（{filteredEvents.length}/{events.length}）
                    </button>
                  )}
                </div>
              </div>
            )}

            <div className="max-h-[480px] overflow-auto">
              {events.length === 0 ? (
                <div className="p-6 text-center text-xs text-[var(--fg-muted)]">
                  暂无事件提醒。添加自选股或点击卡片「更新」后自动检查最新年报、业绩预告与分红公告。
                </div>
              ) : filteredEvents.length === 0 ? (
                <div className="space-y-2 p-6 text-center text-xs text-[var(--fg-muted)]">
                  <p>当前筛选条件下没有匹配的重大事件。</p>
                  <button
                    type="button"
                    onClick={() => {
                      setEventCompanyFilter("all");
                      setEventTypeFilter("all");
                      setOnlyUnreadEvents(false);
                    }}
                    className="rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2.5 py-1 text-[11px] text-[var(--fg-primary)] hover:border-[var(--status-safe)]"
                  >
                    显示全部事件
                  </button>
                </div>
              ) : (
                <div className="divide-y divide-[var(--border-subtle)]">
                  {filteredEvents.map((ev) => (
                    <button
                      key={ev.id}
                      type="button"
                      onClick={() => handleReadEvent(ev)}
                      className="flex w-full items-start gap-2.5 px-4 py-3 text-left transition-colors hover:bg-[var(--bg-surface-2)]"
                    >
                      <span
                        className={cn(
                          "mt-1.5 h-2 w-2 shrink-0 rounded-full",
                          ev.is_read ? "bg-[var(--border-strong)]" : "bg-[var(--status-danger)]",
                        )}
                      />
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-2 text-[11px] text-[var(--fg-muted)]">
                          <span className="font-mono text-[var(--fg-secondary)]">
                            {ev.company_name || ev.company_code}
                          </span>
                          <span>·</span>
                          <span className="tabular-nums">{ev.announced_at}</span>
                          <span className="ml-auto rounded border border-[var(--border-subtle)] px-1.5 py-0.5 text-[10px]">
                            {ev.event_type === "annual_report"
                              ? "年报"
                              : ev.event_type === "dividend"
                                ? "分红"
                                : "业绩"}
                          </span>
                        </div>
                        <p className="mt-1 line-clamp-2 text-xs text-[var(--fg-primary)]">
                          {ev.title}
                        </p>
                      </div>
                      <ArrowUpRight className="mt-1 h-3.5 w-3.5 shrink-0 text-[var(--fg-muted)]" />
                    </button>
                  ))}
                </div>
              )}
            </div>
          </BentoCard>
        </div>
      </div>
    </div>
  );
}
