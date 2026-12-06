import { Gauge, RotateCw } from "lucide-react";
import { useState } from "react";
import { Badge, Button, cn, Popover, Progress, Spinner } from "../../../../kit";
import type { ContextUsageVM } from "../../../data";
import { ChipButton } from "./ChipButton";

export function formatTokenCount(tokens: number): string {
  if (!Number.isFinite(tokens) || tokens <= 0) return "0";
  if (tokens >= 1_000_000) return `${(tokens / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
  if (tokens >= 1_000) return `${(tokens / 1_000).toFixed(1).replace(/\.0$/, "")}k`;
  return String(Math.round(tokens));
}

export function contextPercent(usage: ContextUsageVM | undefined): number {
  if (!usage) return 0;
  if (Number.isFinite(usage.percentage) && usage.percentage > 0) return Math.min(100, Math.round(usage.percentage));
  if (usage.windowTokens > 0 && usage.usedTokens > 0) {
    return Math.min(100, Math.round((usage.usedTokens / usage.windowTokens) * 100));
  }
  return 0;
}

export interface ContextUsagePillProps {
  readonly usage: ContextUsageVM | undefined;
  readonly isLoading: boolean;
  readonly error: Error | null;
  readonly onRefresh: () => void;
}

/** Compact context-window fill pill with an expandable segmented Progress breakdown popover. */
export function ContextUsagePill({ usage, isLoading, error, onRefresh }: ContextUsagePillProps) {
  const [open, setOpen] = useState(false);
  const pct = contextPercent(usage);
  const used = usage?.usedTokens ?? 0;
  const windowTokens = usage?.windowTokens ?? 0;
  const fraction = windowTokens > 0 ? used / windowTokens : pct / 100;
  const autoCompactFraction = usage?.autoCompactEnabled && windowTokens > 0 && usage.autoCompactAt > 0 ? usage.autoCompactAt / windowTokens : 0;

  const pillLabel = isLoading && !usage ? "…" : `${pct}%`;
  const pillTitle = usage
    ? `Context window: ${used.toLocaleString("en-US")} / ${windowTokens.toLocaleString("en-US")} tokens (${pct}%)`
    : "Context window usage";

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (next) onRefresh();
      }}
      side="top"
      align="end"
      className="w-[320px] p-md"
      trigger={
        <ChipButton
          data-part="context-usage-pill"
          icon={<Gauge className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
          label={pillLabel}
          warning={pct >= 70}
          aria-label={`Context usage ${pillLabel}`}
          title={pillTitle}
          className={cn(pct >= 85 && "text-status-danger")}
        />
      }
    >
      <div data-part="context-usage-popover" className="flex flex-col gap-md">
        <div className="flex items-center justify-between gap-sm">
          <div className="flex min-w-0 items-center gap-xs">
            <span className="text-label text-fg">Context window</span>
            {usage?.model ? <Badge variant="neutral">{usage.model}</Badge> : null}
          </div>
          <Button size="xs" variant="ghost" aria-label="Refresh context usage" title="Refresh" onClick={onRefresh} disabled={isLoading}>
            {isLoading ? <Spinner size="xs" label="Loading context usage" /> : <RotateCw className="size-[var(--icon-xs)]" aria-hidden />}
          </Button>
        </div>

        {error ? <p className="m-0 text-small text-status-danger">{error.message}</p> : null}

        <div className="flex flex-col gap-xs">
          <Progress value={fraction} secondary={autoCompactFraction} label="Context window usage" />
          <div className="flex items-center justify-between text-small text-fg-muted kit-tabular">
            <span>
              {formatTokenCount(used)} / {formatTokenCount(windowTokens)} tokens
            </span>
            <span className="font-medium text-fg">{pct}%</span>
          </div>
        </div>

        {usage && usage.categories.length > 0 ? (
          <div className="flex max-h-[200px] flex-col gap-xs overflow-y-auto border-t border-border-subtle pt-sm">
            {usage.categories.map((cat) => {
              const catFraction = windowTokens > 0 ? cat.tokens / windowTokens : 0;
              return (
                <div key={cat.name} className="flex flex-col gap-xxs">
                  <div className="flex items-center justify-between gap-sm text-small">
                    <div className="flex min-w-0 items-center gap-xs">
                      <span className="truncate text-fg">{cat.name}</span>
                      {cat.deferred ? <Badge variant="neutral">deferred</Badge> : null}
                    </div>
                    <span className="shrink-0 font-mono text-code-small text-fg-muted kit-tabular">{formatTokenCount(cat.tokens)}</span>
                  </div>
                  <Progress size="sm" tone="info" value={catFraction} label={`${cat.name} tokens`} />
                </div>
              );
            })}
          </div>
        ) : null}

        {usage?.autoCompactEnabled && usage.autoCompactAt > 0 ? (
          <div className="border-t border-border-subtle pt-xs text-caption text-fg-subtle">Auto-compact at {formatTokenCount(usage.autoCompactAt)} tokens</div>
        ) : null}
      </div>
    </Popover>
  );
}
