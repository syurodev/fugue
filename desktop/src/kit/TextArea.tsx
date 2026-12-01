import { Field as BaseField } from "@base-ui/react/field";
import { type KeyboardEvent, useId, useRef } from "react";
import { cn } from "./cn";

export interface TextAreaProps {
  label?: string;
  placeholder?: string;
  helper?: string;
  error?: string;
  value?: string;
  defaultValue?: string;
  onValueChange?: (value: string) => void;
  onSubmit?: (value: string) => void;
  rows?: number;
  maxRows?: number;
  enterSubmits?: boolean;
  borderless?: boolean;
  monospace?: boolean;
  disabled?: boolean;
  readOnly?: boolean;
  required?: boolean;
  name?: string;
  id?: string;
  className?: string;
}

/**
 * Multi-line text area (§6.9) backed by Base UI Field.
 * Supports enterSubmits (Enter submits, Shift+Enter inserts newline), monospace code editing, and borderless composer mode.
 */
export function TextArea({
  label,
  placeholder,
  helper,
  error,
  value,
  defaultValue,
  onValueChange,
  onSubmit,
  rows = 3,
  maxRows = 8,
  enterSubmits = false,
  borderless = false,
  monospace = false,
  disabled = false,
  readOnly = false,
  required = false,
  name,
  id,
  className,
}: TextAreaProps) {
  const autoId = useId();
  const controlId = id ?? autoId;
  const ref = useRef<HTMLTextAreaElement | null>(null);
  const hasError = Boolean(error);

  const handleKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (enterSubmits && event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      onSubmit?.(event.currentTarget.value);
    }
  };

  return (
    <BaseField.Root invalid={hasError} disabled={disabled} className={cn("flex w-full flex-col gap-xs", className)}>
      {label ? (
        <BaseField.Label htmlFor={controlId} className="text-label text-fg select-none">
          {label}
          {required ? <span className="ml-xxs text-status-danger">*</span> : null}
        </BaseField.Label>
      ) : null}

      <textarea
        ref={ref}
        id={controlId}
        name={name}
        rows={rows}
        value={value}
        defaultValue={defaultValue}
        placeholder={placeholder}
        disabled={disabled}
        readOnly={readOnly}
        required={required}
        aria-invalid={hasError || undefined}
        onChange={(event) => onValueChange?.(event.target.value)}
        onKeyDown={handleKeyDown}
        style={{ maxHeight: `calc(${maxRows} * 1.45em + var(--space-lg))` }}
        className={cn(
          "w-full resize-y outline-none transition-colors duration-[var(--duration-snappy)] ease-[var(--ease-snappy)]",
          "placeholder:text-placeholder disabled:cursor-not-allowed disabled:opacity-[var(--opacity-disabled)]",
          monospace ? "font-mono text-code" : "font-sans text-body",
          borderless
            ? "bg-transparent p-0 text-fg focus-visible:outline-none"
            : cn(
                "kit-focus-ring rounded-md bg-fill-soft px-lg py-md text-fg hover:bg-fill-soft-hover focus:bg-canvas-bg",
                hasError && "ring-[var(--hairline-medium)] ring-status-danger",
              ),
        )}
      />

      {hasError ? (
        <BaseField.Error match className="text-small text-status-danger">
          {error}
        </BaseField.Error>
      ) : helper ? (
        <BaseField.Description className="text-small text-fg-muted">{helper}</BaseField.Description>
      ) : null}
    </BaseField.Root>
  );
}
