import { AlertCircle, AlertTriangle, Info, X } from "lucide-react";
import type { ReactNode } from "react";
import { Button } from "./Button";
import { cn } from "./cn";
import { IconButton } from "./IconButton";

export type BannerKind = "info" | "warning" | "danger";

export interface BannerProps {
  kind?: BannerKind;
  title?: string;
  message: ReactNode;
  actionLabel?: string;
  onAction?: () => void;
  /** More than one action: the controls are drawn after the message, before the dismiss button. */
  actions?: ReactNode;
  dismissible?: boolean;
  onDismiss?: () => void;
  visible?: boolean;
  className?: string;
}

const KIND_CLASSES: Record<BannerKind, string> = {
  info: "bg-tone-info-bg text-tone-info-fg",
  warning: "bg-tone-warning-bg text-tone-warning-fg",
  danger: "bg-tone-danger-bg text-tone-danger-fg",
};

function kindIcon(kind: BannerKind) {
  if (kind === "warning") return <AlertTriangle className="size-[var(--icon-md)] shrink-0" strokeWidth={1.5} aria-hidden />;
  if (kind === "danger") return <AlertCircle className="size-[var(--icon-md)] shrink-0" strokeWidth={1.5} aria-hidden />;
  return <Info className="size-[var(--icon-md)] shrink-0" strokeWidth={1.5} aria-hidden />;
}

/**
 * In-flow status banner (§6.24): radius.lg, soft status tone, optional action and dismiss controls.
 */
export function Banner({
  kind = "info",
  title,
  message,
  actionLabel,
  onAction,
  actions,
  dismissible = false,
  onDismiss,
  visible = true,
  className,
}: BannerProps) {
  if (!visible) return null;

  return (
    <div
      role={kind === "danger" ? "alert" : "status"}
      className={cn("flex w-full flex-wrap items-start justify-between gap-md rounded-lg px-lg py-md", KIND_CLASSES[kind], className)}
    >
      <div className="flex min-w-[min(160px,100%)] flex-1 items-start gap-md">
        <span className="mt-xxs inline-flex shrink-0">{kindIcon(kind)}</span>
        <div className="min-w-0 flex-1">
          {title ? <div className="text-label">{title}</div> : null}
          <div className="text-body">{message}</div>
        </div>
      </div>

      {actionLabel || actions || dismissible ? (
        <div className="flex shrink-0 flex-wrap items-center gap-xs">
          {actionLabel ? (
            <Button size="sm" variant="secondary" onClick={onAction}>
              {actionLabel}
            </Button>
          ) : null}
          {actions}
          {dismissible ? (
            <IconButton
              size="xs"
              variant="ghost"
              label="Dismiss banner"
              onClick={onDismiss}
              icon={<X className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
            />
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
