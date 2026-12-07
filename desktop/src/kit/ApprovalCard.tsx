import { ShieldAlert } from "lucide-react";
import { type ReactNode, useState } from "react";
import { ApprovalDetailView } from "./ApprovalDetail";
import { Badge, Chip } from "./Badge";
import { Button } from "./Button";
import { CodeBlock } from "./CodeBlock";
import { cn } from "./cn";
import type { StatusKind } from "./tokens";

export type ApprovalRisk = "low" | "medium" | "high";

export interface ApprovalCardProps {
  toolName: string;
  /** The vendor worker that raised the request (agy swarm): chip text and the tooltip with the full id. */
  worker?: { label: string; title: string };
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
  /** Emphasis of the Allow button; `primary` unless the caller needs it quieter (FUG-199). */
  allowVariant?: "primary" | "secondary";
  allowSessionVariant?: "bordered" | "primary";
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
      {open ? <ApprovalDetailView detail={input} /> : null}
    </div>
  );
}

/** One pill for the two risk signals (env tag, risk) so the header names each only once. */
function resolveRiskPill(
  envTag: string | undefined,
  riskText: string | undefined,
  riskStatus: StatusKind | undefined,
): { text: string; status: StatusKind } | undefined {
  const envStatus: StatusKind | undefined = envTag ? (envTag === "prod" ? "danger" : "warning") : undefined;
  if (envTag && riskText && riskStatus) {
    return { text: `${envTag} · ${riskText}`, status: envStatus === "danger" || riskStatus === "danger" ? "danger" : "warning" };
  }
  if (riskText && riskStatus) return { text: riskText, status: riskStatus };
  return undefined;
}

/**
 * Approval and interaction card with risk/env badges, command or detail preview, and action buttons.
 */
export function ApprovalCard({
  toolName,
  worker,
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
  allowVariant = "primary",
  allowSessionVariant = "bordered",
  className,
}: ApprovalCardProps) {
  const baseRiskMeta = risk ? RISK_META[risk] : undefined;
  const resolvedRiskStatus: StatusKind | undefined = riskStatus ?? baseRiskMeta?.status ?? (riskLabel ? "warning" : undefined);
  const resolvedRiskText = riskLabel ?? baseRiskMeta?.label;
  const riskPill = resolveRiskPill(envTag, resolvedRiskText, resolvedRiskStatus);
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
            {worker ? <Chip readOnly label={worker.label} title={worker.title} /> : null}
            {originLabel ? (
              <Badge variant="status" status="info">
                {originLabel}
              </Badge>
            ) : null}
          </div>
          <div className="flex shrink-0 flex-wrap items-center gap-sm">
            {riskPill ? (
              <Badge variant="status" status={riskPill.status}>
                {riskPill.text}
              </Badge>
            ) : envTag ? (
              <Badge variant="env" env={envTag}>
                {envTag}
              </Badge>
            ) : null}
            {headerAction}
          </div>
        </div>
        {subtitle || kindLabel ? (
          <div className="text-caption text-fg-muted">
            {kindLabel ? <span data-part="approval-kind">{kindLabel}</span> : null}
            {kindLabel && subtitle ? " · " : null}
            {subtitle}
          </div>
        ) : null}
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
            <Button size="sm" variant={allowSessionVariant} disabled={busy} onClick={onAllowSession}>
              {allowSessionLabel}
            </Button>
          ) : null}
          {onAllow ? (
            <Button size="sm" variant={allowVariant} busy={busy} onClick={onAllow}>
              {allowLabel}
            </Button>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}
