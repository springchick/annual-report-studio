import * as React from "react";
import {
  ChevronLeft,
  ChevronRight,
  CloudDownload,
  KeyRound,
  LayoutDashboard,
  Package,
  X,
} from "lucide-react";
import { cn } from "@/lib/format";

interface OnboardingModalProps {
  open: boolean;
  onClose: (dontShowAgain: boolean) => void;
  onOpenSettings: (dontShowAgain: boolean) => void;
}

const STEPS = [
  {
    icon: LayoutDashboard,
    accent: "text-[var(--status-safe)] bg-[var(--status-safe-soft)] border-[var(--status-safe)]/35",
    badge: "第 1 步 / 4",
    title: "加自选与全局秒切标的",
    summary: "在「自选与总览」搜索 A 股代码、简称或拼音，一键同步行情、PE/PB 分位、股息率与巨潮重大公告。",
    bullets: [
      "点击顶栏右上角公司胶囊（如「招商银行 600036 ▾」），在估值、研读台、指标台账任意页面一键秒切标的。",
      "已在自选的搜索结果会显示「已加自选 · 查看」，点击直接跳转不重复拉取。",
      "重大事件卡片头部支持「全部已读」，一键清零未读红点。",
    ],
  },
  {
    icon: CloudDownload,
    accent: "text-[var(--status-asset)] bg-[var(--status-asset-soft)] border-[var(--status-asset)]/35",
    badge: "第 2 步 / 4",
    title: "多周期报告拉取与离线建库",
    summary: "在「年报研读台」一键勾选年报、半年报、一季报、三季报，按年份范围批量入库。",
    bullets: [
      "自动过滤摘要、英文版、业绩预告等噪声公告，并优先保留修订版。",
      "支持「近 3 年 / 近 5 年 / 近 10 年 / 全部」快捷筛选与礼貌队列批量下载建库，右下角实时展示进度并支持随时取消。",
      "内置 PDFium 坐标解析 + 本地 ONNX 向量模型，全部数据离线保存在本机 SQLite。",
    ],
  },
  {
    icon: KeyRound,
    accent: "text-[var(--status-warn)] bg-[var(--status-warn-soft)] border-[var(--status-warn)]/35",
    badge: "第 3 步 / 4",
    title: "配置 API Key 解锁 AI 精读与三表抽取",
    summary: "未填 Key 仍可使用本地混合检索与原文直出；填入付费 API Key 后解锁完整投研闭环。",
    bullets: [
      "默认推荐 DeepSeek `deepseek-flash` 或 Google AI Studio `gemini-3.8-flash`，支持一键测试连通性。",
      "点击「前三章年报全景点评」将按页序拼接第二章核心财务指标与第三章 MD&A，并自动注入 SQLite 结构化指标。",
      "AI 回答中的 `[2025年报 P21]` 等角标可直接点击，右侧 PDF 立即跳页框选高亮。",
    ],
  },
  {
    icon: Package,
    accent: "text-[var(--status-credit)] bg-[var(--status-credit-soft)] border-[var(--status-credit)]/35",
    badge: "第 4 步 / 4",
    title: "MCP 本地直连与 .finpack 跨机迁移",
    summary: "所有本地解析、向量与核验指标都可通过纯 Rust MCP Server 直接赋能外部 AI 客户端。",
    bullets: [
      "在「设置与 MCP」一键复制 JSON 配置，即可直连 Antigravity / Claude Code / Codex。",
      "使用 `.finpack` 知识包可将单家公司的 PDF、切片、向量、指标及人工锁定记录一键打包迁移到新电脑。",
      "还支持局域网更新源配置：发现签名新版本时自动下载、校验并静默重启升级，完整保留本地数据。",
    ],
  },
];

export function OnboardingModal({ open, onClose, onOpenSettings }: OnboardingModalProps) {
  const dialogRef = React.useRef<HTMLDialogElement | null>(null);
  const [stepIdx, setStepIdx] = React.useState(0);
  const [dontShowAgain, setDontShowAgain] = React.useState(true);

  React.useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;
    if (open) {
      setStepIdx(0);
      if (!dlg.open) dlg.showModal();
    } else if (dlg.open) {
      dlg.close();
    }
  }, [open]);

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
      if (pressedOutside && outside(e)) onClose(dontShowAgain);
    };
    dlg.addEventListener("pointerdown", onDown);
    dlg.addEventListener("pointerup", onUp);
    return () => {
      dlg.removeEventListener("pointerdown", onDown);
      dlg.removeEventListener("pointerup", onUp);
    };
  }, [dontShowAgain, onClose]);

  const step = STEPS[stepIdx];
  const Icon = step.icon;
  const isLast = stepIdx === STEPS.length - 1;

  return (
    <dialog
      ref={dialogRef}
      closedby="any"
      onCancel={(e) => {
        e.preventDefault();
        onClose(dontShowAgain);
      }}
      aria-labelledby="nbt-onboarding-title"
      className="nbt-modal w-full max-w-[580px] p-0"
    >
      <div className="space-y-5 p-6">
        {/* Top Row */}
        <div className="flex items-start justify-between gap-3">
          <div className="flex items-center gap-3">
            <div
              className={cn(
                "flex h-11 w-11 shrink-0 items-center justify-center rounded-2xl border",
                step.accent,
              )}
            >
              <Icon className="h-5 w-5" />
            </div>
            <div>
              <span className="inline-block rounded-full border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] px-2 py-0.5 text-[10px] font-medium text-[var(--fg-secondary)]">
                欢迎使用年报通 · {step.badge}
              </span>
              <h2
                id="nbt-onboarding-title"
                className="mt-1 text-base font-semibold tracking-tight text-[var(--fg-primary)]"
              >
                {step.title}
              </h2>
            </div>
          </div>
          <button
            type="button"
            aria-label="关闭新手引导"
            onClick={() => onClose(dontShowAgain)}
            className="rounded-lg p-1.5 text-[var(--fg-muted)] hover:bg-[var(--bg-surface-2)] hover:text-[var(--fg-primary)]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Progress Bars */}
        <div className="grid grid-cols-4 gap-2">
          {STEPS.map((s, idx) => (
            <button
              key={s.title}
              type="button"
              aria-label={`跳转到第 ${idx + 1} 步：${s.title}`}
              onClick={() => setStepIdx(idx)}
              className={cn(
                "h-1.5 rounded-full transition-colors",
                idx <= stepIdx ? "bg-[var(--status-safe)]" : "bg-[var(--bg-surface-2)]",
              )}
            />
          ))}
        </div>

        {/* Body */}
        <div className="space-y-3 rounded-2xl border border-[var(--border-subtle)] bg-[var(--bg-canvas)] p-4">
          <p className="text-sm leading-relaxed text-[var(--fg-primary)]">{step.summary}</p>
          <ul className="space-y-2 text-xs leading-relaxed text-[var(--fg-secondary)]">
            {step.bullets.map((b) => (
              <li key={b} className="flex items-start gap-2">
                <span className="mt-1.5 h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--status-safe)]" />
                <span>{b}</span>
              </li>
            ))}
          </ul>
        </div>

        {/* Actions */}
        <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
          <label className="flex cursor-pointer items-center gap-2 text-xs text-[var(--fg-muted)]">
            <input
              type="checkbox"
              checked={dontShowAgain}
              onChange={(e) => setDontShowAgain(e.target.checked)}
              className="accent-[var(--status-safe)]"
            />
            <span>下次启动不再自动提示</span>
          </label>

          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => onClose(dontShowAgain)}
              className="h-8 rounded-lg px-2.5 text-xs text-[var(--fg-muted)] hover:text-[var(--fg-primary)]"
            >
              跳过
            </button>

            {stepIdx === 2 && (
              <button
                type="button"
                onClick={() => onOpenSettings(dontShowAgain)}
                className="h-8 rounded-lg border border-[var(--status-warn)]/40 bg-[var(--status-warn-soft)] px-3 text-xs font-medium text-[var(--status-warn)] hover:opacity-90"
              >
                去配置 API Key
              </button>
            )}

            {stepIdx > 0 && (
              <button
                type="button"
                onClick={() => setStepIdx((i) => Math.max(0, i - 1))}
                className="inline-flex h-8 items-center gap-1 rounded-lg border border-[var(--border-strong)] bg-[var(--bg-surface-2)] px-3 text-xs font-medium text-[var(--fg-primary)]"
              >
                <ChevronLeft className="h-3.5 w-3.5" />
                上一步
              </button>
            )}

            <button
              type="button"
              onClick={() => {
                if (isLast) {
                  onClose(dontShowAgain);
                } else {
                  setStepIdx((i) => Math.min(STEPS.length - 1, i + 1));
                }
              }}
              className="inline-flex h-8 items-center gap-1 rounded-lg bg-[var(--status-safe)] px-3.5 text-xs font-semibold text-black hover:opacity-90"
            >
              <span>{isLast ? "开始使用" : "下一步"}</span>
              {!isLast && <ChevronRight className="h-3.5 w-3.5" />}
            </button>
          </div>
        </div>
      </div>
    </dialog>
  );
}
