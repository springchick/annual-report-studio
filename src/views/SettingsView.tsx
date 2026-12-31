import * as React from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import {
  CheckCircle2,
  Coins,
  Copy,
  Cpu,
  DownloadCloud,
  Loader2,
  Package,
  RefreshCw,
  ShieldAlert,
  Sparkles,
  Trash2,
  Wifi,
  Zap,
} from "lucide-react";
import { toast } from "sonner";
import { BentoCard } from "@/components/shared/BentoCard";
import { formatTokenCompact } from "@/lib/agent-utils";
import { applyApiKeyAutoDetect, applyProviderSwitch } from "@/lib/settings-helpers";
import {
  apiCheckAppUpdate,
  apiClearApiUsageLogs,
  apiExportCompanyFinpack,
  apiFetchApiBalance,
  apiGetApiUsageDashboard,
  apiGetAppSettings,
  apiGetEmbedderStatus,
  apiGetMcpConfigSnippet,
  apiImportCompanyFinpack,
  apiInstallAppUpdate,
  apiSaveAppSettings,
  apiTestLlmConnection,
  apiTestLocalEmbedding,
  isTauri,
  onAppUpdateProgress,
} from "@/lib/tauri";
import type {
  ApiBalanceSnapshot,
  ApiUsageDashboard,
  AppSettings,
  AppUpdateCheckResult,
  Company,
  EmbedderStatus,
} from "@/lib/types";

interface SettingsViewProps {
  activeCompany: Company | null;
  onRefreshAll: () => Promise<void>;
  onSettingsSaved?: (settings: AppSettings) => void;
  onUpdateAvailable?: (update: AppUpdateCheckResult) => void;
}

export function SettingsView({
  activeCompany,
  onRefreshAll,
  onSettingsSaved,
  onUpdateAvailable,
}: SettingsViewProps) {
  const [settings, setSettings] = React.useState<AppSettings>({
    llm_provider: "none",
    llm_api_key: "",
    llm_base_url: "https://api.deepseek.com/v1",
    llm_model: "deepseek-flash",
    llm_fast_model: "deepseek-flash",
    vision_enabled: false,
    vision_provider: "",
    vision_api_key: "",
    vision_base_url: "",
    vision_model: "",
    theme: "dark",
    pdf_filter: "original",
    updater_endpoint: "",
    onboarding_completed: false,
    dev_env_fallback_active: false,
    dev_env_fallback_provider: "",
  });
  const [status, setStatus] = React.useState<EmbedderStatus | null>(null);
  const [mcpSnippet, setMcpSnippet] = React.useState("");
  const [testOut, setTestOut] = React.useState<string | null>(null);
  const [testing, setTesting] = React.useState(false);

  const [testingLlm, setTestingLlm] = React.useState(false);
  const [llmTestResult, setLlmTestResult] = React.useState<{ ok: boolean; text: string } | null>(
    null,
  );

  const [checkingUpdate, setCheckingUpdate] = React.useState(false);
  const [installingUpdate, setInstallingUpdate] = React.useState(false);
  const [updateInfo, setUpdateInfo] = React.useState<AppUpdateCheckResult | null>(null);
  const [updatePct, setUpdatePct] = React.useState<number | null>(null);

  const [usageDashboard, setUsageDashboard] = React.useState<ApiUsageDashboard | null>(null);
  const [balance, setBalance] = React.useState<ApiBalanceSnapshot | null>(null);
  const [fetchingBalance, setFetchingBalance] = React.useState(false);

  const refreshUsageAndBalance = React.useCallback(
    async (overrideSettings?: AppSettings | null, silent = false) => {
      try {
        const dash = await apiGetApiUsageDashboard();
        setUsageDashboard(dash);
      } catch {}
      if (!isTauri()) return;
      setFetchingBalance(true);
      try {
        const snap = await apiFetchApiBalance(overrideSettings ?? null);
        setBalance(snap);
        if (!silent && snap.supported && snap.total_balance !== null) {
          toast.success(
            `已刷新账户余额：${snap.currency === "USD" ? "$" : "¥"}${snap.total_balance.toFixed(2)}`,
          );
        }
      } catch (err) {
        if (!silent) {
          toast.error(`查询余额失败：${String(err)}`);
        }
      } finally {
        setFetchingBalance(false);
      }
    },
    [],
  );

  React.useEffect(() => {
    apiGetAppSettings()
      .then((s) => {
        setSettings(s);
        void refreshUsageAndBalance(s, true);
      })
      .catch(() => {});
    apiGetEmbedderStatus().then(setStatus).catch(() => {});
    apiGetMcpConfigSnippet().then(setMcpSnippet).catch(() => {});
  }, [refreshUsageAndBalance]);

  React.useEffect(() => {
    if (!isTauri()) return;
    let unlisten: (() => void) | null = null;
    onAppUpdateProgress((p) => {
      if (typeof p.percent === "number") setUpdatePct(p.percent);
    }).then((fn) => {
      unlisten = fn;
    });
    return () => {
      unlisten?.();
    };
  }, []);

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    try {
      const saved = await apiSaveAppSettings(settings);
      setSettings(saved);
      onSettingsSaved?.(saved);
      toast.success("设置已保存到本地 SQLite");
    } catch (err) {
      toast.error(String(err));
    }
  };

  const handleTestLlm = async () => {
    setTestingLlm(true);
    setLlmTestResult(null);
    const toastId = "test-llm-conn";
    toast.loading("正在测试 API 连通性…", {
      id: toastId,
      description: `模型：${settings.llm_model || "deepseek-flash"}`,
      duration: Infinity,
    });
    try {
      const res = await apiTestLlmConnection(settings);
      const msg = `连通成功（${res.model} · ${res.elapsed_ms}ms · 来源：${res.key_source}）`;
      setLlmTestResult({ ok: true, text: msg });
      toast.success("API 连通性正常", { id: toastId, description: msg, duration: 4500 });
    } catch (err) {
      const msg = String(err);
      setLlmTestResult({ ok: false, text: msg });
      toast.error("API 连通测试失败", { id: toastId, description: msg, duration: 6000 });
    } finally {
      setTestingLlm(false);
    }
  };

  const handleTestEmbedding = async () => {
    setTesting(true);
    try {
      const res = await apiTestLocalEmbedding("贵州茅台 2024 年度现金分红与自由现金流");
      const engine = res.provider ? ` · 引擎 ${res.provider}` : "";
      setTestOut(`推理成功：维度 ${res.dim} · 耗时 ${res.elapsed_ms}ms${engine}`);
      toast.success(`离线 ONNX 推理正常（${res.elapsed_ms}ms${engine}）`);
    } catch (e) {
      setTestOut(`推理失败：${String(e)}`);
      toast.error(String(e));
    } finally {
      setTesting(false);
    }
  };

  const handleCheckUpdate = async () => {
    const ep = settings.updater_endpoint.trim();
    setCheckingUpdate(true);
    const toastId = "check-app-update";
    toast.loading("正在检查应用更新…", {
      id: toastId,
      description: ep ? "使用自定义更新源" : "使用内置官方签名更新源",
      duration: Infinity,
    });
    try {
      const saved = await apiSaveAppSettings(settings);
      setSettings(saved);
      onSettingsSaved?.(saved);

      const res = await apiCheckAppUpdate(ep || null);
      setUpdateInfo(res);
      if (res.available) {
        toast.dismiss(toastId);
        if (onUpdateAvailable) {
          onUpdateAvailable(res);
        } else {
          toast.info(`发现新版本 v${res.version}`, {
            id: toastId,
            description: res.notes || "点击卡片「立即下载并静默更新重启」完成签名校验升级",
            duration: 6000,
          });
        }
      } else {
        toast.success(`当前已是最新版本（v${res.current_version}）`, {
          id: toastId,
          duration: 3500,
        });
      }
    } catch (err) {
      toast.error(`检查更新失败：${String(err)}`, { id: toastId, duration: 6000 });
    } finally {
      setCheckingUpdate(false);
    }
  };

  const handleInstallUpdate = async () => {
    setInstallingUpdate(true);
    setUpdatePct(0);
    const toastId = "install-app-update";
    toast.loading("正在下载签名更新包…", {
      id: toastId,
      description: "校验通过后将静默覆盖替换并自动重启（保留 SQLite 与年报）",
      duration: Infinity,
    });
    try {
      await apiInstallAppUpdate();
    } catch (err) {
      setInstallingUpdate(false);
      toast.error(`更新失败：${String(err)}`, { id: toastId, duration: 8000 });
    }
  };

  const handleCopyMcp = async () => {
    await navigator.clipboard.writeText(mcpSnippet);
    toast.success("已复制 MCP 配置 JSON，可直接粘贴至 Antigravity / Claude Code");
  };

  const handleExportFinpack = async () => {
    if (!activeCompany || !isTauri()) return;
    const outPath = await save({
      defaultPath: `${activeCompany.code}_${activeCompany.name}.finpack`,
      filters: [{ name: "年报通知识包", extensions: ["finpack"] }],
    });
    if (!outPath) return;
    try {
      const s = await apiExportCompanyFinpack(activeCompany.id, outPath);
      toast.success(
        `导出成功：${s.report_count} 份年报 · ${s.chunk_count} 切片 · ${s.embedding_count} 向量`,
      );
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleImportFinpack = async () => {
    if (!isTauri()) return;
    const picked = await open({
      multiple: false,
      filters: [{ name: "年报通知识包", extensions: ["finpack"] }],
    });
    if (!picked || typeof picked !== "string") return;
    try {
      const s = await apiImportCompanyFinpack(picked);
      toast.success(`已导入 ${s.company_name} (${s.company_code}) · ${s.chunk_count} 切片`);
      await onRefreshAll();
    } catch (e) {
      toast.error(String(e));
    }
  };

  return (
    <div className="grid grid-cols-1 gap-5 lg:grid-cols-2">
      {/* Paid API Settings */}
      <BentoCard padding="md" className="space-y-4">
        <div className="flex items-start justify-between gap-2">
          <div>
            <h2 className="text-base font-semibold text-[var(--fg-primary)]">付费 API 路由</h2>
            <p className="text-xs text-[var(--fg-muted)]">
              留空 API Key 时自动启用本地离线混合检索直出模式
            </p>
          </div>
          <span className="inline-flex items-center gap-1 rounded-full border border-[var(--status-warn)]/40 bg-[var(--status-warn-soft)] px-2 py-0.5 text-[10px] text-[var(--status-warn)]">
            <ShieldAlert className="h-3 w-3" /> 合规直连
          </span>
        </div>

        {settings.dev_env_fallback_active && !settings.llm_api_key.trim() && (
          <div className="flex items-start gap-2 rounded-lg border border-[var(--status-safe)]/35 bg-[var(--status-safe-soft)] px-3 py-2 text-[11px] text-[var(--status-safe)]">
            <Sparkles className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span>
              当前为本地开发/测试态，已检测到工作区 <code>.env.local</code> 或环境变量{" "}
              <code>DEEPSEEK_API_KEY</code> 自动兜底（打包安装版绝不读取源码 <code>.env.local</code>，密钥也不会写入 SQLite）。
            </span>
          </div>
        )}

        <form onSubmit={handleSave} className="space-y-3 text-xs">
          <div>
            <label className="text-[var(--fg-muted)]">提供商</label>
            <select
              value={settings.llm_provider}
              onChange={(e) =>
                setSettings((s) =>
                  applyProviderSwitch(s, e.target.value as AppSettings["llm_provider"]),
                )
              }
              className="mt-1 h-9 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-3 text-[var(--fg-primary)]"
            >
              <option value="none">关闭外部 LLM（仅离线检索直出）</option>
              <option value="deepseek">DeepSeek API（按量付费 · 推荐 deepseek-flash）</option>
              <option value="gemini_api_key">
                Google AI Studio Gemini API Key（推荐 gemini-3.8-flash）
              </option>
              <option value="openai_compatible">OpenAI 兼容网关</option>
            </select>
          </div>

          <div>
            <label className="text-[var(--fg-muted)]">
              API Key（粘贴后若提供商为关闭会自动识别切换）
            </label>
            <input
              type="password"
              value={settings.llm_api_key}
              onChange={(e) => setSettings((s) => applyApiKeyAutoDetect(s, e.target.value))}
              placeholder={
                settings.dev_env_fallback_active
                  ? "已由开发态 DEEPSEEK_API_KEY 兜底（可直接测试或覆盖填写）"
                  : "sk-... 或 AIza..."
              }
              className="mt-1 h-9 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-3 font-mono text-[var(--fg-primary)]"
            />
          </div>

          <div className="grid grid-cols-2 gap-3">
            <div>
              <label className="text-[var(--fg-muted)]">模型名称</label>
              <input
                value={settings.llm_model}
                onChange={(e) => setSettings((s) => ({ ...s, llm_model: e.target.value }))}
                placeholder="deepseek-flash / gemini-3.8-flash"
                className="mt-1 h-9 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-3 font-mono text-[var(--fg-primary)]"
              />
            </div>
            <div>
              <label className="text-[var(--fg-muted)]">Base URL（兼容模式）</label>
              <input
                value={settings.llm_base_url}
                onChange={(e) => setSettings((s) => ({ ...s, llm_base_url: e.target.value }))}
                className="mt-1 h-9 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-3 font-mono text-[var(--fg-primary)]"
              />
            </div>
          </div>

          <div>
            <label className="text-[var(--fg-muted)]">L2 抽取模型（留空则复用上方模型名称）</label>
            <input
              value={settings.llm_fast_model}
              onChange={(e) => setSettings((s) => ({ ...s, llm_fast_model: e.target.value }))}
              placeholder="例如 deepseek-flash 或 gemini-3.8-flash"
              className="mt-1 h-9 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-3 font-mono text-[var(--fg-primary)]"
            />
          </div>

          {/* L3 Multimodal Vision Fallback */}
          <div className="space-y-2.5 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)]/70 p-3">
            <label className="flex cursor-pointer items-center justify-between gap-2">
              <div>
                <div className="font-medium text-[var(--fg-primary)]">
                  启用 L3 多模态视觉模型兜底
                </div>
                <div className="mt-0.5 text-[11px] text-[var(--fg-muted)]">
                  仅对扫描件/低密度页或严重勾稽异常单页渲染 PNG 调用视觉 API 重抽
                </div>
              </div>
              <input
                type="checkbox"
                checked={settings.vision_enabled}
                onChange={(e) =>
                  setSettings((s) => ({ ...s, vision_enabled: e.target.checked }))
                }
                className="h-4 w-4 accent-[var(--status-safe)]"
              />
            </label>

            {settings.vision_enabled && (
              <div className="space-y-2.5 border-t border-[var(--border-subtle)] pt-2.5">
                <div className="grid grid-cols-2 gap-3">
                  <div>
                    <label className="text-[var(--fg-muted)]">视觉提供商（留空复用上方）</label>
                    <select
                      value={settings.vision_provider}
                      onChange={(e) =>
                        setSettings((s) => ({ ...s, vision_provider: e.target.value }))
                      }
                      className="mt-1 h-9 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-3 text-[var(--fg-primary)]"
                    >
                      <option value="">复用主 API 提供商</option>
                      <option value="gemini_api_key">Google Gemini API</option>
                      <option value="openai_compatible">OpenAI 兼容视觉网关</option>
                    </select>
                  </div>
                  <div>
                    <label className="text-[var(--fg-muted)]">视觉模型名称（必填）</label>
                    <input
                      value={settings.vision_model}
                      onChange={(e) =>
                        setSettings((s) => ({ ...s, vision_model: e.target.value }))
                      }
                      placeholder="gemini-3.8-flash / gpt-4o-mini"
                      className="mt-1 h-9 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-3 font-mono text-[var(--fg-primary)]"
                    />
                  </div>
                </div>
                <div className="grid grid-cols-2 gap-3">
                  <div>
                    <label className="text-[var(--fg-muted)]">视觉 API Key（留空复用主 Key）</label>
                    <input
                      type="password"
                      value={settings.vision_api_key}
                      onChange={(e) =>
                        setSettings((s) => ({ ...s, vision_api_key: e.target.value }))
                      }
                      placeholder="可选"
                      className="mt-1 h-9 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-3 font-mono text-[var(--fg-primary)]"
                    />
                  </div>
                  <div>
                    <label className="text-[var(--fg-muted)]">
                      视觉 Base URL（留空复用主地址）
                    </label>
                    <input
                      value={settings.vision_base_url}
                      onChange={(e) =>
                        setSettings((s) => ({ ...s, vision_base_url: e.target.value }))
                      }
                      placeholder="可选"
                      className="mt-1 h-9 w-full rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-3 font-mono text-[var(--fg-primary)]"
                    />
                  </div>
                </div>
              </div>
            )}
          </div>

          <p className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-2.5 text-[11px] text-[var(--fg-muted)]">
            合规承诺：本软件仅直连正规按量付费 API（内置 429 指数退避与 60s 熔断），严禁调用消费级 CLI 或个人 OAuth 登录态。
          </p>

          <div className="flex flex-wrap items-center gap-2.5">
            <button
              type="submit"
              className="h-9 rounded-lg bg-[var(--status-safe)] px-4 text-xs font-semibold text-black hover:opacity-90"
            >
              保存配置
            </button>

            <button
              type="button"
              disabled={testingLlm}
              onClick={handleTestLlm}
              className="inline-flex h-9 items-center gap-1.5 rounded-lg border border-[var(--border-strong)] bg-[var(--bg-surface-2)] px-3.5 text-xs font-medium text-[var(--fg-primary)] hover:border-[var(--status-asset)] disabled:opacity-60"
            >
              {testingLlm ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin text-[var(--status-asset)]" />
              ) : (
                <Wifi className="h-3.5 w-3.5 text-[var(--status-asset)]" />
              )}
              <span>{testingLlm ? "测试中…" : "测试 API 连通性"}</span>
            </button>
          </div>

          {llmTestResult && (
            <div
              className={
                llmTestResult.ok
                  ? "rounded-lg border border-[var(--status-safe)]/35 bg-[var(--status-safe-soft)] px-3 py-2 font-mono text-[11px] text-[var(--status-safe)]"
                  : "rounded-lg border border-[var(--status-danger)]/35 bg-[var(--status-danger-soft)] px-3 py-2 font-mono text-[11px] text-[var(--status-danger)]"
              }
            >
              {llmTestResult.text}
            </div>
          )}
        </form>
      </BentoCard>

      {/* Right Column: Health + Updater */}
      <div className="space-y-5">
        {/* Native Engine Health */}
        <BentoCard padding="md" className="space-y-4">
          <div className="flex items-center gap-2">
            <Cpu className="h-4 w-4 text-[var(--status-asset)]" />
            <h2 className="text-base font-semibold text-[var(--fg-primary)]">离线引擎自检</h2>
          </div>

          <div className="space-y-2 text-xs">
            <div className="flex items-center justify-between rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-3 py-2">
              <span>PDFium 解析引擎 (pdfium.dll)</span>
              <span
                className={
                  status?.pdfium_available
                    ? "text-[var(--status-safe)]"
                    : "text-[var(--status-danger)]"
                }
              >
                {status?.pdfium_available ? "已就绪" : "缺失"}
              </span>
            </div>
            <div className="flex items-center justify-between rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-3 py-2">
              <span>离线 ONNX 向量模型 ({status?.model_id ?? "multilingual-e5-small"})</span>
              <span
                className={
                  status?.available ? "text-[var(--status-safe)]" : "text-[var(--status-warn)]"
                }
              >
                {status?.available ? `${status.dim} 维已就绪` : "缺失"}
              </span>
            </div>
            <p className="text-[11px] text-[var(--fg-muted)]">{status?.message}</p>
          </div>

          <div className="flex items-center gap-3">
            <button
              type="button"
              disabled={testing || !status?.available}
              onClick={handleTestEmbedding}
              className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--border-strong)] bg-[var(--bg-surface-2)] px-3 text-xs font-medium text-[var(--fg-primary)] disabled:opacity-50"
            >
              {testing ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin text-[var(--status-safe)]" />
              ) : (
                <CheckCircle2 className="h-3.5 w-3.5 text-[var(--status-safe)]" />
              )}
              <span>{testing ? "推理测试中…" : "实测本地 ONNX 推理"}</span>
            </button>
            {testOut && (
              <span className="font-mono text-[11px] text-[var(--status-safe)]">{testOut}</span>
            )}
          </div>
        </BentoCard>

        {/* Built-in Signed One-Click Silent Updater */}
        <BentoCard padding="md" className="space-y-3">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <DownloadCloud className="h-4 w-4 text-[var(--status-safe)]" />
              <h2 className="text-base font-semibold text-[var(--fg-primary)]">
                应用更新（签名静默替换）
              </h2>
            </div>
            <span className="rounded-full border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2 py-0.5 font-mono text-[10px] text-[var(--fg-secondary)]">
              当前 v0.3.5
            </span>
          </div>
          <p className="text-xs text-[var(--fg-muted)]">
            已内置官方签名更新通道；通过 minisign 公钥校验更新包签名，下载后自动静默覆盖并重启（完整保留本地 SQLite 数据库与已入库年报）。
          </p>

          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-[11px] text-[var(--fg-secondary)]">
              {settings.updater_endpoint.trim()
                ? "当前使用自定义测试更新源"
                : "更新通道：内置默认签名源（启动时自动静默检查）"}
            </span>
            <button
              type="button"
              disabled={checkingUpdate || installingUpdate}
              onClick={handleCheckUpdate}
              className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-lg border border-[var(--status-safe)]/45 bg-[var(--status-safe-soft)] px-3.5 text-xs font-medium text-[var(--status-safe)] hover:opacity-90 disabled:opacity-55"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${checkingUpdate ? "animate-spin" : ""}`} />
              <span>{checkingUpdate ? "检查中…" : "检查更新"}</span>
            </button>
          </div>

          {updateInfo && (
            <div className="space-y-2 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-3 text-xs">
              {updateInfo.available ? (
                <>
                  <div className="flex items-center justify-between">
                    <span className="font-semibold text-[var(--status-safe)]">
                      发现新版本 v{updateInfo.version}
                    </span>
                    <span className="font-mono text-[10px] text-[var(--fg-muted)]">
                      当前 v{updateInfo.current_version}
                    </span>
                  </div>
                  {updateInfo.notes && (
                    <p className="whitespace-pre-line text-[11px] leading-relaxed text-[var(--fg-secondary)]">
                      {updateInfo.notes}
                    </p>
                  )}
                  <button
                    type="button"
                    disabled={installingUpdate}
                    onClick={handleInstallUpdate}
                    className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-[var(--status-safe)] px-3 text-xs font-semibold text-black hover:opacity-90 disabled:opacity-60"
                  >
                    {installingUpdate && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                    <span>
                      {installingUpdate
                        ? `正在下载安装${updatePct !== null ? ` (${updatePct}%)` : "…"}`
                        : "立即下载并静默更新重启"}
                    </span>
                  </button>
                </>
              ) : (
                <div className="flex items-center gap-1.5 text-[var(--fg-secondary)]">
                  <CheckCircle2 className="h-3.5 w-3.5 text-[var(--status-safe)]" />
                  <span>当前已是最新版本（v{updateInfo.current_version}）</span>
                </div>
              )}
            </div>
          )}

          <details className="rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)]/50 px-3 py-2 text-[11px]">
            <summary className="cursor-pointer select-none text-[var(--fg-muted)] hover:text-[var(--fg-primary)]">
              高级选项：临时覆盖更新源（留空则使用内置源）
            </summary>
            <div className="mt-2 flex gap-2">
              <input
                value={settings.updater_endpoint}
                onChange={(e) =>
                  setSettings((s) => ({ ...s, updater_endpoint: e.target.value }))
                }
                placeholder="留空默认使用内置签名源"
                className="h-8 flex-1 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 font-mono text-[11px] text-[var(--fg-primary)]"
              />
              {settings.updater_endpoint.trim() && (
                <button
                  type="button"
                  onClick={() => setSettings((s) => ({ ...s, updater_endpoint: "" }))}
                  className="h-8 rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-2.5 text-[11px] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]"
                >
                  恢复内置
                </button>
              )}
            </div>
          </details>
        </BentoCard>
      </div>

      {/* API Balance & Peak/Off-Peak Cost Ledger */}
      <BentoCard padding="md" className="space-y-4 lg:col-span-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <Coins className="h-4 w-4 text-[var(--status-safe)]" />
            <div>
              <h2 className="text-base font-semibold text-[var(--fg-primary)]">
                API 余额与消耗台账
              </h2>
              <p className="text-xs text-[var(--fg-muted)]">
                实时拉取 DeepSeek 官方余额（`/user/balance`），并按官方峰谷阶梯价精确统计本地每一次调用消耗与前缀缓存节省
              </p>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            {usageDashboard && (
              <span
                className={
                  usageDashboard.is_currently_off_peak
                    ? "inline-flex items-center gap-1 rounded-full border border-[var(--status-safe)]/40 bg-[var(--status-safe-soft)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--status-safe)]"
                    : "inline-flex items-center gap-1 rounded-full border border-[var(--status-warn)]/40 bg-[var(--status-warn-soft)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--status-warn)]"
                }
              >
                <Zap className="h-3 w-3" />
                <span>{usageDashboard.pricing_tier_label}</span>
              </span>
            )}
            <button
              type="button"
              disabled={fetchingBalance}
              onClick={() => void refreshUsageAndBalance(settings, false)}
              className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--status-safe)]/40 bg-[var(--status-safe-soft)] px-3 text-xs font-medium text-[var(--status-safe)] hover:opacity-90 disabled:opacity-55"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${fetchingBalance ? "animate-spin" : ""}`} />
              <span>{fetchingBalance ? "查询中…" : "刷新余额与消耗"}</span>
            </button>
          </div>
        </div>

        {/* Top 4 KPI Tiles: Remote Balance + Today / Month / All-Time Local Cost */}
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-4">
          {/* Remote Live Balance */}
          <div className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-canvas)]/75 p-3.5">
            <div className="flex items-center justify-between text-[11px] text-[var(--fg-muted)]">
              <span>账户剩余可用余额</span>
              <span className="font-mono text-[10px]">{balance?.currency || "CNY"}</span>
            </div>
            <div className="mt-1.5 font-mono text-2xl font-semibold text-[var(--status-safe)] tabular-nums">
              {balance?.supported && balance.total_balance !== null
                ? `${balance.currency === "USD" ? "$" : "¥"}${balance.total_balance.toFixed(2)}`
                : "--"}
            </div>
            <div className="mt-1.5 text-[10.5px] text-[var(--fg-secondary)] tabular-nums">
              {balance?.supported ? (
                balance.topped_up_balance !== null || balance.granted_balance !== null ? (
                  <span>
                    充值 ¥{(balance.topped_up_balance ?? 0).toFixed(2)} · 赠送 ¥
                    {(balance.granted_balance ?? 0).toFixed(2)}
                  </span>
                ) : balance.total_quota !== null ? (
                  <span>
                    总额 ${(balance.total_quota ?? 0).toFixed(2)} · 已用 $
                    {(balance.used_quota ?? 0).toFixed(2)}
                  </span>
                ) : (
                  <span>{balance.source_label}</span>
                )
              ) : (
                <span className="text-[var(--fg-muted)]">
                  {balance?.note || "点击右上角刷新远程余额"}
                </span>
              )}
            </div>
          </div>

          {(
            [
              { key: "today", title: "今日估算消耗", bucket: usageDashboard?.today },
              { key: "month", title: "本月估算消耗", bucket: usageDashboard?.month },
              { key: "all", title: "历史累计消耗", bucket: usageDashboard?.all_time },
            ] as const
          ).map(({ key, title, bucket }) => {
            const totalTok = (bucket?.prompt_tokens ?? 0) + (bucket?.completion_tokens ?? 0);
            const hitPct =
              bucket && bucket.prompt_tokens > 0
                ? Math.round((bucket.cached_tokens / bucket.prompt_tokens) * 100)
                : 0;
            return (
              <div
                key={key}
                className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-canvas)]/75 p-3.5"
              >
                <div className="flex items-center justify-between text-[11px] text-[var(--fg-muted)]">
                  <span>{title}</span>
                  <span className="font-mono text-[10px] tabular-nums">
                    {bucket?.call_count ?? 0} 次调用
                  </span>
                </div>
                <div className="mt-1.5 font-mono text-2xl font-semibold text-[var(--fg-primary)] tabular-nums">
                  ¥{(bucket?.estimated_cost_cny ?? 0).toFixed(4)}
                </div>
                <div className="mt-1.5 flex flex-wrap items-center justify-between gap-1 text-[10.5px] text-[var(--fg-secondary)] tabular-nums">
                  <span>{formatTokenCompact(totalTok)} tok</span>
                  <span className="text-[var(--status-safe)]">
                    缓存命中 {hitPct}% · 省 ¥{(bucket?.cache_saved_cny ?? 0).toFixed(4)}
                  </span>
                </div>
              </div>
            );
          })}
        </div>

        {/* Per-Module Breakdown + Collapsible Recent Call Logs */}
        {usageDashboard && usageDashboard.by_module.length > 0 && (
          <div className="flex flex-wrap items-center gap-2 text-[11px]">
            <span className="text-[var(--fg-muted)]">分模块累计：</span>
            {usageDashboard.by_module.map((m) => (
              <span
                key={m.module}
                className="inline-flex items-center gap-1.5 rounded-full border border-[var(--border-subtle)] bg-[var(--bg-canvas)] px-2.5 py-0.5 text-[var(--fg-secondary)] tabular-nums"
              >
                <span className="font-medium text-[var(--fg-primary)]">{m.label}</span>
                <span>{m.call_count}次</span>
                <span className="font-mono text-[var(--status-safe)]">
                  ¥{m.estimated_cost_cny.toFixed(4)}
                </span>
              </span>
            ))}
          </div>
        )}

        <div className="flex flex-wrap items-center justify-between gap-2 text-[10.5px] text-[var(--fg-muted)]">
          <span>{usageDashboard?.pricing_note}</span>
          {usageDashboard && usageDashboard.all_time.call_count > 0 && (
            <button
              type="button"
              onClick={async () => {
                await apiClearApiUsageLogs();
                await refreshUsageAndBalance(settings, true);
                toast.success("已清空本地消耗记录（不影响远程账户余额）");
              }}
              className="inline-flex items-center gap-1 text-[var(--fg-muted)] hover:text-[var(--status-danger)]"
            >
              <Trash2 className="h-3 w-3" />
              <span>清空本地统计</span>
            </button>
          )}
        </div>

        {usageDashboard && usageDashboard.recent_logs.length > 0 && (
          <details className="rounded-xl border border-[var(--border-subtle)] bg-[var(--bg-canvas)]/55 px-3 py-2 text-[11px]">
            <summary className="cursor-pointer select-none font-medium text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]">
              查看最近 {usageDashboard.recent_logs.length} 次 API 调用账单明细
            </summary>
            <div className="mt-2 max-h-56 overflow-auto">
              <table className="w-full border-collapse text-left text-[10.5px] tabular-nums">
                <thead>
                  <tr className="border-b border-[var(--border-subtle)] text-[var(--fg-muted)]">
                    <th className="py-1.5 pr-2 font-medium">模块</th>
                    <th className="py-1.5 pr-2 font-medium">模型</th>
                    <th className="py-1.5 pr-2 font-medium">缓存命中 / 未命中 / 输出</th>
                    <th className="py-1.5 pr-2 font-medium">时段</th>
                    <th className="py-1.5 pr-2 text-right font-medium">估算费用</th>
                    <th className="py-1.5 text-right font-medium">缓存节省</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[var(--border-subtle)]/60">
                  {usageDashboard.recent_logs.map((log) => (
                    <tr key={log.id} className="text-[var(--fg-secondary)]">
                      <td className="py-1.5 pr-2 font-medium text-[var(--fg-primary)]">
                        {log.module_label}
                      </td>
                      <td className="py-1.5 pr-2 font-mono text-[10px]">{log.model}</td>
                      <td className="py-1.5 pr-2 font-mono text-[10px]">
                        <span className="text-[var(--status-safe)]">
                          {formatTokenCompact(log.cached_tokens)}
                        </span>{" "}
                        / {formatTokenCompact(log.cache_miss_tokens)} /{" "}
                        {formatTokenCompact(log.completion_tokens)}
                      </td>
                      <td className="py-1.5 pr-2">
                        {log.is_off_peak ? (
                          <span className="rounded bg-[var(--status-safe-soft)] px-1.5 py-0 text-[9.5px] text-[var(--status-safe)]">
                            闲时5折
                          </span>
                        ) : (
                          <span className="rounded bg-[var(--status-warn-soft)] px-1.5 py-0 text-[9.5px] text-[var(--status-warn)]">
                            高峰
                          </span>
                        )}
                      </td>
                      <td className="py-1.5 pr-2 text-right font-mono text-[var(--fg-primary)]">
                        ¥{log.estimated_cost_cny.toFixed(5)}
                      </td>
                      <td className="py-1.5 text-right font-mono text-[var(--status-safe)]">
                        ¥{log.cache_saved_cny.toFixed(5)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </details>
        )}
      </BentoCard>

      {/* MCP Config Snippet */}
      <BentoCard padding="md" className="space-y-3">
        <div className="flex items-center justify-between">
          <div>
            <h2 className="text-base font-semibold text-[var(--fg-primary)]">本地 MCP Server</h2>
            <p className="text-xs text-[var(--fg-muted)]">
              纯 Rust 本地 stdio 协议直连 Antigravity / Claude Code / Codex
            </p>
          </div>
          <button
            type="button"
            onClick={handleCopyMcp}
            className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--status-safe)]/40 bg-[var(--status-safe-soft)] px-3 text-xs font-medium text-[var(--status-safe)]"
          >
            <Copy className="h-3.5 w-3.5" />
            一键复制配置
          </button>
        </div>
        <pre className="max-h-48 overflow-auto rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-3 font-mono text-[11px] text-[var(--fg-secondary)]">
          {mcpSnippet || "{}"}
        </pre>
      </BentoCard>

      {/* .finpack Migration */}
      <BentoCard padding="md" className="space-y-3">
        <div className="flex items-center gap-2">
          <Package className="h-4 w-4 text-[var(--status-credit)]" />
          <h2 className="text-base font-semibold text-[var(--fg-primary)]">.finpack 知识包迁移</h2>
        </div>
        <p className="text-xs text-[var(--fg-muted)]">
          单公司一键打包导出（含 PDF、切片、向量、指标与人工复核记录），在另一台电脑秒级导入复用。
        </p>
        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            disabled={!activeCompany}
            onClick={handleExportFinpack}
            className="h-9 rounded-lg border border-[var(--border-strong)] bg-[var(--bg-surface-2)] px-3.5 text-xs font-medium text-[var(--fg-primary)] disabled:opacity-40"
          >
            导出 {activeCompany ? `${activeCompany.name}.finpack` : "当前公司"}
          </button>
          <button
            type="button"
            onClick={handleImportFinpack}
            className="h-9 rounded-lg border border-[var(--status-credit)]/40 bg-[var(--status-credit-soft)] px-3.5 text-xs font-medium text-[var(--status-credit)]"
          >
            导入 .finpack 知识包
          </button>
        </div>
      </BentoCard>
    </div>
  );
}
