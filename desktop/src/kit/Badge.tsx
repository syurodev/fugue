import { Button as BaseButton } from "@base-ui/react/button";
import type { ReactNode, Ref } from "react";
import { cn } from "./cn";
import { Spinner } from "./Spinner";
import type { EnvKind, HueName, StatusKind } from "./tokens";

export type BadgeVariant = "neutral" | "status" | "hue" | "env";

export interface BadgeProps {
  children: ReactNode;
  variant?: BadgeVariant;
  status?: StatusKind;
  hue?: HueName;
  env?: EnvKind | string;
  icon?: ReactNode;
  code?: boolean;
  busy?: boolean;
  /** Native tooltip, for a chip whose text is shortened. */
  title?: string;
  className?: string;
}

const STATUS_CLASSES: Record<StatusKind, string> = {
  info: "bg-tone-info-bg text-tone-info-fg",
  success: "bg-tone-success-bg text-tone-success-fg",
  warning: "bg-tone-warning-bg text-tone-warning-fg",
  danger: "bg-tone-danger-bg text-tone-danger-fg",
};

const HUE_CLASSES: Record<HueName, string> = {
  red: "bg-tone-red-bg text-tone-red-fg",
  orange: "bg-tone-orange-bg text-tone-orange-fg",
  yellow: "bg-tone-yellow-bg text-tone-yellow-fg",
  green: "bg-tone-green-bg text-tone-green-fg",
  teal: "bg-tone-teal-bg text-tone-teal-fg",
  blue: "bg-tone-blue-bg text-tone-blue-fg",
  violet: "bg-tone-violet-bg text-tone-violet-fg",
  pink: "bg-tone-pink-bg text-tone-pink-fg",
};

function envToneClass(env?: string): string {
  if (env === "prod") return STATUS_CLASSES.danger;
  if (env === "dev") return "bg-fill-soft text-fg";
  return STATUS_CLASSES.warning;
}

/**
 * Non-interactive pill tag/badge (§6.4) using mode-matched >=4.5:1 soft tones.
 */
export function Badge({ children, variant = "neutral", status = "info", hue = "blue", env, icon, code = false, busy = false, title, className }: BadgeProps) {
  let toneClass = "bg-fill-soft text-fg";
  if (variant === "status") toneClass = STATUS_CLASSES[status];
  else if (variant === "hue") toneClass = HUE_CLASSES[hue];
  else if (variant === "env") toneClass = envToneClass(env);

  return (
    <span
      title={title}
      className={cn(
        "inline-flex items-center gap-xs rounded-full select-none whitespace-nowrap",
        code ? "px-md py-xxs font-mono text-code-small" : "px-md py-xxs text-small",
        toneClass,
        className,
      )}
    >
      {busy ? <Spinner size="xs" /> : icon ? <span className="inline-flex shrink-0 items-center">{icon}</span> : null}
      <span className="min-w-0">{children}</span>
    </span>
  );
}

export interface ChipProps {
  label: string;
  prefix?: string;
  suffix?: ReactNode;
  icon?: ReactNode;
  trailingIcon?: ReactNode;
  trailingAction?: ReactNode;
  code?: boolean;
  labelClassName?: string;
  active?: boolean;
  warning?: boolean;
  disabled?: boolean;
  readOnly?: boolean;
  onClick?: () => void;
  title?: string;
  className?: string;
  /** Optional data-* attributes forwarded to the root element. */
  [dataAttr: `data-${string}`]: string | undefined;
  /** Props a Base UI trigger passes down (aria-expanded, ref, handlers) when the chip is a menu or popover trigger. */
  ref?: Ref<HTMLButtonElement>;
}

/**
 * Compact interactive or read-only composer/filter chip pill (desktop-app §5 / FUG-121).
 */
export function Chip({
  label,
  prefix,
  suffix,
  icon,
  trailingIcon,
  trailingAction,
  code = false,
  labelClassName,
  active = false,
  warning = false,
  disabled = false,
  readOnly = false,
  onClick,
  title,
  className,
  ref,
  ...triggerProps
}: ChipProps) {
  const content = (
    <>
      {icon ? <span className={cn("inline-flex shrink-0 items-center", warning ? "text-status-warning" : "text-icon-muted")}>{icon}</span> : null}
      {prefix ? <span className="text-fg-muted shrink-0">{prefix}</span> : null}
      <span
        className={cn(
          code ? "shrink-0 font-mono text-code-small" : "truncate",
          warning ? "text-status-warning font-medium" : "text-fg font-medium",
          labelClassName,
        )}
      >
        {label}
      </span>
      {suffix ? typeof suffix === "string" ? <span className="text-fg-muted shrink-0">{suffix}</span> : suffix : null}
      {trailingIcon ? <span className="inline-flex shrink-0 items-center text-icon-muted">{trailingIcon}</span> : null}
      {readOnly && trailingAction ? <span className="inline-flex shrink-0 items-center">{trailingAction}</span> : null}
    </>
  );

  const baseClass = cn(
    "inline-flex min-h-[var(--control-xs)] max-w-full items-center gap-xs rounded-full px-md text-small border transition-colors",
    active ? "bg-selected-wash border-border" : "bg-fill-soft border-border-subtle",
    disabled && "opacity-[var(--opacity-disabled)] cursor-not-allowed",
    className,
  );

  if (readOnly) {
    return (
      <span {...triggerProps} title={title ?? label} className={cn(baseClass, "select-none")}>
        {content}
      </span>
    );
  }

  return (
    <BaseButton
      {...triggerProps}
      ref={ref}
      type="button"
      disabled={disabled}
      onClick={onClick}
      aria-pressed={active || undefined}
      title={title ?? label}
      className={cn(baseClass, "kit-focus-ring kit-pressable cursor-pointer hover:bg-fill-soft-hover active:bg-pressed-wash", "disabled:pointer-events-none")}
    >
      {content}
    </BaseButton>
  );
}
