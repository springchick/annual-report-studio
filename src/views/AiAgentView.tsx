import * as React from "react";
import { save } from "@tauri-apps/plugin-dialog";
import {
  BookOpen,
  Bookmark,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Download,
  ExternalLink,
  Globe,
  KeyRound,
  Loader2,
  Lock,
  MessageSquarePlus,
  Minimize2,
  PanelRightClose,
  PanelRightOpen,
  Pencil,
  Search,
  Send,
  ShieldCheck,
  Sparkles,
  Square,
  Trash2,
  Wrench,
  X,
  Zap,
} from "lucide-react";
import { toast } from "sonner";
import { PdfBboxViewer } from "@/components/pdf/PdfBboxViewer";
import { ResearchMarkdown } from "@/components/reader/ResearchMarkdown";
import { BentoCard } from "@/components/shared/BentoCard";
import {
  buildSlashCommands,
  buildSuggestedPrompts,
  filterSlashCommands,
  findCitationForToken,
  formatCacheHitSummary,
  formatToolArgumentsBrief,
  getAgentToolMeta,
  getSessionStatusMeta,
  mergeToolTrace,
  type SlashCommandItem,
} from "@/lib/agent-utils";
import { resolveCitationTarget, type ParsedCitationToken } from "@/lib/citations";
import { cn } from "@/lib/format";
import {
  apiCompactAgentSession,
  apiCreateAgentSession,
  apiDeleteAgentSession,
  apiExportAgentSessionMarkdown,
  apiGetAgentSessionMessages,
  apiGetAgentSkillDoc,
  apiGetApiUsageDashboard,
  apiListAgentSessions,
  apiListCompanyReports,
  apiListPlaybooks,
  apiReadReportPdfBytes,
  apiRenameAgentSession,
  apiSendAgentMessage,
  apiStopAgentRun,
  isTauri,
  onAgentRunFinished,
  onAgentStepEvent,
} from "@/lib/tauri";
import type {
  AgentMessage,
  AgentScopeMode,
  AgentSession,
  AgentSkillDoc,
  ApiUsageDashboard,
  BBox,
  Citation,
  Company,
  Playbook,
  ReportRecord,
} from "@/lib/types";

export interface AiAgentViewProps {
  company: Company | null;
  activeSessionId: string | null;
  onSelectSessionId: (sessionId: string | null) => void;
  runningSessions: Record<string, string>;
  pdfFilter: "original" | "paper" | "dark";
  onPdfFilterChange: (mode: "original" | "paper" | "dark") => void;
  hasApiKey: boolean;
  onOpenSettings: () => void;
  onJumpToSource: (reportId: string, page: number, bbox: BBox | null, label: string) => void;
}

export function AiAgentView({
  company,
  activeSessionId,
  onSelectSessionId,
  runningSessions,
  pdfFilter,
  onPdfFilterChange,
  hasApiKey,
  onOpenSettings,
  onJumpToSource,
}: AiAgentViewProps) {
  const [sessions, setSessions] = React.useState<AgentSession[]>([]);
  const [messages, setMessages] = React.useState<AgentMessage[]>([]);
  const [playbooks, setPlaybooks] = React.useState<Playbook[]>([]);
  const [companyReports, setCompanyReports] = React.useState<ReportRecord[]>([]);
  const [skillDoc, setSkillDoc] = React.useState<AgentSkillDoc | null>(null);
  const [skillModalOpen, setSkillModalOpen] = React.useState(false);

  // Default to cross-company global mode per user preference (with 1-click lock to current company)
  const [scopeMode, setScopeMode] = React.useState<AgentScopeMode>("global");
  const [inputText, setInputText] = React.useState("");
  const [sending, setSending] = React.useState(false);
  const [compacting, setCompacting] = React.useState(false);
  const [expandedTraces, setExpandedTraces] = React.useState<Record<string, boolean>>({});
  const [sidebarOpen, setSidebarOpen] = React.useState(true);
  const [sessionFilter, setSessionFilter] = React.useState("");
  const [renamingId, setRenamingId] = React.useState<string | null>(null);
  const [renameDraft, setRenameDraft] = React.useState("");
  const [copiedMsgId, setCopiedMsgId] = React.useState<string | null>(null);
  const [slashIndex, setSlashIndex] = React.useState(0);
  const [usageSummary, setUsageSummary] = React.useState<ApiUsageDashboard | null>(null);

  // Embedded right-side PDF bbox drawer
  const [showPdfDrawer, setShowPdfDrawer] = React.useState(false);
  const [previewReportId, setPreviewReportId] = React.useState<string | null>(null);
  const [previewPage, setPreviewPage] = React.useState(1);
  const [previewBbox, setPreviewBbox] = React.useState<BBox | null>(null);
  const [previewLabel, setPreviewLabel] = React.useState<string | null>(null);
  const [pdfBytes, setPdfBytes] = React.useState<Uint8Array | null>(null);
  const pdfCacheRef = React.useRef<Map<string, Uint8Array>>(new Map());

  const feedEndRef = React.useRef<HTMLDivElement | null>(null);
  const skillDialogRef = React.useRef<HTMLDialogElement | null>(null);
  const activeSessionIdRef = React.useRef<string | null>(activeSessionId);
  React.useEffect(() => {
    activeSessionIdRef.current = activeSessionId;
  }, [activeSessionId]);

  const loadSessions = React.useCallback(async () => {
    const list = await apiListAgentSessions(40);
    setSessions(list);
    if (!activeSessionIdRef.current && list.length > 0) {
      onSelectSessionId(list[0].id);
    }
    return list;
  }, [onSelectSessionId]);

  const loadMessages = React.useCallback(async (sid: string | null) => {
    if (!sid) {
      setMessages([]);
      return;
    }
    const list = await apiGetAgentSessionMessages(sid);
    setMessages(list);
  }, []);

  React.useEffect(() => {
    void loadSessions();
    apiListPlaybooks().then(setPlaybooks).catch(() => {});
    apiGetAgentSkillDoc().then(setSkillDoc).catch(() => {});
    apiGetApiUsageDashboard().then(setUsageSummary).catch(() => {});
  }, [loadSessions]);

  React.useEffect(() => {
    if (!company) {
      setCompanyReports([]);
      setScopeMode("global");
      return;
    }
    apiListCompanyReports(company.id).then(setCompanyReports).catch(() => {});
  }, [company?.id]);

  React.useEffect(() => {
    void loadMessages(activeSessionId);
    const activeSess = sessions.find((s) => s.id === activeSessionId);
    if (activeSess) {
      setScopeMode(activeSess.scope_mode === "global" ? "global" : "company");
    }
  }, [activeSessionId, loadMessages]);

  // Live background Agent step & completion subscription
  React.useEffect(() => {
    if (!isTauri()) return;
    let alive = true;
    let unlistenStep: (() => void) | null = null;
    let unlistenDone: (() => void) | null = null;

    onAgentStepEvent((ev) => {
      if (!alive) return;
      if (ev.session_id !== activeSessionIdRef.current) return;

      setMessages((prev) => {
        if (ev.assistant_message) {
          const exists = prev.some((m) => m.id === ev.assistant_message!.id);
          if (exists) {
            return prev.map((m) => (m.id === ev.assistant_message!.id ? ev.assistant_message! : m));
          }
          return [...prev, ev.assistant_message!];
        }
        if (ev.tool_trace) {
          return prev.map((m) =>
            m.id === ev.message_id
              ? { ...m, tool_calls: mergeToolTrace(m.tool_calls, ev.tool_trace!) }
              : m,
          );
        }
        return prev;
      });
    }).then((fn) => {
      unlistenStep = fn;
    });

    onAgentRunFinished((ev) => {
      if (!alive) return;
      void loadSessions();
      apiGetApiUsageDashboard().then(setUsageSummary).catch(() => {});
      if (ev.session_id === activeSessionIdRef.current) {
        void loadMessages(ev.session_id);
      }
    }).then((fn) => {
      unlistenDone = fn;
    });

    return () => {
      alive = false;
      unlistenStep?.();
      unlistenDone?.();
    };
  }, [loadSessions, loadMessages]);

  // Auto-scroll gently on new messages
  React.useEffect(() => {
    feedEndRef.current?.scrollIntoView({ behavior: "smooth", block: "end" });
  }, [messages.length]);

  // Load PDF bytes for right-side drawer with in-memory cache
  React.useEffect(() => {
    if (!showPdfDrawer || !previewReportId || !isTauri()) return;
    const cached = pdfCacheRef.current.get(previewReportId);
    if (cached) {
      setPdfBytes(cached);
      return;
    }
    let alive = true;
    apiReadReportPdfBytes(previewReportId)
      .then((bytes) => {
        pdfCacheRef.current.set(previewReportId, bytes);
        if (alive) setPdfBytes(bytes);
      })
      .catch((err) => toast.error(`加载 PDF 原页失败：${String(err)}`));
    return () => {
      alive = false;
    };
  }, [showPdfDrawer, previewReportId]);

  // Sync native <dialog> for AGENT_SKILL.md constitution viewer
  React.useEffect(() => {
    const dlg = skillDialogRef.current;
    if (!dlg) return;
    if (skillModalOpen && !dlg.open) {
      dlg.showModal();
    } else if (!skillModalOpen && dlg.open) {
      dlg.close();
    }
  }, [skillModalOpen]);

  const activeSession = React.useMemo(
    () => sessions.find((s) => s.id === activeSessionId) ?? null,
    [sessions, activeSessionId],
  );

  const filteredSessions = React.useMemo(() => {
    const q = sessionFilter.trim().toLowerCase();
    if (!q) return sessions;
    return sessions.filter(
      (s) =>
        s.title.toLowerCase().includes(q) ||
        (s.company_name?.toLowerCase().includes(q) ?? false),
    );
  }, [sessions, sessionFilter]);

  const allSlashCommands = React.useMemo(() => buildSlashCommands(playbooks), [playbooks]);
  const slashMatches = React.useMemo(
    () => filterSlashCommands(inputText, allSlashCommands),
    [inputText, allSlashCommands],
  );

  React.useEffect(() => {
    setSlashIndex(0);
  }, [inputText]);

  const sessionCacheSummary = React.useMemo(() => {
    if (!activeSession) return null;
    return formatCacheHitSummary(
      activeSession.total_prompt_tokens,
      activeSession.total_cached_tokens,
    );
  }, [activeSession]);

  const isCurrentSessionRunning = Boolean(
    (activeSessionId && activeSessionId in runningSessions) ||
      messages.some((m) => m.role === "assistant" && m.status === "running"),
  );

  const currentLiveStepLabel =
    (activeSessionId ? runningSessions[activeSessionId] : null) ?? "智能体正在执行只读检索…";

  const handleNewSession = async () => {
    if (!isTauri()) {
      onSelectSessionId(null);
      setMessages([]);
      return;
    }
    try {
      const created = await apiCreateAgentSession(
        scopeMode,
        scopeMode === "company" ? (company?.id ?? null) : null,
      );
      setSessions((prev) => [created, ...prev]);
      onSelectSessionId(created.id);
      setMessages([]);
    } catch (err) {
      toast.error(String(err));
    }
  };

  const handleDeleteSession = async (sid: string, e: React.MouseEvent) => {
    e.stopPropagation();
    try {
      await apiDeleteAgentSession(sid);
      setSessions((prev) => {
        const next = prev.filter((s) => s.id !== sid);
        if (activeSessionId === sid) {
          onSelectSessionId(next.length > 0 ? next[0].id : null);
        }
        return next;
      });
    } catch (err) {
      toast.error(String(err));
    }
  };

  const handleSend = async (rawText: string, skillSlug?: string) => {
    const text = rawText.trim();
    if (!text && !skillSlug) return;
    if (!isTauri()) {
      toast.error("请在桌面客户端中使用内置投研智能体");
      return;
    }
    if (scopeMode === "company" && !company && !activeSession?.company_id) {
      toast.warning("请先在顶栏选择标的，或切换到「全库跨公司对比」模式");
      return;
    }

    setSending(true);
    try {
      const targetCompanyId =
        scopeMode === "company"
          ? (company?.id ?? activeSession?.company_id ?? null)
          : null;
      const accepted = await apiSendAgentMessage({
        session_id: activeSessionId,
        scope_mode: scopeMode,
        company_id: targetCompanyId,
        report_id: companyReports[0]?.id ?? null,
        message: text,
        skill_slug: skillSlug ?? null,
      });
      setInputText("");
      onSelectSessionId(accepted.session.id);
      setSessions((prev) => {
        const filtered = prev.filter((s) => s.id !== accepted.session.id);
        return [accepted.session, ...filtered];
      });
      setMessages((prev) => {
        if (activeSessionId && activeSessionId !== accepted.session.id) {
          return [accepted.user_message, accepted.assistant_message];
        }
        return [...prev, accepted.user_message, accepted.assistant_message];
      });
    } catch (err) {
      toast.error(String(err));
    } finally {
      setSending(false);
    }
  };

  const handleStop = async () => {
    if (!activeSessionId) return;
    try {
      await apiStopAgentRun(activeSessionId);
      toast.message("已发送停止指令，正在安全收尾…");
    } catch (err) {
      toast.error(String(err));
    }
  };

  const handleCompactSession = async () => {
    if (!activeSessionId || !isTauri()) {
      toast.message("当前暂无可压缩的会话");
      return;
    }
    setCompacting(true);
    const tid = `compact-${activeSessionId}`;
    toast.loading("正在压缩长对话为冻结记忆锚点（保持前缀缓存命中）…", {
      id: tid,
      duration: Infinity,
    });
    try {
      const updated = await apiCompactAgentSession(activeSessionId);
      setSessions((prev) => prev.map((s) => (s.id === updated.id ? updated : s)));
      toast.success("上下文压缩完成，后续提问将从精炼锚点继续并命中前缀缓存", {
        id: tid,
        duration: 4000,
      });
    } catch (err) {
      toast.error(`压缩失败：${String(err)}`, { id: tid, duration: 5000 });
    } finally {
      setCompacting(false);
    }
  };

  const handleExportSession = async () => {
    if (!activeSessionId || !isTauri()) {
      toast.message("当前暂无可导出的会话");
      return;
    }
    try {
      const safeTitle = (activeSession?.title || "年报通投研对话").replace(/[\\/:*?"<>|]/g, "_");
      const outPath = await save({
        title: "导出投研对话为 Markdown 研报",
        defaultPath: `${safeTitle}.md`,
        filters: [{ name: "Markdown 文档", extensions: ["md"] }],
      });
      if (!outPath) return;
      const saved = await apiExportAgentSessionMarkdown(activeSessionId, outPath);
      toast.success(`已导出 Markdown 研报：${saved}`);
    } catch (err) {
      toast.error(`导出失败：${String(err)}`);
    }
  };

  const handleCommitRename = async (sid: string) => {
    const trimmed = renameDraft.trim();
    setRenamingId(null);
    if (!trimmed) return;
    try {
      const updated = await apiRenameAgentSession(sid, trimmed);
      setSessions((prev) => prev.map((s) => (s.id === updated.id ? updated : s)));
    } catch (err) {
      toast.error(String(err));
    }
  };

  const handleCopyMarkdown = async (msgId: string, md: string) => {
    try {
      await navigator.clipboard.writeText(md);
      setCopiedMsgId(msgId);
      window.setTimeout(() => {
        setCopiedMsgId((prev) => (prev === msgId ? null : prev));
      }, 1800);
    } catch {
      toast.error("复制失败");
    }
  };

  const executeSlashCommand = async (item: SlashCommandItem) => {
    setInputText("");
    if (item.kind === "skill") {
      const prompt =
        scopeMode === "company" && company
          ? `请对 ${company.name}（${company.code}）执行「${item.label}」深度分析，先查目录与财务指标台账，再结合年报原文给出带页码引用的研报结论。`
          : `请执行「${item.label}」深度分析，结合本地已入库年报与财务台账给出带页码引用的研报结论。`;
      await handleSend(prompt, item.actionId);
      return;
    }
    if (item.actionId === "compact") {
      await handleCompactSession();
    } else if (item.actionId === "export") {
      await handleExportSession();
    } else if (item.actionId === "clear") {
      await handleNewSession();
    } else if (item.actionId === "skill_doc") {
      setSkillModalOpen(true);
    }
  };

  const openCitationPreview = (
    reportId: string,
    page: number,
    bbox: BBox | null,
    label: string,
  ) => {
    setPreviewReportId(reportId);
    setPreviewPage(page);
    setPreviewBbox(bbox);
    setPreviewLabel(label);
    setShowPdfDrawer(true);
  };

  const handleInlineCitationClick = (
    token: ParsedCitationToken,
    msgCitations: Citation[],
  ) => {
    const direct = findCitationForToken(token.fiscalYear, token.page, msgCitations);
    if (direct) {
      openCitationPreview(direct.report_id, direct.page_number, direct.bbox, direct.label);
      return;
    }
    const resolved = resolveCitationTarget(
      token,
      msgCitations,
      companyReports,
      companyReports[0]?.id ?? null,
    );
    if (resolved) {
      openCitationPreview(resolved.reportId, resolved.page, resolved.bbox, resolved.label);
      return;
    }
    toast.message(`未在本地找到对应年报页：${token.label}`);
  };

  const suggestedPrompts = React.useMemo(
    () => buildSuggestedPrompts(company?.name ?? null, scopeMode),
    [company?.name, scopeMode],
  );

  return (
    <div className="flex h-[calc(100vh-5.5rem)] min-h-[420px] gap-3">
      {/* Left Collapsible Session & Guardrail Sidebar */}
      {sidebarOpen && (
        <BentoCard
          padding="sm"
          className="flex w-[264px] shrink-0 flex-col gap-2.5 overflow-hidden"
        >
          <div className="flex items-center justify-between gap-2">
            <button
              type="button"
              onClick={() => void handleNewSession()}
              className="inline-flex h-9 flex-1 items-center justify-center gap-1.5 rounded-xl border border-[var(--status-safe)]/45 bg-[var(--status-safe-soft)] px-3 text-xs font-medium text-[var(--status-safe)] transition-colors hover:opacity-90"
            >
              <MessageSquarePlus className="h-3.5 w-3.5" />
              <span>新建投研对话</span>
            </button>
          </div>

          {/* Read-Only Safety Badge + SKILL.md Constitution Entry */}
          <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-canvas)]/75 p-2.5 text-[11px]">
            <div className="flex items-center justify-between gap-1.5">
              <span className="inline-flex items-center gap-1 font-medium text-[var(--status-safe)]">
                <ShieldCheck className="h-3.5 w-3.5 shrink-0" />
                <span>纯只读投研智能体</span>
              </span>
              <span className="rounded-full border border-[var(--status-safe)]/35 bg-[var(--status-safe-soft)] px-1.5 py-0 text-[9.5px] font-medium text-[var(--status-safe)]">
                READ-ONLY
              </span>
            </div>
            <p className="mt-1 leading-relaxed text-[10.5px] text-[var(--fg-muted)]">
              仅可调用 8 个本地只读工具查库分析，绝不改动软件配置、API Key 或已锁定指标。
            </p>
            <button
              type="button"
              onClick={() => setSkillModalOpen(true)}
              className="mt-2 inline-flex w-full items-center justify-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] py-1 text-[10.5px] font-medium text-[var(--fg-secondary)] transition-colors hover:border-[var(--border-strong)] hover:text-[var(--fg-primary)]"
            >
              <BookOpen className="h-3 w-3" />
              <span>查看 AGENT_SKILL.md 边界守则</span>
            </button>
          </div>

          {/* Session List + Filter */}
          <div className="space-y-1.5">
            <div className="flex items-center justify-between px-1 text-[10.5px] font-medium text-[var(--fg-muted)]">
              <span>历史投研会话（{sessions.length}）</span>
              <span className="text-[10px]">SQLite 持久化</span>
            </div>
            <div className="relative">
              <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3 w-3 -translate-y-1/2 text-[var(--fg-muted)]" />
              <input
                value={sessionFilter}
                onChange={(e) => setSessionFilter(e.target.value)}
                placeholder="筛选历史会话…"
                className="h-7 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] pr-2.5 pl-7 text-[11px] text-[var(--fg-primary)] focus:border-[var(--status-safe)] focus:outline-none"
              />
            </div>
          </div>

          <div className="min-h-0 flex-1 space-y-1.5 overflow-auto pr-0.5">
            {filteredSessions.length === 0 ? (
              <p className="rounded-xl border border-dashed border-[var(--border-subtle)] p-3 text-center text-[11px] text-[var(--fg-muted)]">
                {sessions.length === 0
                  ? "暂无历史会话。点击右侧投研技能或输入 / 调出斜杠指令即可开始。"
                  : "未找到匹配的历史会话。"}
              </p>
            ) : (
              filteredSessions.map((s) => {
                const isActive = s.id === activeSessionId;
                const isRunning = s.id in runningSessions || s.status === "running";
                const meta = getSessionStatusMeta(isRunning ? "running" : s.status);
                const isRenaming = renamingId === s.id;
                return (
                  <div
                    key={s.id}
                    role="button"
                    tabIndex={0}
                    onClick={() => {
                      if (!isRenaming) onSelectSessionId(s.id);
                    }}
                    onKeyDown={(e) => {
                      if (!isRenaming && (e.key === "Enter" || e.key === " ")) {
                        e.preventDefault();
                        onSelectSessionId(s.id);
                      }
                    }}
                    className={cn(
                      "group flex cursor-pointer items-start justify-between gap-1.5 rounded-xl border px-2.5 py-2 text-left transition-colors",
                      isActive
                        ? "border-[var(--status-safe)]/55 bg-[var(--status-safe-soft)]/45 text-[var(--fg-primary)]"
                        : "border-[var(--border-subtle)] bg-[var(--bg-canvas)]/50 text-[var(--fg-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--fg-primary)]",
                    )}
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-1.5">
                        {isRunning ? (
                          <Loader2 className="h-3 w-3 shrink-0 animate-spin text-[var(--status-safe)]" />
                        ) : (
                          <span className={cn("h-1.5 w-1.5 shrink-0 rounded-full", meta.dotClass)} />
                        )}
                        {isRenaming ? (
                          <input
                            autoFocus
                            value={renameDraft}
                            onChange={(e) => setRenameDraft(e.target.value)}
                            onBlur={() => void handleCommitRename(s.id)}
                            onKeyDown={(e) => {
                              if (e.key === "Enter") void handleCommitRename(s.id);
                              if (e.key === "Escape") setRenamingId(null);
                            }}
                            onClick={(e) => e.stopPropagation()}
                            className="h-5 w-full rounded border border-[var(--status-safe)] bg-[var(--bg-canvas)] px-1.5 text-[11px] text-[var(--fg-primary)] focus:outline-none"
                          />
                        ) : (
                          <span className="truncate text-[11.5px] font-medium">{s.title}</span>
                        )}
                      </div>
                      <div className="mt-1 flex flex-wrap items-center gap-1.5 text-[10px] text-[var(--fg-muted)] tabular-nums">
                        <span className="rounded border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-1 py-0 text-[9.5px]">
                          {s.scope_mode === "global" ? "全库" : s.company_name || "单标的"}
                        </span>
                        <span>{s.message_count} 条</span>
                        {s.has_compacted_summary && (
                          <span className="rounded bg-[var(--status-asset-soft)] px-1 text-[9px] text-[var(--status-asset)]">
                            已压缩
                          </span>
                        )}
                      </div>
                    </div>
                    <div className="flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity group-hover:opacity-100">
                      <button
                        type="button"
                        title="重命名会话"
                        onClick={(e) => {
                          e.stopPropagation();
                          setRenamingId(s.id);
                          setRenameDraft(s.title);
                        }}
                        className="rounded-md p-1 text-[var(--fg-muted)] hover:bg-[var(--bg-surface-2)] hover:text-[var(--fg-primary)]"
                      >
                        <Pencil className="h-3 w-3" />
                      </button>
                      <button
                        type="button"
                        title="删除会话"
                        onClick={(e) => void handleDeleteSession(s.id, e)}
                        className="rounded-md p-1 text-[var(--fg-muted)] hover:bg-[var(--status-danger-soft)] hover:text-[var(--status-danger)]"
                      >
                        <Trash2 className="h-3 w-3" />
                      </button>
                    </div>
                  </div>
                );
              })
            )}
          </div>

          {/* Compact Today Cost & Cache Savings Footer Pill */}
          {usageSummary && (
            <button
              type="button"
              onClick={onOpenSettings}
              title="点击前往设置查看实时余额与完整账单"
              className="flex items-center justify-between gap-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-canvas)]/75 px-2.5 py-2 text-[10.5px] transition-colors hover:border-[var(--status-safe)]"
            >
              <span className="inline-flex items-center gap-1 text-[var(--fg-secondary)] tabular-nums">
                <Zap className="h-3 w-3 text-[var(--status-safe)]" />
                <span>今日 ¥{usageSummary.today.estimated_cost_cny.toFixed(4)}</span>
              </span>
              <span className="font-mono text-[10px] text-[var(--status-safe)] tabular-nums">
                省 ¥{usageSummary.today.cache_saved_cny.toFixed(4)}
              </span>
            </button>
          )}
        </BentoCard>
      )}

      {/* Center Main Conversation Workspace */}
      <div className="flex min-w-0 flex-1 flex-col gap-3">
        {/* Top Context & Scope Controls */}
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-[14px] border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-3.5 py-2 text-xs">
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              onClick={() => setSidebarOpen((v) => !v)}
              title={sidebarOpen ? "收起会话栏" : "展开会话栏"}
              className="inline-flex h-7 items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2 text-[11px] text-[var(--fg-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--fg-primary)]"
            >
              {sidebarOpen ? "收起列表" : `会话 (${sessions.length})`}
            </button>

            <div className="flex items-center gap-0.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-0.5 text-[11px]">
              <button
                type="button"
                disabled={!company}
                onClick={() => setScopeMode("company")}
                className={cn(
                  "inline-flex items-center gap-1 rounded-md px-2.5 py-1 transition-colors disabled:opacity-45",
                  scopeMode === "company"
                    ? "bg-[var(--status-safe-soft)] font-medium text-[var(--status-safe)]"
                    : "text-[var(--fg-muted)] hover:text-[var(--fg-primary)]",
                )}
              >
                <Lock className="h-3 w-3" />
                <span>{company ? `锁定 ${company.name}` : "单标的模式"}</span>
              </button>
              <button
                type="button"
                onClick={() => setScopeMode("global")}
                className={cn(
                  "inline-flex items-center gap-1 rounded-md px-2.5 py-1 transition-colors",
                  scopeMode === "global"
                    ? "bg-[var(--status-asset-soft)] font-medium text-[var(--status-asset)]"
                    : "text-[var(--fg-muted)] hover:text-[var(--fg-primary)]",
                )}
              >
                <Globe className="h-3 w-3" />
                <span>全库跨公司对比</span>
              </button>
            </div>

            {isCurrentSessionRunning && (
              <span className="inline-flex items-center gap-1.5 rounded-full border border-[var(--status-safe)]/40 bg-[var(--status-safe-soft)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--status-safe)]">
                <Loader2 className="h-3 w-3 animate-spin" />
                <span className="max-w-[240px] truncate">{currentLiveStepLabel}</span>
              </span>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            {sessionCacheSummary && (
              <span
                title="静态系统提示词 + 固定工具定义 + 增量追加对话前缀，自动命中 DeepSeek/OpenAI/Gemini 前缀缓存"
                className={cn(
                  "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[10.5px] font-medium tabular-nums",
                  sessionCacheSummary.hit
                    ? "border-[var(--status-safe)]/40 bg-[var(--status-safe-soft)] text-[var(--status-safe)]"
                    : "border-[var(--border-subtle)] bg-[var(--bg-canvas)] text-[var(--fg-muted)]",
                )}
              >
                <Zap className="h-3 w-3" />
                <span>{sessionCacheSummary.text}</span>
              </span>
            )}

            {activeSessionId && messages.length >= 2 && (
              <>
                <button
                  type="button"
                  disabled={compacting || isCurrentSessionRunning}
                  onClick={() => void handleCompactSession()}
                  title="压缩历史对话为冻结记忆锚点 (/compact)，降低 Token 消耗并保持前缀缓存命中"
                  className="inline-flex h-7 items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2 text-[11px] text-[var(--fg-secondary)] hover:border-[var(--status-asset)] hover:text-[var(--fg-primary)] disabled:opacity-45"
                >
                  {compacting ? (
                    <Loader2 className="h-3 w-3 animate-spin" />
                  ) : (
                    <Minimize2 className="h-3 w-3" />
                  )}
                  <span>压缩</span>
                </button>
                <button
                  type="button"
                  onClick={() => void handleExportSession()}
                  title="导出本会话为 Markdown 研报 (/export)"
                  className="inline-flex h-7 items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2 text-[11px] text-[var(--fg-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--fg-primary)]"
                >
                  <Download className="h-3 w-3" />
                  <span>导出</span>
                </button>
              </>
            )}

            {!hasApiKey && (
              <button
                type="button"
                onClick={onOpenSettings}
                className="inline-flex items-center gap-1 rounded-full border border-[var(--status-warn)]/45 bg-[var(--status-warn-soft)] px-2.5 py-1 text-[11px] font-medium text-[var(--status-warn)] hover:opacity-90"
              >
                <KeyRound className="h-3 w-3" />
                <span>未配 API Key（离线只读模式）</span>
              </button>
            )}

            <button
              type="button"
              onClick={() => setShowPdfDrawer((v) => !v)}
              className="inline-flex h-7 items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 text-[11px] text-[var(--fg-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--fg-primary)]"
            >
              {showPdfDrawer ? (
                <>
                  <PanelRightClose className="h-3.5 w-3.5" />
                  <span>收起 PDF 溯源</span>
                </>
              ) : (
                <>
                  <PanelRightOpen className="h-3.5 w-3.5" />
                  <span>PDF 原文抽屉</span>
                </>
              )}
            </button>
          </div>
        </div>

        {/* Message Stream + Empty Start Hub */}
        <BentoCard padding="md" className="flex min-h-0 flex-1 flex-col gap-3 overflow-hidden">
          <div className="min-h-0 flex-1 space-y-4 overflow-auto pr-1">
            {messages.length === 0 ? (
              <div className="mx-auto max-w-[780px] space-y-5 py-4">
                <div className="space-y-1.5 text-center">
                  <div className="mx-auto inline-flex items-center gap-1.5 rounded-full border border-[var(--status-safe)]/35 bg-[var(--status-safe-soft)] px-3 py-1 text-[11px] font-medium text-[var(--status-safe)]">
                    <Sparkles className="h-3.5 w-3.5" />
                    <span>年报通 · 内置纯只读投研智能体</span>
                  </div>
                  <h2 className="text-base font-semibold text-[var(--fg-primary)]">
                    {scopeMode === "global"
                      ? "全库跨公司自主投研对话"
                      : company
                        ? `围绕 ${company.name}（${company.code}）展开多步自主研读`
                        : "开始本地年报深度投研对话"}
                  </h2>
                  <p className="text-xs text-[var(--fg-muted)]">
                    智能体会自主查目录、核对 SQLite 财务台账、检索前七节正文或钻取附注原页，并支持后台运行——提问后可随时切去其他板块，完成后自动弹窗直达。
                  </p>
                </div>

                {/* Built-in Playbooks as 1-Click Agent Skills */}
                {playbooks.length > 0 && (
                  <div className="space-y-2">
                    <div className="flex items-center justify-between text-[11px] font-medium text-[var(--fg-secondary)]">
                      <span>一键投研技能（Skills）</span>
                      <span className="text-[10px] text-[var(--fg-muted)]">
                        点击即启动多步自主检索与核验
                      </span>
                    </div>
                    <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                      {playbooks.map((pb) => (
                        <button
                          key={pb.id}
                          type="button"
                          disabled={sending || isCurrentSessionRunning}
                          onClick={() =>
                            void handleSend(
                              company && scopeMode === "company"
                                ? `请对 ${company.name}（${company.code}）执行「${pb.name}」深度分析，先查目录与财务指标台账，再结合年报原文给出带页码引用的研报结论。`
                                : `请执行「${pb.name}」深度分析，结合本地已入库年报与财务台账给出带页码引用的研报结论。`,
                              pb.slug,
                            )
                          }
                          className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-canvas)]/75 p-3 text-left transition-colors hover:border-[var(--status-safe)] hover:bg-[var(--bg-surface-2)]/50 disabled:opacity-55"
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span className="inline-flex items-center gap-1.5 text-xs font-semibold text-[var(--fg-primary)]">
                              <Sparkles className="h-3.5 w-3.5 text-[var(--status-safe)]" />
                              {pb.name}
                            </span>
                            <span className="rounded-full border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-2 py-0.5 text-[9.5px] text-[var(--fg-muted)]">
                              {pb.category}
                            </span>
                          </div>
                          <p className="mt-1.5 line-clamp-2 text-[11px] leading-relaxed text-[var(--fg-muted)]">
                            {pb.description}
                          </p>
                        </button>
                      ))}
                    </div>
                  </div>
                )}

                {/* Suggested Starter Questions */}
                <div className="space-y-2">
                  <div className="text-[11px] font-medium text-[var(--fg-secondary)]">
                    推荐多步投研提问
                  </div>
                  <div className="space-y-1.5">
                    {suggestedPrompts.map((p, idx) => (
                      <button
                        key={idx}
                        type="button"
                        disabled={sending || isCurrentSessionRunning}
                        onClick={() => void handleSend(p)}
                        className="flex w-full items-center justify-between gap-2 rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-canvas)]/55 px-3 py-2 text-left text-xs text-[var(--fg-secondary)] transition-colors hover:border-[var(--border-strong)] hover:text-[var(--fg-primary)] disabled:opacity-55"
                      >
                        <span>{p}</span>
                        <Send className="h-3.5 w-3.5 shrink-0 text-[var(--fg-muted)]" />
                      </button>
                    ))}
                  </div>
                </div>
              </div>
            ) : (
              messages.map((m) => {
                if (m.role === "user") {
                  return (
                    <div key={m.id} className="flex justify-end">
                      <div className="max-w-[82%] rounded-2xl rounded-tr-md border border-[var(--status-safe)]/35 bg-[var(--status-safe-soft)]/55 px-3.5 py-2.5 text-xs leading-relaxed text-[var(--fg-primary)]">
                        {m.skill_slug && (
                          <div className="mb-1 inline-flex items-center gap-1 rounded-full border border-[var(--status-safe)]/40 bg-[var(--bg-canvas)]/60 px-2 py-0 text-[10px] font-medium text-[var(--status-safe)]">
                            <Sparkles className="h-2.5 w-2.5" />
                            <span>Skill · {m.skill_slug}</span>
                          </div>
                        )}
                        <div className="whitespace-pre-wrap">{m.content_md}</div>
                      </div>
                    </div>
                  );
                }

                const isMsgRunning = m.status === "running";
                const traceOpen = expandedTraces[m.id] ?? isMsgRunning;

                return (
                  <div
                    key={m.id}
                    className="space-y-2.5 rounded-2xl border border-[var(--border-subtle)] bg-[var(--bg-canvas)]/70 p-4 text-xs"
                  >
                    {/* Header bar */}
                    <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border-subtle)] pb-2 text-[10.5px] text-[var(--fg-muted)]">
                      <div className="flex items-center gap-1.5">
                        {isMsgRunning ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin text-[var(--status-safe)]" />
                        ) : (
                          <Sparkles className="h-3.5 w-3.5 text-[var(--status-safe)]" />
                        )}
                        <span className="font-medium text-[var(--fg-primary)]">
                          年报通只读投研智能体
                        </span>
                        {m.provider_used && (
                          <span className="rounded border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-1.5 py-0 font-mono text-[9.5px]">
                            {m.provider_used}
                          </span>
                        )}
                      </div>
                      <div className="flex items-center gap-2 tabular-nums">
                        {(() => {
                          const msgCache = formatCacheHitSummary(m.prompt_tokens, m.cached_tokens);
                          return msgCache ? (
                            <span
                              className={cn(
                                "inline-flex items-center gap-1 rounded-full border px-1.5 py-0 text-[9.5px]",
                                msgCache.hit
                                  ? "border-[var(--status-safe)]/35 bg-[var(--status-safe-soft)] text-[var(--status-safe)]"
                                  : "border-[var(--border-subtle)] bg-[var(--bg-surface-1)] text-[var(--fg-muted)]",
                              )}
                            >
                              <Zap className="h-2.5 w-2.5" />
                              {msgCache.text}
                            </span>
                          ) : null;
                        })()}
                        <span>
                          {isMsgRunning
                            ? "后台分析中 · 切去其他板块不会中断"
                            : `${m.tool_calls.length} 次只读工具 · ${m.citations.length} 处原文引用`}
                        </span>
                        {!isMsgRunning && m.content_md && (
                          <button
                            type="button"
                            onClick={() => void handleCopyMarkdown(m.id, m.content_md)}
                            title="复制本条研报 Markdown"
                            className="inline-flex items-center gap-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-1.5 py-0.5 text-[10px] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]"
                          >
                            {copiedMsgId === m.id ? (
                              <>
                                <Check className="h-2.5 w-2.5 text-[var(--status-safe)]" />
                                <span className="text-[var(--status-safe)]">已复制</span>
                              </>
                            ) : (
                              <>
                                <Copy className="h-2.5 w-2.5" />
                                <span>复制</span>
                              </>
                            )}
                          </button>
                        )}
                      </div>
                    </div>

                    {/* Collapsible Tool-Call Trace Accordion */}
                    {m.tool_calls.length > 0 && (
                      <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-surface-1)]/80">
                        <button
                          type="button"
                          onClick={() =>
                            setExpandedTraces((prev) => ({ ...prev, [m.id]: !traceOpen }))
                          }
                          className="flex w-full items-center justify-between gap-2 px-3 py-2 text-[11px] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]"
                        >
                          <span className="inline-flex items-center gap-1.5 font-medium">
                            {traceOpen ? (
                              <ChevronDown className="h-3.5 w-3.5" />
                            ) : (
                              <ChevronRight className="h-3.5 w-3.5" />
                            )}
                            <Wrench className="h-3 w-3 text-[var(--status-asset)]" />
                            <span>自主只读工具调用轨迹（{m.tool_calls.length} 步）</span>
                          </span>
                          <span className="text-[10px] text-[var(--fg-muted)]">
                            {traceOpen ? "收起" : "展开查看"}
                          </span>
                        </button>
                        {traceOpen && (
                          <div className="space-y-1.5 border-t border-[var(--border-subtle)] p-2.5">
                            {m.tool_calls.map((tc, i) => {
                              const meta = getAgentToolMeta(tc.tool_name);
                              return (
                                <div
                                  key={`${tc.call_id}-${i}`}
                                  className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 py-1.5 text-[11px]"
                                >
                                  <div className="flex min-w-0 flex-1 items-center gap-2">
                                    {tc.status === "running" ? (
                                      <Loader2 className="h-3 w-3 shrink-0 animate-spin text-[var(--status-safe)]" />
                                    ) : (
                                      <span
                                        className={cn(
                                          "h-1.5 w-1.5 shrink-0 rounded-full",
                                          tc.status === "ok"
                                            ? "bg-[var(--status-safe)]"
                                            : "bg-[var(--status-danger)]",
                                        )}
                                      />
                                    )}
                                    <span className="shrink-0 rounded border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-1.5 py-0 text-[9.5px] text-[var(--fg-secondary)]">
                                      {meta.category}
                                    </span>
                                    <span className="shrink-0 font-medium text-[var(--fg-primary)]">
                                      {meta.label}
                                    </span>
                                    <span className="truncate font-mono text-[10px] text-[var(--fg-muted)]">
                                      {formatToolArgumentsBrief(tc.arguments_json)}
                                    </span>
                                  </div>
                                  <div className="flex shrink-0 items-center gap-2 text-[10px] text-[var(--fg-muted)] tabular-nums">
                                    <span className="max-w-[220px] truncate text-[var(--fg-secondary)]">
                                      {tc.result_summary}
                                    </span>
                                    {tc.elapsed_ms > 0 && <span>{tc.elapsed_ms}ms</span>}
                                  </div>
                                </div>
                              );
                            })}
                          </div>
                        )}
                      </div>
                    )}

                    {/* Running State Placeholder or Rendered Markdown */}
                    {isMsgRunning && !m.content_md ? (
                      <div className="flex items-center gap-2 py-2 text-xs text-[var(--fg-secondary)]">
                        <Loader2 className="h-4 w-4 animate-spin text-[var(--status-safe)]" />
                        <span>{currentLiveStepLabel}</span>
                      </div>
                    ) : (
                      <ResearchMarkdown
                        markdown={m.content_md}
                        onCitationClick={(tok) => handleInlineCitationClick(tok, m.citations)}
                      />
                    )}

                    {/* Clickable Citation Chips */}
                    {m.citations.length > 0 && (
                      <div className="space-y-1.5 border-t border-[var(--border-subtle)] pt-2.5">
                        <div className="text-[10px] text-[var(--fg-muted)]">
                          原文溯源证据（点击右侧直接跳页框选 · 共 {m.citations.length} 处）
                        </div>
                        <div className="flex flex-wrap gap-1.5">
                          {m.citations.slice(0, 20).map((c, idx) => (
                            <button
                              key={`${c.report_id}-${c.page_number}-${idx}`}
                              type="button"
                              onClick={() =>
                                openCitationPreview(c.report_id, c.page_number, c.bbox, c.label)
                              }
                              className="inline-flex items-center gap-1 rounded-full border border-[var(--status-warn)]/40 bg-[var(--status-warn-soft)] px-2 py-0.5 text-[10px] font-medium text-[var(--status-warn)] hover:opacity-85 tabular-nums"
                            >
                              <Bookmark className="h-2.5 w-2.5" />
                              <span>{c.label}</span>
                            </button>
                          ))}
                        </div>
                      </div>
                    )}
                  </div>
                );
              })
            )}
            <div ref={feedEndRef} />
          </div>

          {/* Bottom Composer + Compact Skills Bar + Native Slash Command Menu */}
          <div className="relative space-y-2 border-t border-[var(--border-subtle)] pt-2.5">
            {slashMatches.length > 0 && !isCurrentSessionRunning && (
              <div className="absolute right-0 bottom-full left-0 z-30 mb-2 max-h-[250px] overflow-auto rounded-xl border border-[var(--border-strong)] bg-[var(--bg-surface-elevated)] p-1.5 shadow-2xl">
                <div className="flex items-center justify-between px-2.5 py-1 text-[10px] font-medium text-[var(--fg-muted)]">
                  <span>斜杠快捷指令（↑↓ 选择 · Enter 执行 · Esc 关闭）</span>
                  <span>{slashMatches.length} 项</span>
                </div>
                {slashMatches.map((item, idx) => (
                  <button
                    key={`${item.kind}-${item.actionId}`}
                    type="button"
                    onMouseEnter={() => setSlashIndex(idx)}
                    onClick={() => void executeSlashCommand(item)}
                    className={cn(
                      "flex w-full items-center justify-between gap-3 rounded-lg px-2.5 py-2 text-left text-xs transition-colors",
                      idx === slashIndex
                        ? "bg-[var(--status-safe-soft)] text-[var(--fg-primary)]"
                        : "text-[var(--fg-secondary)] hover:bg-[var(--bg-surface-2)]",
                    )}
                  >
                    <div className="flex min-w-0 items-center gap-2">
                      <code className="shrink-0 rounded border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-1.5 py-0.5 font-mono text-[11px] font-medium text-[var(--status-safe)]">
                        {item.cmd}
                      </code>
                      <span className="shrink-0 font-medium text-[var(--fg-primary)]">
                        {item.label}
                      </span>
                      <span className="truncate text-[11px] text-[var(--fg-muted)]">
                        {item.description}
                      </span>
                    </div>
                    <span className="shrink-0 rounded-full border border-[var(--border-subtle)] px-1.5 py-0 text-[9.5px] text-[var(--fg-muted)]">
                      {item.kind === "skill" ? "投研技能" : "会话命令"}
                    </span>
                  </button>
                ))}
              </div>
            )}

            {messages.length > 0 && playbooks.length > 0 && (
              <div className="flex flex-wrap items-center gap-1.5 text-[10.5px]">
                <span className="text-[var(--fg-muted)]">快捷技能（或输入 / 呼出指令）：</span>
                {playbooks.map((pb) => (
                  <button
                    key={pb.id}
                    type="button"
                    disabled={sending || isCurrentSessionRunning}
                    onClick={() =>
                      void handleSend(
                        `请继续围绕当前标的执行投研技能「${pb.name}」，附带原文页码引用。`,
                        pb.slug,
                      )
                    }
                    className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2 py-0.5 text-[var(--fg-secondary)] transition-colors hover:border-[var(--status-safe)] hover:text-[var(--status-safe)] disabled:opacity-45"
                  >
                    <Sparkles className="h-2.5 w-2.5" />
                    <span>{pb.name}</span>
                  </button>
                ))}
              </div>
            )}

            <form
              onSubmit={(e) => {
                e.preventDefault();
                if (isCurrentSessionRunning) return;
                if (slashMatches.length > 0 && inputText.trim().startsWith("/")) {
                  const exact = slashMatches[slashIndex] ?? slashMatches[0];
                  if (exact) {
                    void executeSlashCommand(exact);
                    return;
                  }
                }
                if (inputText.trim()) {
                  void handleSend(inputText);
                }
              }}
              className="flex items-end gap-2"
            >
              <textarea
                rows={2}
                value={inputText}
                onChange={(e) => setInputText(e.target.value)}
                onKeyDown={(e) => {
                  if (slashMatches.length > 0 && !isCurrentSessionRunning) {
                    if (e.key === "ArrowDown") {
                      e.preventDefault();
                      setSlashIndex((i) => (i + 1) % slashMatches.length);
                      return;
                    }
                    if (e.key === "ArrowUp") {
                      e.preventDefault();
                      setSlashIndex((i) => (i - 1 + slashMatches.length) % slashMatches.length);
                      return;
                    }
                    if (e.key === "Escape") {
                      e.preventDefault();
                      setInputText("");
                      return;
                    }
                  }
                  if (e.key === "Enter" && !e.shiftKey) {
                    e.preventDefault();
                    if (isCurrentSessionRunning) return;
                    if (slashMatches.length > 0 && inputText.trim().startsWith("/")) {
                      const chosen = slashMatches[slashIndex] ?? slashMatches[0];
                      if (chosen) {
                        void executeSlashCommand(chosen);
                        return;
                      }
                    }
                    if (inputText.trim()) {
                      void handleSend(inputText);
                    }
                  }
                }}
                placeholder={
                  scopeMode === "global"
                    ? "跨公司投研提问，或输入 / 呼出技能与 /compact（Enter 发送，后台保活）…"
                    : company
                      ? `提问 ${company.name}，或输入 / 呼出技能与 /compact（Enter 发送，后台保活）…`
                      : "输入投研问题或 / 快捷指令（Enter 发送）…"
                }
                className="min-h-[54px] flex-1 resize-none rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-3 py-2 text-xs leading-relaxed text-[var(--fg-primary)] focus:border-[var(--status-safe)] focus:outline-none"
              />

              {isCurrentSessionRunning ? (
                <button
                  type="button"
                  onClick={() => void handleStop()}
                  className="inline-flex h-[54px] shrink-0 items-center gap-1.5 rounded-xl border border-[var(--status-danger)]/50 bg-[var(--status-danger-soft)] px-4 text-xs font-medium text-[var(--status-danger)] hover:opacity-90"
                >
                  <Square className="h-3.5 w-3.5 fill-current" />
                  <span>停止</span>
                </button>
              ) : (
                <button
                  type="submit"
                  disabled={sending || !inputText.trim()}
                  className="inline-flex h-[54px] shrink-0 items-center gap-1.5 rounded-xl border border-[var(--status-safe)]/50 bg-[var(--status-safe-soft)] px-4 text-xs font-medium text-[var(--status-safe)] transition-colors hover:opacity-90 disabled:opacity-45"
                >
                  {sending ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Send className="h-3.5 w-3.5" />
                  )}
                  <span>发送</span>
                </button>
              )}
            </form>
          </div>
        </BentoCard>
      </div>

      {/* Right Collapsible PDF BBox Source Drawer */}
      {showPdfDrawer && (
        <div className="flex w-[44%] min-w-[400px] shrink-0 flex-col gap-2">
          <div className="flex items-center justify-between gap-2 rounded-[14px] border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-3 py-2 text-xs">
            <div className="flex min-w-0 items-center gap-2">
              <Bookmark className="h-3.5 w-3.5 shrink-0 text-[var(--status-warn)]" />
              <span className="truncate font-medium text-[var(--fg-primary)]">
                {previewLabel || "点击回答中的 [YYYY年报 Pxx] 角标定位原文"}
              </span>
            </div>
            <div className="flex shrink-0 items-center gap-1.5">
              {previewReportId && (
                <button
                  type="button"
                  onClick={() =>
                    onJumpToSource(
                      previewReportId,
                      previewPage,
                      previewBbox,
                      previewLabel || `P${previewPage}`,
                    )
                  }
                  className="inline-flex items-center gap-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2 py-1 text-[11px] text-[var(--fg-secondary)] hover:border-[var(--status-safe)] hover:text-[var(--fg-primary)]"
                >
                  <ExternalLink className="h-3 w-3" />
                  <span>研读台打开</span>
                </button>
              )}
              <button
                type="button"
                onClick={() => setShowPdfDrawer(false)}
                className="inline-flex h-7 w-7 items-center justify-center rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] text-[var(--fg-muted)] hover:text-[var(--fg-primary)]"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>

          <div className="min-h-0 flex-1">
            <PdfBboxViewer
              pdfBytes={pdfBytes}
              pageNumber={previewPage}
              onPageChange={setPreviewPage}
              highlightBbox={previewBbox}
              highlightLabel={previewLabel}
              filterMode={pdfFilter}
              onFilterModeChange={onPdfFilterChange}
            />
          </div>
        </div>
      )}

      {/* Native <dialog> displaying embedded AGENT_SKILL.md constitution & read-only guardrails */}
      <dialog
        ref={skillDialogRef}
        onClose={() => setSkillModalOpen(false)}
        className="m-auto w-[min(720px,92vw)] rounded-2xl border border-[var(--border-strong)] bg-[var(--bg-surface-elevated)] p-0 text-[var(--fg-primary)] shadow-2xl backdrop:bg-[var(--backdrop-scrim)]"
      >
        <div className="flex items-center justify-between border-b border-[var(--border-subtle)] px-5 py-3.5">
          <div className="flex items-center gap-2">
            <ShieldCheck className="h-4 w-4 text-[var(--status-safe)]" />
            <h3 className="text-sm font-semibold">
              {skillDoc?.title || "年报通 · 内置纯只读投研智能体守则"}
            </h3>
            <span className="rounded-full border border-[var(--status-safe)]/40 bg-[var(--status-safe-soft)] px-2 py-0.5 font-mono text-[10px] text-[var(--status-safe)]">
              READ-ONLY · v{skillDoc?.version || "0.3.0"}
            </span>
          </div>
          <button
            type="button"
            onClick={() => setSkillModalOpen(false)}
            className="inline-flex h-8 w-8 items-center justify-center rounded-lg border border-[var(--border-subtle)] text-[var(--fg-muted)] hover:text-[var(--fg-primary)]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="max-h-[72vh] space-y-4 overflow-auto p-5 text-xs">
          {skillDoc && (
            <>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="rounded-xl border border-[var(--status-safe)]/30 bg-[var(--status-safe-soft)]/30 p-3">
                  <div className="font-semibold text-[var(--status-safe)]">
                    允许调用的只读工具（{skillDoc.allowed_tools.length}）
                  </div>
                  <ul className="mt-1.5 space-y-1 text-[11px] text-[var(--fg-secondary)]">
                    {skillDoc.allowed_tools.map((t) => {
                      const meta = getAgentToolMeta(t);
                      return (
                        <li key={t} className="flex items-center justify-between gap-2">
                          <span>{meta.label}</span>
                          <code className="font-mono text-[10px] text-[var(--fg-muted)]">{t}</code>
                        </li>
                      );
                    })}
                  </ul>
                </div>

                <div className="rounded-xl border border-[var(--status-danger)]/30 bg-[var(--status-danger-soft)]/30 p-3">
                  <div className="font-semibold text-[var(--status-danger)]">
                    硬性安全禁止边界
                  </div>
                  <ul className="mt-1.5 list-disc space-y-1.5 pl-4 text-[11px] leading-relaxed text-[var(--fg-secondary)]">
                    {skillDoc.forbidden_actions.map((item, idx) => (
                      <li key={idx}>{item}</li>
                    ))}
                  </ul>
                </div>
              </div>

              <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-4">
                <div className="mb-2 text-[10.5px] font-medium text-[var(--fg-muted)]">
                  完整内置守则（AGENT_SKILL.md）
                </div>
                <ResearchMarkdown markdown={skillDoc.markdown} onCitationClick={() => {}} />
              </div>
            </>
          )}
        </div>
      </dialog>
    </div>
  );
}
