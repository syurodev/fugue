import { RotateCw } from "lucide-react";
import { useState } from "react";
import { AnimatedNumber, Badge, Button, cn, Popover, Progress, Spinner } from "../../../../kit";
import type { ContextUsageVM } from "../../../data";

const RING_RADIUS = 7;
const RING_CIRCUMFERENCE = 2 * Math.PI * RING_RADIUS;
const MIN_VISIBLE_FRACTION = 0.05;

export function formatTokenCount(tokens: number): string {
  if (!Number.isFinite(tokens) || tokens <= 0) return "0";
  if (tokens >= 1_000_000) return `${(tokens / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
  if (tokens >= 1_000) return `${(tokens / 1_000).toFixed(1).replace(/\.0$/, "")}k`;
  return String(Math.round(tokens));
}

/** The digits and unit of `formatTokenCount`, split so the digits can roll: 84000 -> 84 and `k`. */
export function tokenParts(tokens: number): { readonly value: number; readonly suffix: string } {
  if (!Number.isFinite(tokens) || tokens <= 0) return { value: 0, suffix: "" };
  if (tokens >= 1_000_000) return { value: Number((tokens / 1_000_000).toFixed(1)), suffix: "M" };
  if (tokens >= 1_000) return { value: Number((tokens / 1_000).toFixed(1)), suffix: "k" };
  return { value: Math.round(tokens), suffix: "" };
}

function TokenCount({ tokens }: { readonly tokens: number }) {
  const { value, suffix } = tokenParts(tokens);
  return <AnimatedNumber value={value} suffix={suffix} maximumFractionDigits={1} />;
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

  const pillText = isLoading && !usage ? "…" : `${pct}%`;
  const pillTitle = usage
    ? `Context window: ${used.toLocaleString("en-US")} / ${windowTokens.toLocaleString("en-US")} tokens (${pct}%)`
    : "Context window usage";
  const clampedFraction = Math.max(0, Math.min(1, fraction));
  const arcFraction = pct > 0 ? Math.max(MIN_VISIBLE_FRACTION, clampedFraction) : 0;
  const strokeDashoffset = RING_CIRCUMFERENCE * (1 - arcFraction);
  const ringToneClass = pct >= 85 ? "text-status-danger" : pct >= 70 ? "text-status-warning" : "text-action";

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
        <button
          type="button"
          data-part="context-usage-pill"
          aria-label={`Context usage ${pillText}`}
          title={pillTitle}
          className={cn(
            "kit-focus-ring kit-pressable inline-flex size-[var(--control-sm)] shrink-0 cursor-pointer items-center justify-center rounded-full hover:bg-hover-wash",
            isLoading && !usage && "animate-pulse motion-reduce:animate-none",
          )}
        >
          <svg viewBox="0 0 20 20" className="size-[18px]" aria-hidden>
            <circle cx="10" cy="10" r={RING_RADIUS} fill="none" strokeWidth={2.5} className="stroke-border-subtle" />
            {arcFraction > 0 ? (
              <circle
                cx="10"
                cy="10"
                r={RING_RADIUS}
                fill="none"
                stroke="currentColor"
                strokeWidth={2.5}
                strokeLinecap="round"
                strokeDasharray={RING_CIRCUMFERENCE}
                strokeDashoffset={strokeDashoffset}
                transform="rotate(-90 10 10)"
                className={cn("transition-[stroke-dashoffset] duration-200 motion-reduce:transition-none", ringToneClass)}
              />
            ) : null}
          </svg>
        </button>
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
              <TokenCount tokens={used} /> / <TokenCount tokens={windowTokens} /> tokens
            </span>
            <span className="font-medium text-fg">
              <AnimatedNumber value={pct} suffix="%" />
            </span>
          </div>
        </div>

        {usage && usage.categories.length > 0 ? (
          <div
            data-part="context-usage-categories"
            className="flex max-h-[200px] min-w-0 flex-col gap-xs overflow-y-auto pr-xs [scrollbar-gutter:stable] border-t border-border-subtle pt-sm"
          >
            {usage.categories.map((cat) => {
              const catFraction = windowTokens > 0 ? cat.tokens / windowTokens : 0;
              return (
                <div key={cat.name} className="flex min-w-0 flex-col gap-xxs">
                  <div className="flex min-w-0 items-center justify-between gap-sm text-small">
                    <div className="flex min-w-0 items-center gap-xs">
                      <span className="truncate text-fg">{cat.name}</span>
                      {cat.deferred ? (
                        <Badge variant="neutral" className="shrink-0">
                          deferred
                        </Badge>
                      ) : null}
                    </div>
                    <span className="shrink-0 font-mono text-code-small text-fg-muted kit-tabular">
                      <TokenCount tokens={cat.tokens} />
                    </span>
                  </div>
                  <Progress size="sm" tone="info" value={catFraction} label={`${cat.name} tokens`} />
                </div>
              );
            })}
          </div>
        ) : null}

        {usage?.autoCompactEnabled && usage.autoCompactAt > 0 ? (
          <div className="border-t border-border-subtle pt-xs text-caption text-fg-subtle">
            Auto-compact at <TokenCount tokens={usage.autoCompactAt} /> tokens
          </div>
        ) : null}
      </div>
    </Popover>
  );
}
