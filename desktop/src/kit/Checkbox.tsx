import { useId } from "react";
import { cn } from "./cn";
import { ShadcnCheckbox } from "./shadcn-checkbox";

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
 * Three-state checkbox (§6.10: off, on, indeterminate/mixed): the shadcn base-nova checkbox (kit/shadcn-checkbox.tsx) with the kit's
 * size, hit area and an optional label beside it. Clicking the label toggles the box.
 */
export function Checkbox({ label, checked, defaultChecked, indeterminate = false, onCheckedChange, disabled = false, name, id, className }: CheckboxProps) {
  const autoId = useId();
  const controlId = id ?? autoId;

  return (
    <div className={cn("inline-flex min-h-[var(--hit-min)] items-center gap-md", disabled && "opacity-[var(--opacity-disabled)]", className)}>
      <ShadcnCheckbox
        id={controlId}
        name={name}
        checked={checked}
        defaultChecked={defaultChecked}
        indeterminate={indeterminate}
        disabled={disabled}
        onCheckedChange={(next) => onCheckedChange?.(next)}
        className="size-[var(--icon-md)] cursor-pointer data-[disabled]:cursor-not-allowed"
      />
      {label ? (
        <label htmlFor={controlId} className={cn("text-body text-fg select-none", disabled ? "cursor-not-allowed" : "cursor-pointer")}>
          {label}
        </label>
      ) : null}
    </div>
  );
}
