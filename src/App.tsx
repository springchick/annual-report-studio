import * as React from "react";
import { Toaster, toast } from "sonner";
import { getViewIndex, TopBar, type ViewId } from "@/components/shell/AppNav";
import { OnboardingModal } from "@/components/shared/OnboardingModal";
import { UpdateModal } from "@/components/shared/UpdateModal";
import { hasEffectiveLlmConfig } from "@/lib/settings-helpers";
import { transitionView } from "@/lib/view-transition-nav";
import {
  apiCancelBatchReportDownload,
  apiCheckAppUpdate,
  apiGetAppSettings,
  apiInstallAppUpdate,
  apiListMajorEvents,
  apiListWatchlist,
  apiSaveAppSettings,
  isTauri,
  onAgentRunFinished,
  onAgentStepEvent,
  onAppUpdateProgress,
  onReportBatchFinished,
  onReportBatchProgress,
  onReportEmbeddingProgress,
} from "@/lib/tauri";
import type {
  AppSettings,
  AppUpdateCheckResult,
  AppUpdateProgressEvent,
  BBox,
  Company,
  MajorEvent,
  WatchlistItem,
} from "@/lib/types";
import { WatchlistView } from "@/views/WatchlistView";
import { ValuationView } from "@/views/ValuationView";
import { ReaderView } from "@/views/ReaderView";
import { MetricsView } from "@/views/MetricsView";
import { MatrixView } from "@/views/MatrixView";
import { DiffView } from "@/views/DiffView";
import { AiAgentView } from "@/views/AiAgentView";
import { SettingsView } from "@/views/SettingsView";

const ONBOARDING_STORAGE_KEY = "nbt_onboarding_dismissed_v1";

export function App() {
  const [activeView, setActiveView] = React.useState<ViewId>("watchlist");
  const [theme, setTheme] = React.useState<"dark" | "light">("dark");
  const [pdfFilter, setPdfFilter] = React.useState<"original" | "paper" | "dark">("original");
  const [watchlist, setWatchlist] = React.useState<WatchlistItem[]>([]);
  const [events, setEvents] = React.useState<MajorEvent[]>([]);
  const [activeCompany, setActiveCompany] = React.useState<Company | null>(null);
  const [appSettings, setAppSettings] = React.useState<AppSettings | null>(null);
  const [onboardingOpen, setOnboardingOpen] = React.useState(false);
  const [availableUpdate, setAvailableUpdate] = React.useState<AppUpdateCheckResult | null>(null);
  const [updateModalOpen, setUpdateModalOpen] = React.useState(false);
  const [installingUpdate, setInstallingUpdate] = React.useState(false);
  const [updateProgress, setUpdateProgress] = React.useState<AppUpdateProgressEvent | null>(null);
  const [updateError, setUpdateError] = React.useState<string | null>(null);
  const [jumpTarget, setJumpTarget] = React.useState<{
    reportId: string;
    page: number;
    bbox: BBox | null;
    label?: string;
  } | null>(null);
  const [activeAgentSessionId, setActiveAgentSessionId] = React.useState<string | null>(null);
  const [runningAgentSessions, setRunningAgentSessions] = React.useState<Record<string, string>>(
    {},
  );
  const activeViewRef = React.useRef<ViewId>(activeView);
  React.useEffect(() => {
    activeViewRef.current = activeView;
  }, [activeView]);

  const startupUpdateCheckedRef = React.useRef(false);

  React.useEffect(() => {
    const root = document.documentElement;
    root.classList.remove("dark", "light");
    root.classList.add(theme);
  }, [theme]);

  const refreshAll = React.useCallback(async () => {
    const [wl, ev] = await Promise.all([apiListWatchlist(), apiListMajorEvents(null)]);
    setWatchlist(wl);
    setEvents(ev);
    setActiveCompany((prev) => {
      if (!prev) return wl.length > 0 ? wl[0].company : null;
      const updated = wl.find((w) => w.company.id === prev.id);
      return updated ? updated.company : wl.length > 0 ? wl[0].company : null;
    });
  }, []);

  const refreshSettings = React.useCallback(async () => {
    try {
      const s = await apiGetAppSettings();
      setAppSettings(s);
      return s;
    } catch {
      return null;
    }
  }, []);

  React.useEffect(() => {
    void refreshAll();
    void refreshSettings().then((s) => {
      const dismissedLocal =
        typeof window !== "undefined" &&
        window.localStorage.getItem(ONBOARDING_STORAGE_KEY) === "1";
      if (!dismissedLocal && !(s?.onboarding_completed)) {
        setOnboardingOpen(true);
      }
    });
  }, [refreshAll, refreshSettings]);

  const navigate = React.useCallback(
    (next: ViewId) => {
      if (next === activeView) return;
      const dir = getViewIndex(next) >= getViewIndex(activeView) ? "forward" : "backward";
      transitionView(() => setActiveView(next), dir);
    },
    [activeView],
  );

  // Global batch periodic-report download toast card
  React.useEffect(() => {
    if (!isTauri()) return;
    let unlistenProg: (() => void) | null = null;
    let unlistenDone: (() => void) | null = null;
    let unlistenEmbed: (() => void) | null = null;

    onReportEmbeddingProgress((ev) => {
      const toastId = `report-embed-${ev.report_id}`;
      if (ev.stage === "embedding") {
        const pct = ev.total_chunks > 0 ? Math.round((ev.done_chunks / ev.total_chunks) * 100) : 0;
        toast.loading(`后台补全语义向量 · ${ev.title}`, {
          id: toastId,
          description: `${ev.done_chunks}/${ev.total_chunks} 切片 (${pct}%) · ${ev.provider}（当前已可直接阅读与精读）`,
          duration: Infinity,
        });
      } else if (ev.stage === "done") {
        toast.success(ev.message, { id: toastId, duration: 3500 });
        void refreshAll();
      } else if (ev.stage === "failed") {
        toast.warning(ev.message, { id: toastId, duration: 5000 });
      }
    }).then((fn) => {
      unlistenEmbed = fn;
    });

    onReportBatchProgress((ev) => {
      const toastId = `report-batch-${ev.job_id}`;
      if (ev.stage === "downloading" || ev.stage === "indexing") {
        toast.loading(`${ev.company_name} · ${ev.message}`, {
          id: toastId,
          description: `队列进度 ${ev.current_index}/${ev.total} · 点击右侧可随时取消`,
          duration: Infinity,
          action: {
            label: "取消",
            onClick: () => {
              void apiCancelBatchReportDownload();
            },
          },
        });
      } else if (ev.stage === "skipped") {
        toast.loading(ev.message, {
          id: toastId,
          description: `队列进度 ${ev.current_index}/${ev.total}`,
          duration: Infinity,
        });
      } else if (ev.stage === "done") {
        toast.loading(ev.message, {
          id: toastId,
          description: `已完成 ${ev.current_index}/${ev.total}，正在继续队列…`,
          duration: Infinity,
          action: {
            label: "取消",
            onClick: () => {
              void apiCancelBatchReportDownload();
            },
          },
        });
        void refreshAll();
      } else if (ev.stage === "failed") {
        toast.loading(ev.message, {
          id: toastId,
          description: `第 ${ev.current_index}/${ev.total} 份失败，自动继续下一份`,
          duration: Infinity,
        });
      } else if (ev.stage === "cancelled") {
        toast.warning(ev.message, { id: toastId, duration: 5000 });
      }
    }).then((fn) => {
      unlistenProg = fn;
    });

    onReportBatchFinished((summary) => {
      const toastId = `report-batch-${summary.job_id}`;
      const text = `${summary.company_name} 批量入库${summary.cancelled ? "已取消" : "完成"}：新增 ${summary.downloaded} 份 · 跳过 ${summary.skipped} 份${summary.failed > 0 ? ` · 失败 ${summary.failed} 份` : ""}`;
      if (summary.failed > 0) {
        toast.warning(text, { id: toastId, duration: 6000 });
      } else if (summary.cancelled) {
        toast.warning(text, { id: toastId, duration: 5000 });
      } else {
        toast.success(text, { id: toastId, duration: 5000 });
      }
      void refreshAll();
    }).then((fn) => {
      unlistenDone = fn;
    });

    return () => {
      unlistenProg?.();
      unlistenDone?.();
      unlistenEmbed?.();
    };
  }, [refreshAll]);

  // Global background Read-Only Research Agent listener (persists seamlessly across tab switches)
  React.useEffect(() => {
    if (!isTauri()) return;
    let unlistenStep: (() => void) | null = null;
    let unlistenFinish: (() => void) | null = null;

    onAgentStepEvent((ev) => {
      if (ev.stage === "thinking" || ev.stage === "tool_call" || ev.stage === "tool_result") {
        setRunningAgentSessions((prev) => ({ ...prev, [ev.session_id]: ev.label }));
        const toastId = `agent-run-${ev.session_id}`;
        if (activeViewRef.current !== "ai") {
          toast.loading(`AI 投研后台运行中 · ${ev.label}`, {
            id: toastId,
            description: "可继续浏览其他板块，完成后会自动提示直达回答",
            duration: Infinity,
          });
        }
      } else {
        setRunningAgentSessions((prev) => {
          if (!(ev.session_id in prev)) return prev;
          const next = { ...prev };
          delete next[ev.session_id];
          return next;
        });
      }
    }).then((fn) => {
      unlistenStep = fn;
    });

    onAgentRunFinished((ev) => {
      setRunningAgentSessions((prev) => {
        if (!(ev.session_id in prev)) return prev;
        const next = { ...prev };
        delete next[ev.session_id];
        return next;
      });
      const toastId = `agent-run-${ev.session_id}`;
      if (ev.status === "cancelled") {
        toast.warning(`已停止：${ev.session_title}`, { id: toastId, duration: 3500 });
        return;
      }
      if (ev.status === "failed") {
        toast.error(ev.summary, { id: toastId, duration: 6000 });
        return;
      }
      toast.success(`AI 投研完成 · ${ev.session_title}`, {
        id: toastId,
        description: `${ev.summary}（通道：${ev.provider_used}）`,
        duration: activeViewRef.current === "ai" ? 4000 : 10000,
        action:
          activeViewRef.current !== "ai"
            ? {
                label: "查看回答",
                onClick: () => {
                  setActiveAgentSessionId(ev.session_id);
                  const dir = getViewIndex("ai") >= getViewIndex(activeViewRef.current) ? "forward" : "backward";
                  transitionView(() => setActiveView("ai"), dir);
                },
              }
            : undefined,
      });
    }).then((fn) => {
      unlistenFinish = fn;
    });

    return () => {
      unlistenStep?.();
      unlistenFinish?.();
    };
  }, []);

  // Silent startup update check -> pops centered UpdateModal with release notes
  React.useEffect(() => {
    if (!isTauri() || !appSettings || startupUpdateCheckedRef.current) return;
    startupUpdateCheckedRef.current = true;
    const ep = appSettings.updater_endpoint?.trim() || null;

    const timer = window.setTimeout(() => {
      apiCheckAppUpdate(ep)
        .then((res) => {
          if (!res.available) return;
          setAvailableUpdate(res);
          setUpdateError(null);
          setUpdateProgress(null);
          setUpdateModalOpen(true);
        })
        .catch(() => {
          // Silent on startup when update server is unreachable
        });
    }, 1000);

    return () => {
      window.clearTimeout(timer);
    };
  }, [appSettings]);

  // Listen to updater download/install progress while UpdateModal is installing
  React.useEffect(() => {
    if (!isTauri() || !installingUpdate) return;
    let unlisten: (() => void) | null = null;
    onAppUpdateProgress((p) => {
      setUpdateProgress(p);
    }).then((fn) => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
    };
  }, [installingUpdate]);

  const handleInstallModalUpdate = React.useCallback(() => {
    if (installingUpdate) return;
    setInstallingUpdate(true);
    setUpdateError(null);
    setUpdateProgress({ stage: "downloading", percent: 0 });
    apiInstallAppUpdate().catch((err) => {
      setInstallingUpdate(false);
      setUpdateError(`更新失败：${String(err)}`);
    });
  }, [installingUpdate]);

  const handleRemindLater = React.useCallback(() => {
    if (installingUpdate) return;
    setUpdateModalOpen(false);
  }, [installingUpdate]);

  const handleCloseOnboarding = React.useCallback(
    async (dontShowAgain: boolean) => {
      setOnboardingOpen(false);
      if (dontShowAgain) {
        try {
          window.localStorage.setItem(ONBOARDING_STORAGE_KEY, "1");
        } catch {}
        if (isTauri() && appSettings && !appSettings.onboarding_completed) {
          const next = { ...appSettings, onboarding_completed: true };
          setAppSettings(next);
          await apiSaveAppSettings(next).catch(() => {});
        }
      }
    },
    [appSettings],
  );

  const unreadCount = React.useMemo(
    () => events.filter((e) => !e.is_read).length,
    [events],
  );
  const hasApiKey = React.useMemo(
    () => hasEffectiveLlmConfig(appSettings),
    [appSettings],
  );

  return (
    <div className="min-h-screen bg-[var(--bg-canvas)] text-[var(--fg-primary)]">
      <TopBar
        activeView={activeView}
        onSelectView={navigate}
        activeCompany={activeCompany}
        watchlist={watchlist}
        onSelectCompany={(company) => {
          setActiveCompany(company);
        }}
        onOpenOnboarding={() => setOnboardingOpen(true)}
        unreadCount={unreadCount}
        runningAgentCount={Object.keys(runningAgentSessions).length}
        theme={theme}
        onToggleTheme={() => setTheme((t) => (t === "dark" ? "light" : "dark"))}
      />

      <main className="nbt-page-vt mx-auto w-full max-w-[1680px] px-3.5 py-3.5 xl:px-5 xl:py-4">
        {activeView === "watchlist" && (
          <WatchlistView
            watchlist={watchlist}
            events={events}
            activeCompanyId={activeCompany?.id ?? null}
            onSelectCompany={(company, gotoView) => {
              setActiveCompany(company);
              if (gotoView) navigate(gotoView);
            }}
            onRefreshAll={refreshAll}
          />
        )}

        {activeView === "valuation" && <ValuationView company={activeCompany} />}

        {activeView === "reader" && (
          <ReaderView
            company={activeCompany}
            jumpTarget={jumpTarget}
            onJumpConsumed={() => setJumpTarget(null)}
            pdfFilter={pdfFilter}
            onPdfFilterChange={setPdfFilter}
            hasApiKey={hasApiKey}
            onOpenSettings={() => navigate("settings")}
            onOpenAiResearch={() => navigate("ai")}
            onRefreshWatchlist={refreshAll}
          />
        )}

        {activeView === "metrics" && (
          <MetricsView
            company={activeCompany}
            pdfFilter={pdfFilter}
            onPdfFilterChange={setPdfFilter}
            hasApiKey={hasApiKey}
            onOpenSettings={() => navigate("settings")}
            onJumpToSource={(reportId, page, bbox, label) => {
              setJumpTarget({ reportId, page, bbox, label });
              navigate("reader");
            }}
          />
        )}

        {activeView === "matrix" && (
          <MatrixView
            company={activeCompany}
            watchlist={watchlist}
            pdfFilter={pdfFilter}
            onPdfFilterChange={setPdfFilter}
            hasApiKey={hasApiKey}
            onOpenSettings={() => navigate("settings")}
            onJumpToSource={(reportId, page, bbox, label) => {
              setJumpTarget({ reportId, page, bbox, label });
              navigate("reader");
            }}
          />
        )}

        {activeView === "diff" && (
          <DiffView
            company={activeCompany}
            pdfFilter={pdfFilter}
            onPdfFilterChange={setPdfFilter}
            hasApiKey={hasApiKey}
            onOpenSettings={() => navigate("settings")}
            onJumpToSource={(reportId, page, bbox, label) => {
              setJumpTarget({ reportId, page, bbox, label });
              navigate("reader");
            }}
          />
        )}

        {activeView === "ai" && (
          <AiAgentView
            company={activeCompany}
            activeSessionId={activeAgentSessionId}
            onSelectSessionId={setActiveAgentSessionId}
            runningSessions={runningAgentSessions}
            pdfFilter={pdfFilter}
            onPdfFilterChange={setPdfFilter}
            hasApiKey={hasApiKey}
            onOpenSettings={() => navigate("settings")}
            onJumpToSource={(reportId, page, bbox, label) => {
              setJumpTarget({ reportId, page, bbox, label });
              navigate("reader");
            }}
          />
        )}

        {activeView === "settings" && (
          <SettingsView
            activeCompany={activeCompany}
            onRefreshAll={refreshAll}
            onSettingsSaved={(s) => setAppSettings(s)}
            onUpdateAvailable={(res) => {
              setAvailableUpdate(res);
              setUpdateError(null);
              setUpdateProgress(null);
              setUpdateModalOpen(true);
            }}
          />
        )}
      </main>

      <OnboardingModal
        open={onboardingOpen}
        onClose={(dontShow) => void handleCloseOnboarding(dontShow)}
        onOpenSettings={(dontShow) => {
          void handleCloseOnboarding(dontShow);
          navigate("settings");
        }}
      />

      <UpdateModal
        open={updateModalOpen && !onboardingOpen}
        update={availableUpdate}
        installing={installingUpdate}
        progress={updateProgress}
        error={updateError}
        onUpdateNow={handleInstallModalUpdate}
        onRemindLater={handleRemindLater}
      />

      <Toaster
        theme={theme}
        position="bottom-right"
        closeButton
        toastOptions={{
          style: {
            background: "var(--bg-surface-elevated)",
            color: "var(--fg-primary)",
            border: "1px solid var(--border-strong)",
            borderRadius: "14px",
            padding: "12px 14px",
            fontSize: "12.5px",
            lineHeight: "1.45",
            boxShadow: "0 14px 36px rgba(0, 0, 0, 0.38)",
            maxWidth: "390px",
          },
        }}
      />
    </div>
  );
}
