import { Button as BaseButton } from "@base-ui/react/button";
import type { ComponentPropsWithoutRef, ReactNode, Ref } from "react";
import { cn } from "./cn";
import { Spinner } from "./Spinner";
import type { ControlSize } from "./tokens";

export type ButtonVariant = "secondary" | "primary" | "bordered" | "ghost" | "danger" | "link";

export interface ButtonProps extends Omit<ComponentPropsWithoutRef<typeof BaseButton>, "children" | "className"> {
  children?: ReactNode;
  variant?: ButtonVariant;
  size?: ControlSize;
  icon?: ReactNode;
  trailingIcon?: ReactNode;
  busy?: boolean;
  block?: boolean;
  wrap?: boolean;
  className?: string;
  ref?: Ref<HTMLButtonElement>;
}

const VARIANT_CLASSES: Record<ButtonVariant, string> = {
  secondary: "bg-fill-soft text-fg hover:bg-fill-soft-hover active:bg-pressed-wash border border-transparent",
  primary: "bg-action text-action-fg hover:bg-action-hover active:bg-action-pressed border border-transparent",
  bordered: "bg-transparent text-fg border border-border-subtle hover:bg-hover-wash active:bg-pressed-wash",
  ghost: "bg-transparent text-fg border border-transparent hover:bg-hover-wash active:bg-pressed-wash",
  danger: "bg-danger-soft text-danger-fg hover:bg-danger-soft-hover active:bg-danger-soft-pressed border border-transparent",
  link: "bg-transparent text-link border border-transparent underline underline-offset-4 hover:opacity-85 active:opacity-70 px-xs",
};

const SIZE_CLASSES: Record<ControlSize, string> = {
  xs: "min-h-[var(--control-xs)] px-md gap-xs text-small font-medium rounded-sm",
  sm: "min-h-[var(--control-sm)] px-lg gap-sm text-label rounded-md",
  md: "min-h-[var(--control-md)] px-lg gap-sm text-label rounded-md",
  lg: "min-h-[var(--control-lg)] px-xl gap-md text-label rounded-md",
};

/**
 * Pressable button (§6.2) backed by Base UI Button with six variants and four control sizes.
 */
export function Button({
  children,
  variant = "secondary",
  size = "md",
  icon,
  trailingIcon,
  busy = false,
  disabled = false,
  block = false,
  wrap = false,
  className,
  ref,
  ...props
}: ButtonProps) {
  const isDisabled = disabled || busy;
  return (
    <BaseButton
      ref={ref}
      disabled={isDisabled}
      focusableWhenDisabled={busy}
      aria-busy={busy || undefined}
      className={cn(
        "kit-focus-ring kit-pressable inline-flex items-center justify-center select-none cursor-pointer",
        "disabled:cursor-not-allowed disabled:opacity-[var(--opacity-disabled)]",
        "data-[disabled]:cursor-not-allowed data-[disabled]:opacity-[var(--opacity-disabled)]",
        SIZE_CLASSES[size],
        VARIANT_CLASSES[variant],
        block ? "w-full" : "w-fit",
        wrap ? "whitespace-normal text-center py-xs" : "whitespace-nowrap",
        className,
      )}
      {...props}
    >
      {busy ? <Spinner size={size === "lg" ? "md" : "sm"} /> : icon ? <span className="inline-flex shrink-0 items-center">{icon}</span> : null}
      {children != null && <span>{children}</span>}
      {trailingIcon ? <span className="inline-flex shrink-0 items-center">{trailingIcon}</span> : null}
    </BaseButton>
  );
}
