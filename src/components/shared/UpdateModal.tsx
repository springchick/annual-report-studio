import * as React from "react";
import {
  AlertCircle,
  ArrowRight,
  Clock,
  DownloadCloud,
  Loader2,
  ShieldCheck,
  Sparkles,
  X,
} from "lucide-react";
import { cn } from "@/lib/format";
import {
  formatDownloadBytes,
  formatUpdatePubDate,
  parseReleaseNotes,
} from "@/lib/update-utils";
import type { AppUpdateCheckResult, AppUpdateProgressEvent } from "@/lib/types";

interface UpdateModalProps {
  open: boolean;
  update: AppUpdateCheckResult | null;
  installing: boolean;
  progress: AppUpdateProgressEvent | null;
  error: string | null;
  onUpdateNow: () => void;
  onRemindLater: () => void;
}

export function UpdateModal({
  open,
  update,
  installing,
  progress,
  error,
  onUpdateNow,
  onRemindLater,
}: UpdateModalProps) {
  const dialogRef = React.useRef<HTMLDialogElement | null>(null);

  React.useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    if (open && update) {
      if (!dlg.open) dlg.showModal();
    } else if (dlg.open) {
      dlg.close();
    }
  }, [open, update]);

  React.useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg || "closedBy" in HTMLDialogElement.prototype) return;
    const outside = (e: PointerEvent) => {
      const r = dlg.getBoundingClientRect();
      return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
    };
    let pressedOutside = false;
    const onDown = (e: PointerEvent) => {
      pressedOutside = outside(e);
    };
    const onUp = (e: PointerEvent) => {
      if (!installing && pressedOutside && outside(e)) onRemindLater();
    };
    dlg.addEventListener("pointerdown", onDown);
    dlg.addEventListener("pointerup", onUp);
    return () => {
      dlg.removeEventListener("pointerdown", onDown);
      dlg.removeEventListener("pointerup", onUp);
    };
  }, [installing, onRemindLater]);

  const parsed = React.useMemo(
    () => parseReleaseNotes(update?.notes),
    [update?.notes],
  );
  const pubDateLabel = React.useMemo(
    () => formatUpdatePubDate(update?.pub_date),
    [update?.pub_date],
  );

  const pct =
    progress?.stage === "installing"
      ? 100
      : typeof progress?.percent === "number"
        ? Math.max(0, Math.min(100, progress.percent))
        : null;

  const progressText = React.useMemo(() => {
    if (!installing) return null;
    if (progress?.stage === "installing") {
      return "正在校验 minisign 签名并静默安装，即将自动重启…";
    }
    const downloaded = formatDownloadBytes(progress?.downloaded);
    const total = formatDownloadBytes(progress?.total);
    if (downloaded && total && pct !== null) {
      return `正在下载更新包：${downloaded} / ${total}（${pct}%）`;
    }
    if (pct !== null) {
      return `正在下载更新包（${pct}%）…`;
    }
    return "正在连接更新源并准备下载…";
  }, [installing, progress, pct]);

  return (
    <dialog
      ref={dialogRef}
      closedby={installing ? "none" : "any"}
      onCancel={(e) => {
        e.preventDefault();
        if (!installing) onRemindLater();
      }}
      aria-labelledby="nbt-update-modal-title"
      className="nbt-modal w-[calc(100vw-2rem)] max-w-[540px] p-0"
    >
      {update && (
        <div className="space-y-4 p-5 sm:p-6">
          {/* Header */}
          <div className="flex items-start justify-between gap-3">
            <div className="flex items-center gap-3">
              <div className="flex h-11 w-11 shrink-0 items-center justify-center rounded-2xl border border-[var(--status-safe)]/35 bg-[var(--status-safe-soft)] text-[var(--status-safe)]">
                <DownloadCloud className="h-5 w-5" />
              </div>
              <div>
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="inline-flex items-center gap-1 rounded-full border border-[var(--status-safe)]/35 bg-[var(--status-safe-soft)] px-2 py-0.5 text-[10px] font-medium text-[var(--status-safe)]">
                    <Sparkles className="h-3 w-3" />
                    <span>发现新版本</span>
                  </span>
                  {pubDateLabel && (
                    <span className="inline-flex items-center gap-1 text-[11px] text-[var(--fg-muted)] tabular-nums">
                      <Clock className="h-3 w-3" />
                      <span>{pubDateLabel}</span>
                    </span>
                  )}
                </div>
                <h2
                  id="nbt-update-modal-title"
                  className="mt-1 flex items-center gap-2 text-base font-semibold tracking-tight text-[var(--fg-primary)]"
                >
                  <span>年报通 v{update.version}</span>
                  <span className="inline-flex items-center gap-1 rounded-full border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2 py-0.5 font-mono text-[11px] font-normal text-[var(--fg-secondary)] tabular-nums">
                    <span>v{update.current_version}</span>
                    <ArrowRight className="h-3 w-3 text-[var(--fg-muted)]" />
                    <span className="font-semibold text-[var(--status-safe)]">
                      v{update.version}
                    </span>
                  </span>
                </h2>
              </div>
            </div>

            <button
              type="button"
              disabled={installing}
              aria-label="稍后提醒"
              onClick={onRemindLater}
              className="rounded-lg p-1.5 text-[var(--fg-muted)] transition-colors hover:bg-[var(--bg-surface-2)] hover:text-[var(--fg-primary)] disabled:opacity-40"
            >
              <X className="h-4 w-4" />
            </button>
          </div>

          {/* Release Notes Card */}
          <div className="space-y-2.5 rounded-2xl border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-4">
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs font-semibold text-[var(--fg-primary)]">
                {parsed.headline || "本次更新内容"}
              </span>
              <span className="text-[11px] text-[var(--fg-muted)]">更新说明</span>
            </div>

            {parsed.items.length > 0 ? (
              <ul className="max-h-[38vh] space-y-2 overflow-y-auto pr-1 text-xs leading-relaxed text-[var(--fg-secondary)]">
                {parsed.items.map((item, idx) => (
                  <li key={`${idx}-${item.slice(0, 24)}`} className="flex items-start gap-2">
                    <span className="mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--status-safe)]" />
                    <span>{item}</span>
                  </li>
                ))}
              </ul>
            ) : (
              <p className="text-xs leading-relaxed text-[var(--fg-secondary)]">
                包含体验优化与稳定性修复，建议更新至最新版本。
              </p>
            )}
          </div>

          {/* Progress Area while installing */}
          {installing && (
            <div className="space-y-2 rounded-xl border border-[var(--status-safe)]/30 bg-[var(--status-safe-soft)]/50 px-3.5 py-3">
              <div className="flex items-center justify-between gap-2 text-xs">
                <span className="flex items-center gap-1.5 font-medium text-[var(--fg-primary)]">
                  <Loader2 className="h-3.5 w-3.5 animate-spin text-[var(--status-safe)]" />
                  <span>{progressText}</span>
                </span>
                {pct !== null && (
                  <span className="font-mono text-[11px] font-semibold text-[var(--status-safe)] tabular-nums">
                    {pct}%
                  </span>
                )}
              </div>
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--bg-surface-2)]">
                <div
                  className={cn(
                    "h-full rounded-full bg-[var(--status-safe)] transition-[width] duration-200",
                    pct === null && "w-1/3",
                  )}
                  style={pct !== null ? { width: `${pct}%` } : undefined}
                />
              </div>
            </div>
          )}

          {/* Error Banner */}
          {error && (
            <div className="flex items-start gap-2 rounded-xl border border-[var(--status-danger)]/35 bg-[var(--status-danger-soft)] px-3.5 py-2.5 text-xs text-[var(--status-danger)]">
              <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" />
              <span className="break-all leading-relaxed">{error}</span>
            </div>
          )}

          {/* Data Safety Guarantee */}
          <div className="flex items-center gap-2 text-[11px] text-[var(--fg-muted)]">
            <ShieldCheck className="h-3.5 w-3.5 shrink-0 text-[var(--status-safe)]" />
            <span>
              minisign 签名校验 · 静默覆盖重启，完整保留本地 SQLite 数据、AI 会话与已入库年报
            </span>
          </div>

          {/* Actions */}
          <div className="flex items-center justify-end gap-2.5 pt-1">
            <button
              type="button"
              disabled={installing}
              onClick={onRemindLater}
              className="inline-flex h-9 items-center justify-center rounded-xl border border-[var(--border-strong)] bg-[var(--bg-surface-2)] px-4 text-xs font-medium text-[var(--fg-secondary)] transition-colors hover:text-[var(--fg-primary)] disabled:opacity-45"
            >
              稍后提醒
            </button>
            <button
              type="button"
              disabled={installing}
              onClick={onUpdateNow}
              className="inline-flex h-9 items-center justify-center gap-1.5 rounded-xl bg-[var(--status-safe)] px-4 text-xs font-semibold text-black transition-opacity hover:opacity-90 disabled:opacity-60"
            >
              {installing ? (
                <>
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  <span>正在更新…</span>
                </>
              ) : (
                <>
                  <DownloadCloud className="h-3.5 w-3.5" />
                  <span>{error ? "重试更新并重启" : "立即更新并重启"}</span>
                </>
              )}
            </button>
          </div>
        </div>
      )}
    </dialog>
  );
}
