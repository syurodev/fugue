import { ShieldAlert } from "lucide-react";
import { type ReactNode, useState } from "react";
import { Badge } from "./Badge";
import { Button } from "./Button";
import { CodeBlock } from "./CodeBlock";
import { cn } from "./cn";
import { ScrollArea } from "./ScrollArea";
import type { StatusKind } from "./tokens";

export type ApprovalRisk = "low" | "medium" | "high";

export interface ApprovalCardProps {
  toolName: string;
  summary: string;
  commandPreview?: string;
  /** The verbatim input behind `commandPreview`, revealed by "Show full". */
  fullInput?: string;
  /** Fields of `fullInput` that `commandPreview` does not show. */
  hiddenFieldCount?: number;
  language?: string;
  risk?: ApprovalRisk;
  title?: string;
  headerIcon?: ReactNode;
  kindLabel?: string;
  originLabel?: string;
  riskLabel?: string;
  riskStatus?: StatusKind;
  envTag?: string;
  subtitle?: ReactNode;
  headerAction?: ReactNode;
  body?: ReactNode;
  errorBanner?: ReactNode;
  footer?: ReactNode;
  selected?: boolean;
  dataPart?: string;
  onActivate?: () => void;
  busy?: boolean;
  onAllow?: () => void;
  onAllowSession?: () => void;
  onDeny?: () => void;
  allowLabel?: string;
  allowSessionLabel?: string;
  denyLabel?: string;
  className?: string;
}

const RISK_META: Record<ApprovalRisk, { status: StatusKind; label: string }> = {
  low: { status: "info", label: "low risk" },
  medium: { status: "warning", label: "medium risk" },
  high: { status: "danger", label: "high risk" },
};

/** The collapsible verbatim input behind a shortened preview; closed until the user asks. */
export function ApprovalFullInput({
  input,
  open,
  onToggle,
  hiddenFieldCount = 0,
}: {
  input: string;
  open: boolean;
  onToggle: () => void;
  /** Fields of the input the preview leaves out; named on the toggle so they are not a surprise. */
  hiddenFieldCount?: number;
}) {
  return (
    <div data-part="approval-full-input" className="flex flex-col gap-xs">
      <div>
        <Button size="xs" variant="ghost" aria-expanded={open} onClick={onToggle}>
          {open ? "Hide full" : hiddenFieldCount > 0 ? `Show full (+${hiddenFieldCount} ${hiddenFieldCount === 1 ? "field" : "fields"})` : "Show full"}
        </Button>
      </div>
      {open ? (
        <ScrollArea orientation="both" className="max-h-48 rounded-md border border-border-subtle bg-surface-tinted p-md">
          <pre className="m-0 whitespace-pre-wrap break-words font-mono text-code-small text-fg">{input}</pre>
        </ScrollArea>
      ) : null}
    </div>
  );
}

/**
 * Approval and interaction card with risk/env badges, command or detail preview, and action buttons.
 */
export function ApprovalCard({
  toolName,
  summary,
  commandPreview,
  fullInput,
  hiddenFieldCount,
  language = "sh",
  risk,
  title = "Approval required",
  headerIcon,
  kindLabel,
  originLabel,
  riskLabel,
  riskStatus,
  envTag,
  subtitle,
  headerAction,
  body,
  errorBanner,
  footer,
  selected = false,
  dataPart,
  onActivate,
  busy = false,
  onAllow,
  onAllowSession,
  onDeny,
  allowLabel = "Allow",
  allowSessionLabel = "Allow for session",
  denyLabel = "Deny",
  className,
}: ApprovalCardProps) {
  const baseRiskMeta = risk ? RISK_META[risk] : undefined;
  const resolvedRiskStatus: StatusKind | undefined = riskStatus ?? baseRiskMeta?.status ?? (riskLabel ? "warning" : undefined);
  const resolvedRiskText = riskLabel ?? baseRiskMeta?.label;
  const isDanger = risk === "high" || resolvedRiskStatus === "danger";
  // Keyed by the input, so a card reused for another approval starts closed.
  const [openInput, setOpenInput] = useState<string | undefined>();
  const hasDefaultActions = Boolean(onDeny || onAllowSession || onAllow);

  return (
    <section
      aria-label={toolName ? `${title} for ${toolName}` : title}
      data-part={dataPart}
      onPointerDown={onActivate}
      onFocus={onActivate}
      className={cn(
        "flex min-w-0 flex-col gap-md rounded-xl border bg-surface-base p-lg",
        isDanger ? "border-status-danger" : selected ? "border-border ring-1 ring-border" : "border-border-subtle",
        className,
      )}
    >
      <div className="flex flex-col gap-xxs">
        <div className="flex flex-wrap items-center justify-between gap-md">
          <div className="flex min-w-0 flex-wrap items-center gap-sm">
            {headerIcon ?? (
              <ShieldAlert
                className={cn("size-[var(--icon-md)] shrink-0", isDanger ? "text-status-danger" : "text-status-warning")}
                strokeWidth={1.5}
                aria-hidden
              />
            )}
            <span className="text-label text-fg">{title}</span>
            {toolName ? <Badge code>{toolName}</Badge> : null}
            {kindLabel ? <Badge variant="neutral">{kindLabel}</Badge> : null}
            {originLabel ? (
              <Badge variant="status" status="info">
                {originLabel}
              </Badge>
            ) : null}
          </div>
          <div className="flex shrink-0 flex-wrap items-center gap-sm">
            {resolvedRiskText && resolvedRiskStatus ? (
              <Badge variant="status" status={resolvedRiskStatus}>
                {resolvedRiskText}
              </Badge>
            ) : null}
            {envTag ? (
              <Badge variant="env" env={envTag}>
                {envTag}
              </Badge>
            ) : null}
            {headerAction}
          </div>
        </div>
        {subtitle ? <div className="text-caption text-fg-muted">{subtitle}</div> : null}
      </div>

      {summary ? <p className="m-0 whitespace-pre-wrap break-words text-body text-fg-muted">{summary}</p> : null}

      {commandPreview ? <CodeBlock language={language} code={commandPreview} showLineNumbers={false} /> : null}

      {commandPreview && fullInput ? (
        <ApprovalFullInput
          input={fullInput}
          open={openInput === fullInput}
          hiddenFieldCount={hiddenFieldCount}
          onToggle={() => setOpenInput((current) => (current === fullInput ? undefined : fullInput))}
        />
      ) : null}

      {body}

      {errorBanner}

      {footer !== undefined ? (
        footer
      ) : hasDefaultActions ? (
        <div className="flex flex-wrap items-center justify-end gap-sm pt-xxs">
          {onDeny ? (
            <Button size="sm" variant="danger" disabled={busy} onClick={onDeny}>
              {denyLabel}
            </Button>
          ) : null}
          {onAllowSession ? (
            <Button size="sm" variant="bordered" disabled={busy} onClick={onAllowSession}>
              {allowSessionLabel}
            </Button>
          ) : null}
          {onAllow ? (
            <Button size="sm" variant="primary" busy={busy} onClick={onAllow}>
              {allowLabel}
            </Button>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}
