import { ShieldAlert } from "lucide-react";
import { Badge } from "./Badge";
import { Button } from "./Button";
import { CodeBlock } from "./CodeBlock";
import { cn } from "./cn";
import type { StatusKind } from "./tokens";

export type ApprovalRisk = "low" | "medium" | "high";

export interface ApprovalCardProps {
  toolName: string;
  summary: string;
  commandPreview?: string;
  language?: string;
  risk: ApprovalRisk;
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

/**
 * In-transcript approval request card with risk badge, command preview, and Allow / Allow for session / Deny actions.
 */
export function ApprovalCard({
  toolName,
  summary,
  commandPreview,
  language = "sh",
  risk,
  busy = false,
  onAllow,
  onAllowSession,
  onDeny,
  allowLabel = "Allow",
  allowSessionLabel = "Allow for session",
  denyLabel = "Deny",
  className,
}: ApprovalCardProps) {
  const riskMeta = RISK_META[risk];

  return (
    <section
      aria-label={`Approval request for ${toolName}`}
      className={cn(
        "flex flex-col gap-md rounded-xl border bg-surface-base p-lg",
        risk === "high" ? "border-status-danger" : "border-border-subtle",
        className,
      )}
    >
      <div className="flex flex-wrap items-center justify-between gap-md">
        <div className="flex items-center gap-sm">
          <ShieldAlert
            className={cn("size-[var(--icon-md)] shrink-0", risk === "high" ? "text-status-danger" : "text-status-warning")}
            strokeWidth={1.5}
            aria-hidden
          />
          <span className="text-label text-fg">Approval required</span>
          <Badge code>{toolName}</Badge>
        </div>
        <Badge variant="status" status={riskMeta.status}>
          {riskMeta.label}
        </Badge>
      </div>

      <p className="m-0 text-body text-fg-muted">{summary}</p>

      {commandPreview ? <CodeBlock language={language} code={commandPreview} showLineNumbers={false} /> : null}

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
    </section>
  );
}
