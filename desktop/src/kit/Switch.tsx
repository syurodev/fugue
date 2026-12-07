import { Switch as BaseSwitch } from "@base-ui/react/switch";
import { AlertCircle } from "lucide-react";
import { useId } from "react";
import { cn } from "./cn";
import { Spinner } from "./Spinner";

export type SwitchStatus = "idle" | "pending" | "error";

export type SwitchSize = "default" | "sm";

export interface SwitchProps {
  label?: string;
  /** Accessible name when no visible `label` is given. */
  "aria-label"?: string;
  tabIndex?: number;
  /** `sm` is the list-row size (28 x 16), so a row keeps one height. */
  size?: SwitchSize;
  checked?: boolean;
  defaultChecked?: boolean;
  onCheckedChange?: (checked: boolean) => void;
  status?: SwitchStatus;
  disabled?: boolean;
  name?: string;
  id?: string;
  className?: string;
}

/**
 * Toggle switch (§6.11) backed by Base UI Switch with idle, pending and error confirmation states.
 */
export function Switch({
  label,
  "aria-label": ariaLabel,
  tabIndex,
  size = "default",
  checked,
  defaultChecked,
  onCheckedChange,
  status = "idle",
  disabled = false,
  name,
  id,
  className,
}: SwitchProps) {
  const autoId = useId();
  const controlId = id ?? autoId;
  const isBusy = status === "pending";
  const isDisabled = disabled || isBusy;

  return (
    <div className={cn("inline-flex min-h-[var(--hit-min)] items-center gap-md", disabled && "opacity-[var(--opacity-disabled)]", className)}>
      <BaseSwitch.Root
        id={controlId}
        name={name}
        aria-label={label ? undefined : ariaLabel}
        tabIndex={tabIndex}
        checked={checked}
        defaultChecked={defaultChecked}
        disabled={isDisabled}
        aria-busy={isBusy || undefined}
        onCheckedChange={(next) => onCheckedChange?.(next)}
        className={cn(
          "kit-focus-ring relative inline-flex shrink-0 items-center rounded-full p-[var(--space-xxs)] transition-colors",
          "duration-[var(--duration-snappy)] ease-[var(--ease-snappy)] cursor-pointer",
          size === "sm" ? "h-4 w-7" : "h-[var(--switch-track-h)] w-[var(--switch-track-w)]",
          "bg-line-rest data-[checked]:bg-action",
          status === "error" && "ring-[var(--hairline-medium)] ring-status-danger",
          "data-[disabled]:cursor-not-allowed",
        )}
      >
        <BaseSwitch.Thumb
          className={cn(
            "pointer-events-none block rounded-full transition-transform",
            size === "sm" ? "size-3 data-[checked]:translate-x-3" : "size-[var(--switch-thumb-d)] data-[checked]:translate-x-[16px]",
            "duration-[var(--duration-snappy)] ease-[var(--ease-snappy)]",
            "bg-canvas-bg data-[checked]:bg-action-fg translate-x-0",
          )}
        />
      </BaseSwitch.Root>

      {label ? (
        <label htmlFor={controlId} className={cn("text-body text-fg select-none", isDisabled ? "cursor-not-allowed" : "cursor-pointer")}>
          {label}
        </label>
      ) : null}

      {status === "pending" ? <Spinner size="xs" className="text-fg-muted" /> : null}
      {status === "error" ? <AlertCircle className="size-[var(--icon-sm)] text-status-danger" strokeWidth={1.5} aria-hidden /> : null}
    </div>
  );
}
