import * as React from "react";
import { cn } from "@/lib/format";

export function clampSplitPct(value: number, minPct: number, maxPct: number): number {
  if (!Number.isFinite(value)) return (minPct + maxPct) / 2;
  return Math.round(Math.min(maxPct, Math.max(minPct, value)) * 10) / 10;
}

export function readStoredSplitPct(
  storageKey: string | undefined,
  fallback: number,
  minPct: number,
  maxPct: number,
): number {
  if (!storageKey || typeof window === "undefined") {
    return clampSplitPct(fallback, minPct, maxPct);
  }
  try {
    const raw = window.localStorage.getItem(storageKey);
    if (!raw) return clampSplitPct(fallback, minPct, maxPct);
    const parsed = Number.parseFloat(raw);
    if (!Number.isFinite(parsed)) return clampSplitPct(fallback, minPct, maxPct);
    return clampSplitPct(parsed, minPct, maxPct);
  } catch {
    return clampSplitPct(fallback, minPct, maxPct);
  }
}

interface ResizableSplitPaneProps {
  left: React.ReactNode;
  right: React.ReactNode;
  defaultLeftPct?: number;
  minLeftPct?: number;
  maxLeftPct?: number;
  storageKey?: string;
  className?: string;
  leftClassName?: string;
  rightClassName?: string;
  ariaLabel?: string;
}

/**
 * Desktop-grade side-by-side split pane with pointer-captured drag handle,
 * keyboard resize support, double-click reset, and localStorage persistence.
 * Always keeps horizontal side-by-side layout in both windowed and maximized modes.
 */
export function ResizableSplitPane({
  left,
  right,
  defaultLeftPct = 42,
  minLeftPct = 24,
  maxLeftPct = 70,
  storageKey,
  className,
  leftClassName,
  rightClassName,
  ariaLabel = "调整左右窗口占比",
}: ResizableSplitPaneProps) {
  const containerRef = React.useRef<HTMLDivElement | null>(null);
  const [leftPct, setLeftPct] = React.useState<number>(() =>
    readStoredSplitPct(storageKey, defaultLeftPct, minLeftPct, maxLeftPct),
  );
  const [dragging, setDragging] = React.useState(false);

  React.useEffect(() => {
    if (!storageKey || typeof window === "undefined") return;
    try {
      window.localStorage.setItem(storageKey, String(leftPct));
    } catch {
      // Ignore storage quota errors
    }
  }, [storageKey, leftPct]);

  const updateFromClientX = React.useCallback(
    (clientX: number) => {
      const container = containerRef.current;
      if (!container) return;
      const rect = container.getBoundingClientRect();
      if (rect.width <= 0) return;
      const pct = ((clientX - rect.left) / rect.width) * 100;
      setLeftPct(clampSplitPct(pct, minLeftPct, maxLeftPct));
    },
    [minLeftPct, maxLeftPct],
  );

  const handlePointerDown = React.useCallback(
    (e: React.PointerEvent<HTMLDivElement>) => {
      if (e.button !== 0) return;
      e.preventDefault();
      e.currentTarget.setPointerCapture(e.pointerId);
      setDragging(true);
      updateFromClientX(e.clientX);
    },
    [updateFromClientX],
  );

  const handlePointerMove = React.useCallback(
    (e: React.PointerEvent<HTMLDivElement>) => {
      if (!dragging) return;
      updateFromClientX(e.clientX);
    },
    [dragging, updateFromClientX],
  );

  const handlePointerUp = React.useCallback((e: React.PointerEvent<HTMLDivElement>) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    setDragging(false);
  }, []);

  const handleDoubleClick = React.useCallback(() => {
    setLeftPct(clampSplitPct(defaultLeftPct, minLeftPct, maxLeftPct));
  }, [defaultLeftPct, minLeftPct, maxLeftPct]);

  const handleKeyDown = React.useCallback(
    (e: React.KeyboardEvent<HTMLDivElement>) => {
      if (e.key === "ArrowLeft") {
        e.preventDefault();
        setLeftPct((p) => clampSplitPct(p - 2, minLeftPct, maxLeftPct));
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        setLeftPct((p) => clampSplitPct(p + 2, minLeftPct, maxLeftPct));
      } else if (e.key === "Home") {
        e.preventDefault();
        setLeftPct(clampSplitPct(defaultLeftPct, minLeftPct, maxLeftPct));
      }
    },
    [defaultLeftPct, minLeftPct, maxLeftPct],
  );

  const rightPct = Math.round((100 - leftPct) * 10) / 10;

  return (
    <div
      ref={containerRef}
      className={cn(
        "flex min-h-0 flex-1 flex-row overflow-hidden",
        dragging && "select-none cursor-col-resize",
        className,
      )}
    >
      {/* Left Pane */}
      <div
        style={{ width: `${leftPct}%` }}
        className={cn("flex min-h-0 min-w-0 shrink-0 flex-col", leftClassName)}
      >
        {left}
      </div>

      {/* Draggable Vertical Splitter Handle */}
      <div
        role="separator"
        tabIndex={0}
        aria-orientation="vertical"
        aria-label={ariaLabel}
        aria-valuemin={minLeftPct}
        aria-valuemax={maxLeftPct}
        aria-valuenow={Math.round(leftPct)}
        title={`拖动调节左右占比（当前 ${Math.round(leftPct)}% / ${Math.round(rightPct)}%）· 双击恢复默认`}
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerUp}
        onPointerCancel={handlePointerUp}
        onDoubleClick={handleDoubleClick}
        onKeyDown={handleKeyDown}
        className="group relative flex w-3.5 shrink-0 cursor-col-resize touch-none items-center justify-center focus:outline-none"
      >
        {/* Subtle vertical track line */}
        <span
          aria-hidden="true"
          className={cn(
            "h-full w-[1.5px] rounded-full transition-colors duration-150",
            dragging
              ? "bg-[var(--status-safe)]"
              : "bg-transparent group-hover:bg-[var(--border-strong)] group-focus-visible:bg-[var(--status-safe)]",
          )}
        />
        {/* Center tactile grip capsule */}
        <span
          aria-hidden="true"
          className={cn(
            "absolute top-1/2 left-1/2 flex h-10 w-1.5 -translate-x-1/2 -translate-y-1/2 flex-col items-center justify-center gap-1 rounded-full border transition-colors duration-150",
            dragging
              ? "border-[var(--status-safe)] bg-[var(--status-safe)]/85"
              : "border-[var(--border-subtle)] bg-[var(--bg-surface-2)] group-hover:border-[var(--status-safe)]/70 group-hover:bg-[var(--status-safe)]/55",
          )}
        />
      </div>

      {/* Right Pane */}
      <div
        className={cn("flex min-h-0 min-w-0 flex-1 flex-col", rightClassName)}
      >
        {right}
      </div>
    </div>
  );
}
