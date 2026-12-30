import * as React from "react";
import { cn } from "@/lib/format";

export interface BentoCardProps extends React.HTMLAttributes<HTMLElement> {
  as?: "div" | "section" | "article";
  interactive?: boolean;
  sheen?: boolean;
  padding?: "none" | "sm" | "md" | "lg";
}

const PADDING_MAP: Record<NonNullable<BentoCardProps["padding"]>, string> = {
  none: "p-0",
  sm: "p-3.5 sm:p-4",
  md: "p-4 sm:p-5",
  lg: "p-5 sm:p-6",
};

const SHEEN_RADIUS = 180;

export function BentoCard({
  as: Tag = "div",
  interactive = false,
  sheen = true,
  padding = "md",
  className,
  children,
  onPointerMove,
  onPointerLeave,
  ...props
}: BentoCardProps) {
  const cardRef = React.useRef<HTMLElement | null>(null);
  const sheenRef = React.useRef<HTMLDivElement | null>(null);
  const rafRef = React.useRef<number | null>(null);
  const pendingPosRef = React.useRef<{ x: number; y: number } | null>(null);

  React.useEffect(() => {
    return () => {
      if (rafRef.current !== null) {
        cancelAnimationFrame(rafRef.current);
      }
    };
  }, []);

  const handlePointerMove = (event: React.PointerEvent<HTMLElement>) => {
    if (
      sheen &&
      event.pointerType === "mouse" &&
      cardRef.current &&
      sheenRef.current
    ) {
      const rect = cardRef.current.getBoundingClientRect();
      pendingPosRef.current = {
        x: event.clientX - rect.left - SHEEN_RADIUS,
        y: event.clientY - rect.top - SHEEN_RADIUS,
      };
      if (rafRef.current === null) {
        rafRef.current = requestAnimationFrame(() => {
          rafRef.current = null;
          const pos = pendingPosRef.current;
          const el = sheenRef.current;
          if (!pos || !el) return;
          el.style.transform = `translate3d(${pos.x.toFixed(1)}px, ${pos.y.toFixed(1)}px, 0)`;
          el.style.opacity = "1";
        });
      }
    }
    onPointerMove?.(event);
  };

  const handlePointerLeave = (event: React.PointerEvent<HTMLElement>) => {
    if (rafRef.current !== null) {
      cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
    if (sheenRef.current) {
      sheenRef.current.style.opacity = "0";
    }
    onPointerLeave?.(event);
  };

  return (
    <Tag
      ref={cardRef as React.RefObject<never>}
      onPointerMove={handlePointerMove}
      onPointerLeave={handlePointerLeave}
      className={cn(
        "bento-card min-w-0",
        interactive && "bento-interactive",
        PADDING_MAP[padding],
        className,
      )}
      {...props}
    >
      {sheen && (
        <div
          aria-hidden="true"
          className="bento-sheen-clip pointer-events-none absolute inset-0 overflow-hidden rounded-[inherit]"
        >
          <div ref={sheenRef} className="bento-sheen-disk" />
        </div>
      )}
      {children}
    </Tag>
  );
}
