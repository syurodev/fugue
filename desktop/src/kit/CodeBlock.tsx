import { Check, ChevronDown, ChevronRight, Copy } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button } from "./Button";
import { cn } from "./cn";
import { ScrollArea } from "./ScrollArea";

export interface CodeBlockProps {
  code: string;
  language?: string;
  filename?: string;
  showLineNumbers?: boolean;
  collapsible?: boolean;
  defaultCollapsed?: boolean;
  className?: string;
}

/**
 * Monospace code block (JetBrains Mono) with header bar, line count, copy action, and optional collapse.
 */
export function CodeBlock({ code, language, filename, showLineNumbers = true, collapsible = false, defaultCollapsed = false, className }: CodeBlockProps) {
  const [copied, setCopied] = useState(false);
  const [collapsed, setCollapsed] = useState(defaultCollapsed);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        clearTimeout(copyTimerRef.current);
        copyTimerRef.current = null;
      }
    };
  }, []);

  const rawLines = code.split("\n");
  const lines = rawLines.map((text, n) => ({ id: `L${n + 1}`, lineNo: n + 1, text }));
  const headerLabel = filename ?? language ?? "text";

  const handleCopy = async () => {
    try {
      await navigator.clipboard?.writeText(code);
      if (copyTimerRef.current !== null) {
        clearTimeout(copyTimerRef.current);
      }
      setCopied(true);
      copyTimerRef.current = setTimeout(() => {
        copyTimerRef.current = null;
        setCopied(false);
      }, 1600);
    } catch {
      setCopied(false);
    }
  };

  return (
    <div className={cn("min-w-0 max-w-full overflow-hidden rounded-lg border border-border-subtle bg-surface-tinted", className)}>
      <div className="flex items-center justify-between gap-md border-b border-border-subtle bg-surface-base px-lg py-xs">
        <div className="flex min-w-0 items-center gap-md">
          {collapsible ? (
            <button
              type="button"
              onClick={() => setCollapsed((prev) => !prev)}
              aria-expanded={!collapsed}
              className="kit-focus-ring inline-flex cursor-pointer items-center gap-xs rounded-xs text-fg-muted hover:text-fg"
            >
              {collapsed ? (
                <ChevronRight className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
              ) : (
                <ChevronDown className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
              )}
              <span className="truncate font-mono text-code-small font-medium text-fg">{headerLabel}</span>
            </button>
          ) : (
            <span className="truncate font-mono text-code-small font-medium text-fg">{headerLabel}</span>
          )}
          <span className="kit-tabular shrink-0 text-caption text-fg-muted">{lines.length} lines</span>
        </div>

        <Button
          size="xs"
          variant="ghost"
          onClick={() => void handleCopy()}
          icon={
            copied ? (
              <Check className="size-[var(--icon-xs)] text-status-success" strokeWidth={1.75} aria-hidden />
            ) : (
              <Copy className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />
            )
          }
        >
          {copied ? "Copied" : "Copy"}
        </Button>
      </div>

      {!collapsed ? (
        <ScrollArea orientation="horizontal" viewportClassName="py-md">
          <pre className="m-0 font-mono text-code text-fg">
            <code className="block min-w-full">
              {lines.map((entry) => (
                <div key={entry.id} className="flex px-lg hover:bg-hover-wash">
                  {showLineNumbers ? <span className="kit-tabular mr-lg w-[3ch] shrink-0 text-right text-fg-subtle select-none">{entry.lineNo}</span> : null}
                  <span className="whitespace-pre">{entry.text || " "}</span>
                </div>
              ))}
            </code>
          </pre>
        </ScrollArea>
      ) : null}
    </div>
  );
}
