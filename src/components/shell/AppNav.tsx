import * as React from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { motion, useReducedMotion } from "motion/react";
import { DropdownMenu } from "radix-ui";
import {
  BookOpen,
  Check,
  ChevronDown,
  GitCompareArrows,
  Grid2x2,
  HelpCircle,
  LayoutDashboard,
  LineChart,
  Minus,
  Moon,
  Plus,
  Settings,
  Sparkles,
  Square,
  Sun,
  TableProperties,
  X,
} from "lucide-react";
import { cn, lightMeta } from "@/lib/format";
import { isTauri } from "@/lib/tauri";
import type { Company, WatchlistItem } from "@/lib/types";

export type ViewId =
  | "watchlist"
  | "valuation"
  | "reader"
  | "metrics"
  | "matrix"
  | "diff"
  | "ai"
  | "settings";

export const NAV_ITEMS: { id: ViewId; label: string; icon: typeof LayoutDashboard }[] = [
  { id: "watchlist", label: "自选总览", icon: LayoutDashboard },
  { id: "valuation", label: "估值股息", icon: LineChart },
  { id: "reader", label: "年报研读", icon: BookOpen },
  { id: "metrics", label: "指标台账", icon: TableProperties },
  { id: "matrix", label: "矩阵研究", icon: Grid2x2 },
  { id: "diff", label: "对比核验", icon: GitCompareArrows },
  { id: "ai", label: "AI 投研", icon: Sparkles },
];

export function getViewIndex(view: ViewId): number {
  if (view === "settings") return NAV_ITEMS.length;
  const idx = NAV_ITEMS.findIndex((i) => i.id === view);
  return idx >= 0 ? idx : 0;
}

interface TopBarProps {
  activeView: ViewId;
  onSelectView: (view: ViewId) => void;
  activeCompany: Company | null;
  watchlist: WatchlistItem[];
  onSelectCompany: (company: Company) => void;
  onOpenOnboarding: () => void;
  unreadCount: number;
  runningAgentCount?: number;
  theme: "dark" | "light";
  onToggleTheme: () => void;
}

function lightDotColor(light: WatchlistItem["valuation_light"] | undefined): string {
  switch (light) {
    case "extreme_undervalued":
    case "undervalued":
      return "bg-[var(--status-safe)]";
    case "fair":
      return "bg-[var(--status-asset)]";
    case "overvalued":
      return "bg-[var(--status-warn)]";
    case "extreme_overvalued":
      return "bg-[var(--status-danger)]";
    default:
      return "bg-[var(--fg-muted)]";
  }
}

export function TopBar({
  activeView,
  onSelectView,
  activeCompany,
  watchlist,
  onSelectCompany,
  onOpenOnboarding,
  unreadCount,
  runningAgentCount = 0,
  theme,
  onToggleTheme,
}: TopBarProps) {
  const prefersReducedMotion = useReducedMotion();
  const navRef = React.useRef<HTMLElement | null>(null);
  const itemRefs = React.useRef<Record<string, HTMLButtonElement | null>>({});
  const [activeRect, setActiveRect] = React.useState<{ left: number; width: number } | null>(null);
  const hasAnimatedRef = React.useRef(false);
  const [isMaximized, setIsMaximized] = React.useState(false);
  const inTauri = isTauri();

  React.useEffect(() => {
    if (!inTauri) return;
    let active = true;
    let unlisten: (() => void) | null = null;
    const win = getCurrentWindow();

    const syncMaximized = () => {
      win
        .isMaximized()
        .then((val) => {
          if (active) setIsMaximized(val);
        })
        .catch(() => {});
    };

    syncMaximized();
    win
      .onResized(() => {
        syncMaximized();
      })
      .then((fn) => {
        if (active) {
          unlisten = fn;
        } else {
          fn();
        }
      })
      .catch(() => {});

    return () => {
      active = false;
      unlisten?.();
    };
  }, [inTauri]);

  const handleMinimize = React.useCallback(() => {
    if (!inTauri) return;
    void getCurrentWindow().minimize().catch(() => {});
  }, [inTauri]);

  const handleToggleMaximize = React.useCallback(() => {
    if (!inTauri) return;
    void getCurrentWindow()
      .toggleMaximize()
      .then(() => getCurrentWindow().isMaximized())
      .then((val) => setIsMaximized(val))
      .catch(() => {});
  }, [inTauri]);

  const handleClose = React.useCallback(() => {
    if (!inTauri) return;
    void getCurrentWindow().close().catch(() => {});
  }, [inTauri]);

  React.useLayoutEffect(() => {
    const measure = () => {
      const el = itemRefs.current[activeView];
      if (el) {
        setActiveRect({ left: el.offsetLeft, width: el.offsetWidth });
      } else {
        setActiveRect(null);
      }
    };
    measure();
    window.addEventListener("resize", measure);
    const navEl = navRef.current;
    if (!navEl || typeof ResizeObserver === "undefined") {
      return () => window.removeEventListener("resize", measure);
    }
    const ro = new ResizeObserver(measure);
    ro.observe(navEl);
    return () => {
      window.removeEventListener("resize", measure);
      ro.disconnect();
    };
  }, [activeView]);

  React.useEffect(() => {
    if (activeRect && !hasAnimatedRef.current) {
      const raf = requestAnimationFrame(() => {
        hasAnimatedRef.current = true;
      });
      return () => cancelAnimationFrame(raf);
    }
  }, [activeRect]);

  const spring = prefersReducedMotion
    ? { duration: 0.12 }
    : hasAnimatedRef.current
      ? { type: "spring" as const, stiffness: 420, damping: 34, mass: 0.85 }
      : { duration: 0 };

  const activeItem = activeCompany
    ? watchlist.find((w) => w.company.id === activeCompany.id)
    : undefined;

  return (
    <header
      data-tauri-drag-region
      className={cn(
        "nbt-topbar-vt sticky top-0 z-40 h-14 select-none border-b border-[var(--border-subtle)]",
        "bg-[var(--bg-canvas)]/94 backdrop-blur-md",
      )}
    >
      <div
        data-tauri-drag-region
        className="mx-auto flex h-full max-w-[1680px] items-center justify-between gap-2 px-3 xl:gap-3 xl:px-5"
      >
        {/* Brand (draggable titlebar zone) */}
        <div
          data-tauri-drag-region
          className="flex shrink-0 items-center gap-2.5 pr-1"
        >
          <div className="pointer-events-none flex h-8 w-8 items-center justify-center rounded-[10px] border border-[var(--border-strong)] bg-[var(--bg-surface-2)]">
            <svg width="18" height="18" viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <rect x="3" y="13" width="4" height="7" rx="1.2" fill="#34d399" />
              <rect x="10" y="9" width="4" height="11" rx="1.2" fill="#38bdf8" />
              <rect x="17" y="5" width="4" height="15" rx="1.2" fill="#a78bfa" />
              <path d="M5 10L12 6L19 2.5" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
            </svg>
          </div>
          <div className="pointer-events-none leading-tight">
            <div className="flex items-center gap-1.5">
              <span className="text-[0.92rem] font-semibold tracking-tight text-[var(--fg-primary)]">
                年报通
              </span>
              <span className="hidden xl:inline-flex rounded-full border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-1.5 py-0.5 text-[0.62rem] font-medium text-[var(--fg-secondary)]">
                LOCAL
              </span>
            </div>
            <p className="hidden 2xl:block text-[0.68rem] text-[var(--fg-muted)]">估值与年报投研台</p>
          </div>
        </div>

        {/* Center GPU-gliding Capsule Navigation */}
        <nav
          ref={navRef}
          aria-label="主导航"
          className="relative flex min-w-0 items-center gap-0.5 rounded-[13px] border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] p-1 xl:gap-1"
        >
          {activeRect && (
            <motion.span
              aria-hidden="true"
              initial={false}
              animate={{ x: activeRect.left, width: activeRect.width }}
              transition={spring}
              className="pointer-events-none absolute top-1 left-0 h-8 rounded-[9px] border border-[var(--border-strong)] bg-[var(--bg-surface-2)]"
            >
              <span
                aria-hidden="true"
                className="absolute inset-x-3 -bottom-[1px] h-[1.5px] rounded-full bg-gradient-to-r from-transparent via-[var(--status-safe)]/85 to-transparent"
              />
            </motion.span>
          )}
          {NAV_ITEMS.map((item) => {
            const Icon = item.icon;
            const active = item.id === activeView;
            return (
              <button
                key={item.id}
                ref={(el) => {
                  itemRefs.current[item.id] = el;
                }}
                type="button"
                onClick={() => onSelectView(item.id)}
                className={cn(
                  "relative z-10 inline-flex h-8 items-center gap-1.5 rounded-[9px] px-2 xl:px-2.5 text-[0.78rem] font-medium whitespace-nowrap transition-colors duration-150",
                  active
                    ? "text-[var(--fg-primary)]"
                    : "text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]",
                )}
              >
                <Icon
                  className={cn(
                    "hidden min-[1060px]:inline-block h-3.5 w-3.5 shrink-0",
                    active && "text-[var(--status-safe)]",
                  )}
                  strokeWidth={1.75}
                />
                <span>{item.label}</span>
                {item.id === "watchlist" && unreadCount > 0 && (
                  <span className="ml-0.5 inline-flex h-4 min-w-[16px] items-center justify-center rounded-full bg-[var(--status-danger)] px-1 text-[10px] font-semibold text-white tabular-nums">
                    {unreadCount > 99 ? "99+" : unreadCount}
                  </span>
                )}
                {item.id === "ai" && runningAgentCount > 0 && (
                  <span
                    title={`${runningAgentCount} 个后台投研任务进行中`}
                    className="ml-0.5 inline-flex h-4 min-w-[16px] items-center justify-center rounded-full bg-[var(--status-safe)] px-1 text-[10px] font-semibold text-black tabular-nums"
                  >
                    {runningAgentCount}
                  </span>
                )}
              </button>
            );
          })}
        </nav>

        {/* Right Global Switcher, Utility Icons & Integrated Window Controls */}
        <div className="flex shrink-0 items-center gap-1.5">
          <DropdownMenu.Root>
            <DropdownMenu.Trigger asChild>
              <button
                type="button"
                title="点击快捷切换自选标的"
                className={cn(
                  "flex h-8 items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-2.5 text-xs transition-colors",
                  "hover:border-[var(--border-strong)] hover:bg-[var(--bg-surface-2)] focus:border-[var(--status-safe)] focus:outline-none",
                )}
              >
                <span
                  className={cn(
                    "h-2 w-2 shrink-0 rounded-full",
                    lightDotColor(activeItem?.valuation_light),
                  )}
                />
                {activeCompany ? (
                  <>
                    <span className="max-w-[5.5rem] truncate font-medium text-[var(--fg-primary)]">
                      {activeCompany.name}
                    </span>
                    <span className="hidden lg:inline font-mono text-[var(--fg-muted)] tabular-nums">
                      {activeCompany.code}
                    </span>
                  </>
                ) : (
                  <span className="text-[var(--fg-secondary)]">选择标的</span>
                )}
                <ChevronDown className="h-3.5 w-3.5 text-[var(--fg-muted)]" />
              </button>
            </DropdownMenu.Trigger>

            <DropdownMenu.Portal>
              <DropdownMenu.Content
                align="end"
                sideOffset={8}
                className="z-50 max-h-[380px] min-w-[260px] overflow-auto rounded-2xl border border-[var(--border-strong)] bg-[var(--bg-surface-elevated)] p-1.5 shadow-2xl"
              >
                <div className="flex items-center justify-between px-2.5 py-1.5 text-[11px] font-medium text-[var(--fg-muted)]">
                  <span>全局自选标的切换</span>
                  <span className="font-mono tabular-nums">{watchlist.length}</span>
                </div>
                <DropdownMenu.Separator className="my-1 h-px bg-[var(--border-subtle)]" />

                {watchlist.length === 0 ? (
                  <DropdownMenu.Item
                    onSelect={() => onSelectView("watchlist")}
                    className="flex cursor-pointer items-center gap-2 rounded-xl px-2.5 py-2.5 text-xs text-[var(--fg-secondary)] outline-none hover:bg-[var(--bg-surface-2)] hover:text-[var(--fg-primary)]"
                  >
                    <Plus className="h-3.5 w-3.5 text-[var(--status-safe)]" />
                    <span>暂无自选，去添加标的</span>
                  </DropdownMenu.Item>
                ) : (
                  watchlist.map((item) => {
                    const lm = lightMeta(item.valuation_light);
                    const isCurrent = item.company.id === activeCompany?.id;
                    return (
                      <DropdownMenu.Item
                        key={item.company.id}
                        onSelect={() => onSelectCompany(item.company)}
                        className={cn(
                          "flex cursor-pointer items-center justify-between gap-2.5 rounded-xl px-2.5 py-2 text-xs outline-none transition-colors",
                          isCurrent
                            ? "bg-[var(--bg-surface-2)] text-[var(--fg-primary)]"
                            : "text-[var(--fg-secondary)] hover:bg-[var(--bg-surface-2)]/70 hover:text-[var(--fg-primary)]",
                        )}
                      >
                        <div className="flex min-w-0 items-center gap-2">
                          <span
                            className={cn(
                              "h-2 w-2 shrink-0 rounded-full",
                              lightDotColor(item.valuation_light),
                            )}
                          />
                          <div className="min-w-0">
                            <div className="flex items-center gap-1.5">
                              <span className="truncate font-medium text-[var(--fg-primary)]">
                                {item.company.name}
                              </span>
                              <span className="font-mono text-[10px] text-[var(--fg-muted)] tabular-nums">
                                {item.company.code}
                              </span>
                            </div>
                          </div>
                        </div>

                        <div className="flex shrink-0 items-center gap-1.5">
                          <span
                            className={cn(
                              "rounded-full border px-1.5 py-0.5 text-[10px] font-medium",
                              lm.colorClass,
                              lm.bgClass,
                            )}
                          >
                            {lm.label}
                          </span>
                          {isCurrent && <Check className="h-3.5 w-3.5 text-[var(--status-safe)]" />}
                        </div>
                      </DropdownMenu.Item>
                    );
                  })
                )}
              </DropdownMenu.Content>
            </DropdownMenu.Portal>
          </DropdownMenu.Root>

          <button
            type="button"
            onClick={() => onSelectView("settings")}
            title="设置与 MCP"
            aria-label="设置与 MCP"
            className={cn(
              "inline-flex h-8 w-8 items-center justify-center rounded-[10px] border transition-colors",
              activeView === "settings"
                ? "border-[var(--status-safe)]/60 bg-[var(--status-safe-soft)] text-[var(--status-safe)]"
                : "border-[var(--border-subtle)] bg-[var(--bg-surface-1)] text-[var(--fg-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--fg-primary)]",
            )}
          >
            <Settings className="h-3.5 w-3.5" />
          </button>

          <button
            type="button"
            onClick={onOpenOnboarding}
            title="查看新手引导"
            aria-label="查看新手引导"
            className="inline-flex h-8 w-8 items-center justify-center rounded-[10px] border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] text-[var(--fg-secondary)] transition-colors hover:border-[var(--border-strong)] hover:text-[var(--fg-primary)]"
          >
            <HelpCircle className="h-3.5 w-3.5" />
          </button>

          <button
            type="button"
            onClick={onToggleTheme}
            title={theme === "dark" ? "切换浅色主题" : "切换深色主题"}
            aria-label={theme === "dark" ? "切换浅色主题" : "切换深色主题"}
            className="inline-flex h-8 w-8 items-center justify-center rounded-[10px] border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] text-[var(--fg-secondary)] transition-colors hover:border-[var(--border-strong)] hover:text-[var(--fg-primary)]"
          >
            {theme === "dark" ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
          </button>

          {inTauri && (
            <>
              <span
                aria-hidden="true"
                className="mx-0.5 h-4 w-px bg-[var(--border-subtle)]"
              />
              <div className="flex items-center gap-0.5">
                <button
                  type="button"
                  onClick={handleMinimize}
                  title="最小化"
                  aria-label="最小化窗口"
                  className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-[var(--fg-secondary)] transition-colors hover:bg-[var(--bg-surface-2)] hover:text-[var(--fg-primary)]"
                >
                  <Minus className="h-3.5 w-3.5" strokeWidth={1.8} />
                </button>
                <button
                  type="button"
                  onClick={handleToggleMaximize}
                  title={isMaximized ? "还原窗口" : "最大化窗口"}
                  aria-label={isMaximized ? "还原窗口" : "最大化窗口"}
                  className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-[var(--fg-secondary)] transition-colors hover:bg-[var(--bg-surface-2)] hover:text-[var(--fg-primary)]"
                >
                  {isMaximized ? (
                    <svg
                      width="13"
                      height="13"
                      viewBox="0 0 16 16"
                      fill="none"
                      aria-hidden="true"
                    >
                      <path
                        d="M5.5 3.5H12.5V10.5"
                        stroke="currentColor"
                        strokeWidth="1.5"
                        strokeLinecap="round"
                        strokeLinejoin="round"
                      />
                      <rect
                        x="3"
                        y="5.5"
                        width="7.5"
                        height="7.5"
                        rx="1.2"
                        stroke="currentColor"
                        strokeWidth="1.5"
                      />
                    </svg>
                  ) : (
                    <Square className="h-3 w-3" strokeWidth={1.8} />
                  )}
                </button>
                <button
                  type="button"
                  onClick={handleClose}
                  title="关闭"
                  aria-label="关闭窗口"
                  className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-[var(--fg-secondary)] transition-colors hover:bg-[#e81123] hover:text-white"
                >
                  <X className="h-4 w-4" strokeWidth={1.8} />
                </button>
              </div>
            </>
          )}
        </div>
      </div>
    </header>
  );
}
