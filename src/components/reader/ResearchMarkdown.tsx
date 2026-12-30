import * as React from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { Bookmark } from "lucide-react";
import { parseCitationTokens, type ParsedCitationToken } from "@/lib/citations";

interface ResearchMarkdownProps {
  markdown: string;
  onCitationClick: (token: ParsedCitationToken) => void;
}

function renderWithCitations(
  children: React.ReactNode,
  onCitationClick: (token: ParsedCitationToken) => void,
): React.ReactNode {
  return React.Children.map(children, (child, idx) => {
    if (typeof child === "string") {
      const segments = parseCitationTokens(child);
      if (segments.length === 1 && segments[0].kind === "text") {
        return child;
      }
      return segments.map((seg, sIdx) => {
        if (seg.kind === "citation" && seg.token) {
          const tok = seg.token;
          return (
            <button
              key={`cit-${idx}-${sIdx}-${tok.label}`}
              type="button"
              onClick={() => onCitationClick(tok)}
              title={`点击右侧 PDF 跳转至 ${tok.label} 并定位`}
              className="mx-0.5 inline-flex translate-y-[-0.5px] cursor-pointer items-center gap-0.5 rounded-md border border-[var(--status-warn)]/45 bg-[var(--status-warn-soft)] px-1.5 py-0 text-[10px] font-medium leading-[1.55] text-[var(--status-warn)] transition-colors hover:border-[var(--status-warn)] hover:bg-[var(--status-warn)]/25 tabular-nums"
            >
              <Bookmark className="h-2.5 w-2.5 shrink-0" />
              <span>{tok.label}</span>
            </button>
          );
        }
        return <React.Fragment key={`txt-${idx}-${sIdx}`}>{seg.text}</React.Fragment>;
      });
    }
    return child;
  });
}

export function ResearchMarkdown({ markdown, onCitationClick }: ResearchMarkdownProps) {
  return (
    <div className="nbt-research-md space-y-2.5 text-[12.5px] leading-[1.7] text-[var(--fg-primary)]">
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        components={{
          h1: ({ children }) => (
            <h1 className="mt-3 mb-2 border-b border-[var(--border-subtle)] pb-1.5 text-[15px] font-semibold tracking-tight text-[var(--fg-primary)]">
              {renderWithCitations(children, onCitationClick)}
            </h1>
          ),
          h2: ({ children }) => (
            <h2 className="mt-3 mb-1.5 flex items-center gap-1.5 border-b border-[var(--border-subtle)]/70 pb-1 text-[13.5px] font-semibold text-[var(--fg-primary)]">
              <span className="h-3 w-1 rounded-full bg-[var(--status-safe)]" />
              <span>{renderWithCitations(children, onCitationClick)}</span>
            </h2>
          ),
          h3: ({ children }) => (
            <h3 className="mt-2.5 mb-1 text-[12.5px] font-semibold text-[var(--status-asset)]">
              {renderWithCitations(children, onCitationClick)}
            </h3>
          ),
          p: ({ children }) => (
            <p className="my-1.5 leading-[1.72] text-[var(--fg-primary)]/95">
              {renderWithCitations(children, onCitationClick)}
            </p>
          ),
          ul: ({ children }) => (
            <ul className="my-1.5 list-disc space-y-1 pl-4 text-[var(--fg-primary)]/90">
              {children}
            </ul>
          ),
          ol: ({ children }) => (
            <ol className="my-1.5 list-decimal space-y-1 pl-4 text-[var(--fg-primary)]/90">
              {children}
            </ol>
          ),
          li: ({ children }) => (
            <li className="leading-[1.68]">{renderWithCitations(children, onCitationClick)}</li>
          ),
          strong: ({ children }) => (
            <strong className="font-semibold text-[var(--fg-primary)]">
              {renderWithCitations(children, onCitationClick)}
            </strong>
          ),
          em: ({ children }) => (
            <em className="italic text-[var(--fg-secondary)]">
              {renderWithCitations(children, onCitationClick)}
            </em>
          ),
          blockquote: ({ children }) => (
            <blockquote className="my-2 rounded-r-lg border-l-2 border-[var(--status-safe)] bg-[var(--bg-surface-2)]/60 py-1.5 pr-3 pl-3 text-[12px] text-[var(--fg-secondary)]">
              {children}
            </blockquote>
          ),
          code: ({ children, className }) => {
            const isBlock = Boolean(className?.includes("language-"));
            if (isBlock) {
              return (
                <code className="block overflow-x-auto rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface-2)] p-2.5 font-mono text-[11px] text-[var(--fg-secondary)]">
                  {children}
                </code>
              );
            }
            return (
              <code className="rounded bg-[var(--bg-surface-2)] px-1 py-0.5 font-mono text-[11px] text-[var(--status-safe)] tabular-nums">
                {children}
              </code>
            );
          },
          hr: () => <hr className="my-3 border-[var(--border-subtle)]" />,
          table: ({ children }) => (
            <div className="my-2.5 overflow-x-auto rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-surface-1)]">
              <table className="w-full border-collapse text-left text-[11.5px]">{children}</table>
            </div>
          ),
          thead: ({ children }) => (
            <thead className="bg-[var(--bg-surface-2)] text-[11px] text-[var(--fg-secondary)]">
              {children}
            </thead>
          ),
          tbody: ({ children }) => (
            <tbody className="divide-y divide-[var(--border-subtle)]">{children}</tbody>
          ),
          tr: ({ children }) => (
            <tr className="transition-colors hover:bg-[var(--bg-surface-2)]/40">{children}</tr>
          ),
          th: ({ children }) => (
            <th className="whitespace-nowrap border-b border-[var(--border-subtle)] px-2.5 py-2 font-medium">
              {renderWithCitations(children, onCitationClick)}
            </th>
          ),
          td: ({ children }) => (
            <td className="px-2.5 py-1.5 align-top text-[var(--fg-primary)]/90 tabular-nums">
              {renderWithCitations(children, onCitationClick)}
            </td>
          ),
        }}
      >
        {markdown}
      </ReactMarkdown>
    </div>
  );
}
