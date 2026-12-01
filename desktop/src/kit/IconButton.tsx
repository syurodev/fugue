import { Button as BaseButton } from "@base-ui/react/button";
import type { ComponentPropsWithoutRef, ReactNode } from "react";
import { cn } from "./cn";
import { Spinner } from "./Spinner";
import type { ControlSize } from "./tokens";

export type IconButtonVariant = "ghost" | "secondary" | "bordered" | "primary-round";

export interface IconButtonProps extends Omit<ComponentPropsWithoutRef<typeof BaseButton>, "children" | "aria-label" | "className"> {
  icon: ReactNode;
  /** Accessible name (required per ui-kit §6.3). Also used as default title if none supplied. */
  label: string;
  variant?: IconButtonVariant;
  size?: ControlSize;
  toggled?: boolean;
  busy?: boolean;
  round?: boolean;
  /** Swaps outer focus ring for hover wash on edge-pinned chrome buttons (§3.4, FUG-109). */
  focusWash?: boolean;
  className?: string;
}

const SIZE_CLASSES: Record<ControlSize, string> = {
  xs: "size-[var(--control-xs)] min-w-[var(--hit-min)] min-h-[var(--hit-min)]",
  sm: "size-[var(--control-sm)]",
  md: "size-[var(--control-md)]",
  lg: "size-[var(--control-lg)]",
};

const VARIANT_CLASSES: Record<IconButtonVariant, string> = {
  ghost: "bg-transparent text-fg border border-transparent hover:bg-hover-wash active:bg-pressed-wash",
  secondary: "bg-fill-soft text-fg border border-transparent hover:bg-fill-soft-hover active:bg-pressed-wash",
  bordered: "bg-transparent text-fg border border-border-subtle hover:bg-hover-wash active:bg-pressed-wash",
  "primary-round": "bg-action text-action-fg border border-transparent hover:bg-action-hover active:bg-action-pressed",
};

/**
 * Square or circular icon-only action control (§6.3) backed by Base UI Button.
 */
export function IconButton({
  icon,
  label,
  variant = "ghost",
  size = "md",
  toggled = false,
  busy = false,
  disabled = false,
  round = false,
  focusWash = false,
  title,
  className,
  ...props
}: IconButtonProps) {
  const isDisabled = disabled || busy;
  const isRound = round || variant === "primary-round";

  return (
    <BaseButton
      aria-label={label}
      aria-pressed={toggled || undefined}
      aria-busy={busy || undefined}
      title={title ?? label}
      disabled={isDisabled}
      focusableWhenDisabled={busy}
      className={cn(
        "kit-pressable inline-flex shrink-0 items-center justify-center select-none cursor-pointer",
        focusWash ? "focus-visible:outline-none focus-visible:bg-hover-wash" : "kit-focus-ring",
        toggled && variant !== "primary-round" && (focusWash ? "bg-selected-wash focus-visible:bg-selected-focus-wash" : "bg-selected-wash"),
        "disabled:cursor-not-allowed disabled:opacity-[var(--opacity-disabled)]",
        "data-[disabled]:cursor-not-allowed data-[disabled]:opacity-[var(--opacity-disabled)]",
        SIZE_CLASSES[size],
        VARIANT_CLASSES[variant],
        isRound ? "rounded-full" : "rounded-md",
        className,
      )}
      {...props}
    >
      {busy ? <Spinner size={size === "lg" ? "md" : "sm"} /> : <span className="inline-flex items-center justify-center">{icon}</span>}
    </BaseButton>
  );
}
