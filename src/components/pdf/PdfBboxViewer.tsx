import * as React from "react";
import * as pdfjsLib from "pdfjs-dist";
import pdfWorkerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";
import { ChevronLeft, ChevronRight, Minus, Plus, Eye } from "lucide-react";
import type { BBox } from "@/lib/types";
import { cn } from "@/lib/format";

pdfjsLib.GlobalWorkerOptions.workerSrc = pdfWorkerUrl;

interface PdfBboxViewerProps {
  pdfBytes: Uint8Array | null;
  pageNumber: number;
  onPageChange: (page: number) => void;
  highlightBbox: BBox | null;
  highlightLabel?: string | null;
  filterMode: "original" | "paper" | "dark";
  onFilterModeChange: (mode: "original" | "paper" | "dark") => void;
}

export function PdfBboxViewer({
  pdfBytes,
  pageNumber,
  onPageChange,
  highlightBbox,
  highlightLabel,
  filterMode,
  onFilterModeChange,
}: PdfBboxViewerProps) {
  const canvasRef = React.useRef<HTMLCanvasElement | null>(null);
  const highlightRef = React.useRef<HTMLDivElement | null>(null);
  const [pdfDoc, setPdfDoc] = React.useState<pdfjsLib.PDFDocumentProxy | null>(null);
  const [numPages, setNumPages] = React.useState(0);
  const [scale, setScale] = React.useState(1.25);
  const [canvasSize, setCanvasSize] = React.useState<{ w: number; h: number }>({ w: 0, h: 0 });
  const [error, setError] = React.useState<string | null>(null);
  const [pageInput, setPageInput] = React.useState(String(pageNumber));

  React.useEffect(() => {
    setPageInput(String(pageNumber));
  }, [pageNumber]);

  React.useEffect(() => {
    let cancelled = false;
    if (!pdfBytes || pdfBytes.byteLength === 0) {
      setPdfDoc(null);
      setNumPages(0);
      return;
    }
    setError(null);
    const copy = pdfBytes.slice();
    const task = pdfjsLib.getDocument({ data: copy });
    task.promise
      .then((doc) => {
        if (cancelled) {
          void doc.destroy();
          return;
        }
        setPdfDoc(doc);
        setNumPages(doc.numPages);
      })
      .catch((err) => {
        if (!cancelled) {
          setError(`PDF 加载失败: ${String(err)}`);
        }
      });
    return () => {
      cancelled = true;
      void task.destroy();
    };
  }, [pdfBytes]);

  React.useEffect(() => {
    let cancelled = false;
    let renderTask: pdfjsLib.RenderTask | null = null;
    if (!pdfDoc || !canvasRef.current) return;
    const safePage = Math.max(1, Math.min(pageNumber, pdfDoc.numPages));

    pdfDoc
      .getPage(safePage)
      .then((page) => {
        if (cancelled || !canvasRef.current) return;
        const dpr = Math.min(window.devicePixelRatio || 1, 2);
        const viewport = page.getViewport({ scale });
        const canvas = canvasRef.current;
        canvas.width = Math.floor(viewport.width * dpr);
        canvas.height = Math.floor(viewport.height * dpr);
        canvas.style.width = `${Math.floor(viewport.width)}px`;
        canvas.style.height = `${Math.floor(viewport.height)}px`;
        setCanvasSize({ w: Math.floor(viewport.width), h: Math.floor(viewport.height) });

        const ctx = canvas.getContext("2d");
        if (!ctx) return;
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
        renderTask = page.render({ canvasContext: ctx, viewport });
        return renderTask.promise;
      })
      .catch((err) => {
        if (!cancelled && String(err).indexOf("RenderingCancelled") === -1) {
          setError(`页面渲染失败: ${String(err)}`);
        }
      });

    return () => {
      cancelled = true;
      renderTask?.cancel();
    };
  }, [pdfDoc, pageNumber, scale]);

  React.useEffect(() => {
    if (!highlightBbox || canvasSize.h <= 0 || !highlightRef.current) return;
    highlightRef.current.scrollIntoView({ block: "center", inline: "nearest", behavior: "smooth" });
  }, [highlightBbox, canvasSize.h, pageNumber]);

  const filterClass =
    filterMode === "paper"
      ? "pdf-filter-paper"
      : filterMode === "dark"
        ? "pdf-filter-dark"
        : "";

  return (
    <div className="flex h-full min-h-[540px] flex-col overflow-hidden rounded-[var(--radius-card)] border border-[var(--border-subtle)] bg-[var(--bg-surface-1)]">
      {/* Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--border-subtle)] bg-[var(--bg-surface-2)]/60 px-3 py-2 text-xs">
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            disabled={pageNumber <= 1 || numPages === 0}
            onClick={() => onPageChange(Math.max(1, pageNumber - 1))}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)] disabled:opacity-40"
          >
            <ChevronLeft className="h-3.5 w-3.5" />
          </button>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              const parsed = Number.parseInt(pageInput, 10);
              if (Number.isFinite(parsed) && numPages > 0) {
                onPageChange(Math.max(1, Math.min(parsed, numPages)));
              }
            }}
            className="flex items-center gap-1"
          >
            <input
              value={pageInput}
              onChange={(e) => setPageInput(e.target.value)}
              className="h-7 w-12 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] px-1.5 text-center font-mono text-[var(--fg-primary)] tabular-nums"
            />
            <span className="text-[var(--fg-muted)] tabular-nums">/ {numPages || "--"}</span>
          </form>
          <button
            type="button"
            disabled={pageNumber >= numPages || numPages === 0}
            onClick={() => onPageChange(Math.min(numPages, pageNumber + 1))}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)] disabled:opacity-40"
          >
            <ChevronRight className="h-3.5 w-3.5" />
          </button>
        </div>

        <div className="flex items-center gap-2">
          <div className="flex items-center gap-1 rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] p-0.5">
            {(
              [
                { id: "original", label: "原色" },
                { id: "paper", label: "柔光" },
                { id: "dark", label: "暗色" },
              ] as const
            ).map((opt) => (
              <button
                key={opt.id}
                type="button"
                onClick={() => onFilterModeChange(opt.id)}
                className={cn(
                  "rounded px-2 py-0.5 text-[11px] transition-colors",
                  filterMode === opt.id
                    ? "bg-[var(--bg-surface-2)] font-medium text-[var(--fg-primary)]"
                    : "text-[var(--fg-muted)] hover:text-[var(--fg-primary)]",
                )}
              >
                {opt.label}
              </button>
            ))}
          </div>

          <div className="flex items-center gap-1">
            <button
              type="button"
              onClick={() => setScale((s) => Math.max(0.7, Number((s - 0.15).toFixed(2))))}
              className="inline-flex h-7 w-7 items-center justify-center rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]"
            >
              <Minus className="h-3.5 w-3.5" />
            </button>
            <span className="w-11 text-center font-mono text-[var(--fg-secondary)] tabular-nums">
              {Math.round(scale * 100)}%
            </span>
            <button
              type="button"
              onClick={() => setScale((s) => Math.min(2.4, Number((s + 0.15).toFixed(2))))}
              className="inline-flex h-7 w-7 items-center justify-center rounded-md border border-[var(--border-subtle)] bg-[var(--bg-surface-1)] text-[var(--fg-secondary)] hover:text-[var(--fg-primary)]"
            >
              <Plus className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      </div>

      {/* Canvas Container */}
      <div className="relative flex-1 overflow-auto bg-[var(--bg-canvas)] p-4">
        {!pdfBytes ? (
          <div className="flex h-full flex-col items-center justify-center gap-2 text-sm text-[var(--fg-muted)]">
            <Eye className="h-8 w-8 opacity-40" />
            <p>请在左侧选择已入库的年报 PDF，或从巨潮资讯下载 / 拖入本地年报</p>
          </div>
        ) : error ? (
          <div className="rounded-lg border border-[var(--status-danger)]/30 bg-[var(--status-danger-soft)] p-4 text-xs text-[var(--status-danger)]">
            {error}
          </div>
        ) : (
          <div className="flex justify-center">
            <div
              className={cn("relative inline-block shadow-xl", filterClass)}
              style={{ width: canvasSize.w || "auto", height: canvasSize.h || "auto" }}
            >
              <canvas ref={canvasRef} className="block rounded-sm bg-white" />
              {highlightBbox && canvasSize.w > 0 && canvasSize.h > 0 && (
                <div
                  ref={highlightRef}
                  className="pointer-events-none absolute rounded-sm border-2 border-[var(--status-warn)] bg-[var(--status-warn)]/18"
                  style={{
                    left: `${highlightBbox.x * 100}%`,
                    top: `${highlightBbox.y * 100}%`,
                    width: `${highlightBbox.w * 100}%`,
                    height: `${Math.max(highlightBbox.h * 100, 2.2)}%`,
                  }}
                >
                  {highlightLabel && (
                    <span className="absolute -top-5 left-0 whitespace-nowrap rounded bg-[var(--status-warn)] px-1.5 py-0.5 text-[10px] font-semibold text-black">
                      {highlightLabel}
                    </span>
                  )}
                </div>
              )}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
