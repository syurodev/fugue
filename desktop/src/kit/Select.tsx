import { CSPProvider } from "@base-ui/react/csp-provider";
import { Field as BaseField } from "@base-ui/react/field";
import { Select as BaseSelect } from "@base-ui/react/select";
import { Check, ChevronDown } from "lucide-react";
import type { ReactNode } from "react";
import { cn } from "./cn";

export interface SelectOption {
  value: string;
  label: string;
  icon?: ReactNode;
  /** A secondary line under the label in the list (not in the trigger), cut with an ellipsis. */
  detail?: string;
  disabled?: boolean;
}

export interface SelectProps {
  options: readonly SelectOption[];
  value?: string | null;
  defaultValue?: string | null;
  onValueChange?: (value: string | null) => void;
  label?: string;
  /** Shown after the label, such as a marker that the value came from somewhere else. */
  labelAdornment?: ReactNode;
  placeholder?: string;
  helper?: string;
  error?: string;
  disabled?: boolean;
  block?: boolean;
  /** Open the list over the trigger, with the chosen item on it (the default), or below it. */
  alignItemWithTrigger?: boolean;
  required?: boolean;
  name?: string;
  className?: string;
  /** The accessible name of the trigger when there is no visible `label` (a compact bar). */
  "aria-label"?: string;
}

/**
 * Single-choice dropdown select (§6.13) backed by Base UI Select + Field.
 */
export function Select({
  options,
  value,
  defaultValue,
  onValueChange,
  label,
  labelAdornment,
  placeholder = "Select an option",
  helper,
  error,
  disabled = false,
  block = false,
  alignItemWithTrigger = true,
  required = false,
  name,
  className,
  "aria-label": ariaLabel,
}: SelectProps) {
  const hasError = Boolean(error);
  const items = options.map((opt) => ({ value: opt.value, label: opt.label }));

  return (
    <CSPProvider disableStyleElements>
      <BaseField.Root invalid={hasError} disabled={disabled} className={cn("flex flex-col gap-xs", block ? "w-full" : "w-fit", className)}>
        <BaseSelect.Root
          items={items}
          value={value}
          defaultValue={defaultValue}
          disabled={disabled}
          required={required}
          name={name}
          onValueChange={(next) => onValueChange?.(next)}
        >
          {label ? (
            <BaseSelect.Label className="text-label text-fg select-none">
              {label}
              {required ? <span className="ml-xxs text-status-danger">*</span> : null}
              {labelAdornment}
            </BaseSelect.Label>
          ) : null}

          <BaseSelect.Trigger
            aria-label={ariaLabel}
            className={cn(
              "kit-focus-ring group inline-flex h-[var(--control-md)] items-center justify-between gap-md rounded-md bg-fill-soft px-lg text-body text-fg",
              "transition-colors duration-[var(--duration-snappy)] ease-[var(--ease-snappy)] cursor-pointer select-none",
              "hover:bg-fill-soft-hover data-[popup-open]:bg-canvas-bg data-[popup-open]:ring-[var(--hairline)] data-[popup-open]:ring-border",
              hasError && "ring-[var(--hairline-medium)] ring-status-danger",
              "data-[disabled]:cursor-not-allowed data-[disabled]:opacity-[var(--opacity-disabled)]",
              block ? "w-full" : "min-w-[var(--menu-min-w)]",
            )}
          >
            <BaseSelect.Value placeholder={placeholder} className="truncate text-left data-[placeholder]:text-placeholder" />
            <BaseSelect.Icon className="inline-flex shrink-0 text-icon-muted transition-transform duration-[var(--duration-snappy)] group-data-[popup-open]:rotate-180">
              <ChevronDown className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
            </BaseSelect.Icon>
          </BaseSelect.Trigger>

          <BaseSelect.Portal>
            <BaseSelect.Positioner sideOffset={6} align="start" alignItemWithTrigger={alignItemWithTrigger} className="z-popup outline-none">
              <BaseSelect.Popup
                className={cn(
                  "min-w-[max(var(--anchor-width),var(--menu-min-w))] rounded-md border border-border-subtle bg-surface-raised p-xs shadow-float outline-none",
                  "origin-[var(--transform-origin)] transition-opacity duration-[var(--duration-snappy)] data-[starting-style]:opacity-0 data-[ending-style]:opacity-0",
                )}
              >
                <BaseSelect.List className="flex flex-col gap-xxs outline-none">
                  {options.map((opt) => (
                    <BaseSelect.Item
                      key={opt.value}
                      value={opt.value}
                      disabled={opt.disabled}
                      className={cn(
                        "flex min-h-[var(--row-height)] cursor-pointer items-center justify-between gap-md rounded-sm px-md text-body text-fg outline-none select-none",
                        "data-[highlighted]:bg-hover-wash data-[selected]:bg-selected-wash",
                        "data-[disabled]:cursor-not-allowed data-[disabled]:opacity-[var(--opacity-disabled)]",
                      )}
                    >
                      <span className="flex min-w-0 items-center gap-md">
                        {opt.icon ? <span className="inline-flex shrink-0 items-center text-icon-muted">{opt.icon}</span> : null}
                        {opt.detail ? (
                          <span className="flex min-w-0 flex-col py-xs">
                            <BaseSelect.ItemText className="truncate">{opt.label}</BaseSelect.ItemText>
                            <span className="truncate text-small text-fg-muted">{opt.detail}</span>
                          </span>
                        ) : (
                          <BaseSelect.ItemText className="truncate">{opt.label}</BaseSelect.ItemText>
                        )}
                      </span>
                      <BaseSelect.ItemIndicator className="inline-flex shrink-0 items-center text-fg">
                        <Check className="size-[var(--icon-sm)]" strokeWidth={1.75} aria-hidden />
                      </BaseSelect.ItemIndicator>
                    </BaseSelect.Item>
                  ))}
                </BaseSelect.List>
              </BaseSelect.Popup>
            </BaseSelect.Positioner>
          </BaseSelect.Portal>
        </BaseSelect.Root>

        {hasError ? (
          <BaseField.Error match className="text-small text-status-danger">
            {error}
          </BaseField.Error>
        ) : helper ? (
          <BaseField.Description className="text-small text-fg-muted">{helper}</BaseField.Description>
        ) : null}
      </BaseField.Root>
    </CSPProvider>
  );
}
