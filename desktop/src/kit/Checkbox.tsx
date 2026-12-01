import { Checkbox as BaseCheckbox } from "@base-ui/react/checkbox";
import { Check, Minus } from "lucide-react";
import { useId } from "react";
import { cn } from "./cn";

export interface CheckboxProps {
  label?: string;
  checked?: boolean;
  defaultChecked?: boolean;
  indeterminate?: boolean;
  onCheckedChange?: (checked: boolean) => void;
  disabled?: boolean;
  name?: string;
  id?: string;
  className?: string;
}

/**
 * Three-state checkbox (§6.10: off, on, indeterminate/mixed) backed by Base UI Checkbox.
 */
export function Checkbox({ label, checked, defaultChecked, indeterminate = false, onCheckedChange, disabled = false, name, id, className }: CheckboxProps) {
  const autoId = useId();
  const controlId = id ?? autoId;

  return (
    <div className={cn("inline-flex min-h-[var(--hit-min)] items-center gap-md", disabled && "opacity-[var(--opacity-disabled)]", className)}>
      <BaseCheckbox.Root
        id={controlId}
        name={name}
        checked={checked}
        defaultChecked={defaultChecked}
        indeterminate={indeterminate}
        disabled={disabled}
        onCheckedChange={(next) => onCheckedChange?.(next)}
        className={cn(
          "kit-focus-ring inline-flex size-[var(--icon-md)] shrink-0 items-center justify-center rounded-xs border transition-colors",
          "duration-[var(--duration-snappy)] ease-[var(--ease-snappy)] cursor-pointer",
          "border-border bg-fill-soft hover:bg-fill-soft-hover",
          "data-[checked]:border-action data-[checked]:bg-action data-[checked]:text-action-fg",
          "data-[indeterminate]:border-action data-[indeterminate]:bg-action data-[indeterminate]:text-action-fg",
          "data-[disabled]:cursor-not-allowed",
        )}
      >
        <BaseCheckbox.Indicator keepMounted className="inline-flex items-center justify-center text-current data-[unchecked]:hidden">
          {indeterminate ? (
            <Minus className="size-[var(--icon-xs)]" strokeWidth={2} aria-hidden />
          ) : (
            <Check className="size-[var(--icon-xs)]" strokeWidth={2} aria-hidden />
          )}
        </BaseCheckbox.Indicator>
      </BaseCheckbox.Root>

      {label ? (
        <label htmlFor={controlId} className={cn("text-body text-fg select-none", disabled ? "cursor-not-allowed" : "cursor-pointer")}>
          {label}
        </label>
      ) : null}
    </div>
  );
}
