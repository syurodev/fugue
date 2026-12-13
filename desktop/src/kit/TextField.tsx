import { Field as BaseField } from "@base-ui/react/field";
import { Input as BaseInput } from "@base-ui/react/input";
import { Eye, EyeOff, Search, X } from "lucide-react";
import { type ClipboardEvent, type ComponentPropsWithoutRef, type KeyboardEvent, type ReactNode, type Ref, useState } from "react";
import { cn } from "./cn";
import { IconButton } from "./IconButton";

export interface InputProps extends Omit<ComponentPropsWithoutRef<typeof BaseInput>, "onChange" | "className"> {
  value?: string;
  defaultValue?: string;
  onValueChange?: (value: string) => void;
  onChange?: ComponentPropsWithoutRef<typeof BaseInput>["onChange"];
  className?: string;
}

/**
 * Low-level styled input primitive backed by Base UI Input.
 */
export function Input({ className, onValueChange, onChange, ...props }: InputProps) {
  return (
    <BaseInput
      onChange={(event) => {
        onChange?.(event);
        onValueChange?.(event.target.value);
      }}
      className={cn(
        "kit-focus-ring h-[var(--control-md)] w-full rounded-md bg-fill-soft px-lg text-body text-fg",
        "placeholder:text-placeholder transition-colors duration-[var(--duration-snappy)]",
        "hover:bg-fill-soft-hover focus:bg-canvas-bg focus:outline-[var(--focus-stroke)] focus:outline-focus-border",
        "disabled:cursor-not-allowed disabled:opacity-[var(--opacity-disabled)]",
        className,
      )}
      {...props}
    />
  );
}

export type TextFieldVariant = "text" | "search" | "secret" | "number";

export function shouldBlockSecretClipboard(variant: TextFieldVariant, revealed: boolean): boolean {
  return variant === "secret" && !revealed;
}

export function shouldSubmitTextFieldEnter(key: string, isComposing: boolean, hasOnSubmit: boolean): boolean {
  return key === "Enter" && !isComposing && hasOnSubmit;
}

export function secretInputSecurityProps(variant: TextFieldVariant) {
  if (variant !== "secret") return undefined;
  return {
    autoComplete: "off",
    spellCheck: false,
    autoCorrect: "off",
    autoCapitalize: "off",
  } as const;
}

export interface TextFieldProps {
  label?: string;
  /** Shown after the label, such as a marker that the value came from somewhere else. */
  labelAdornment?: ReactNode;
  placeholder?: string;
  helper?: string;
  error?: string;
  variant?: TextFieldVariant;
  value?: string;
  defaultValue?: string;
  onValueChange?: (value: string) => void;
  onSubmit?: (value: string) => void;
  onClear?: () => void;
  icon?: ReactNode;
  unit?: string;
  min?: number;
  max?: number;
  step?: number;
  noReveal?: boolean;
  disabled?: boolean;
  readOnly?: boolean;
  required?: boolean;
  name?: string;
  id?: string;
  ariaLabel?: string;
  className?: string;
  /** Focus handle on the inner input, as when a shortcut focuses the search field. */
  ref?: Ref<HTMLInputElement>;
}

/**
 * Single-line text field (§6.8) backed by Base UI Field + Input.
 * Supports text, search (clear + Escape), secret (masked with reveal toggle), and number (unit suffix).
 */
export function TextField({
  label,
  labelAdornment,
  placeholder,
  helper,
  error,
  variant = "text",
  value,
  defaultValue,
  onValueChange,
  onSubmit,
  onClear,
  icon,
  unit,
  min,
  max,
  step,
  noReveal = false,
  disabled = false,
  readOnly = false,
  required = false,
  name,
  id,
  ariaLabel,
  className,
  ref,
}: TextFieldProps) {
  const [internalValue, setInternalValue] = useState(defaultValue ?? "");
  const [revealed, setRevealed] = useState(false);

  const isControlled = value !== undefined;
  const currentValue = isControlled ? value : internalValue;
  const hasError = Boolean(error);

  const handleChange = (next: string) => {
    if (!isControlled) setInternalValue(next);
    onValueChange?.(next);
  };

  const handleClear = () => {
    handleChange("");
    onClear?.();
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Escape" && variant === "search" && currentValue) {
      event.preventDefault();
      handleClear();
    } else if (shouldSubmitTextFieldEnter(event.key, event.nativeEvent.isComposing, Boolean(onSubmit))) {
      onSubmit?.(currentValue);
    }
  };

  const handleClipboard = (event: ClipboardEvent<HTMLInputElement>) => {
    if (shouldBlockSecretClipboard(variant, revealed)) {
      event.preventDefault();
    }
  };

  const inputType = variant === "secret" && !revealed ? "password" : variant === "number" ? "number" : variant === "search" ? "search" : "text";
  const secretAttrs = secretInputSecurityProps(variant);

  const leadingIcon = variant === "search" ? <Search className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden /> : icon;

  const showClear = variant === "search" && currentValue.length > 0 && !disabled && !readOnly;
  const showReveal = variant === "secret" && !noReveal && !disabled;

  return (
    <BaseField.Root invalid={hasError} disabled={disabled} className={cn("flex w-full flex-col gap-xs", className)}>
      {label ? (
        <BaseField.Label className="text-label text-fg select-none">
          {label}
          {required ? <span className="ml-xxs text-status-danger">*</span> : null}
          {labelAdornment}
        </BaseField.Label>
      ) : null}

      <div
        className={cn(
          "relative flex min-h-[var(--control-md)] w-full items-center gap-md rounded-md bg-fill-soft px-lg transition-colors",
          "duration-[var(--duration-snappy)] ease-[var(--ease-snappy)]",
          "hover:bg-fill-soft-hover focus-within:bg-canvas-bg",
          "focus-within:outline-[var(--focus-stroke)] focus-within:outline-offset-[var(--focus-offset)] focus-within:outline-focus-border",
          hasError && "ring-[var(--hairline-medium)] ring-status-danger focus-within:outline-status-danger",
          disabled && "cursor-not-allowed opacity-[var(--opacity-disabled)]",
        )}
      >
        {leadingIcon ? <span className="inline-flex shrink-0 items-center text-icon-muted">{leadingIcon}</span> : null}

        <BaseInput
          ref={ref}
          id={id}
          name={name}
          type={inputType}
          value={currentValue}
          placeholder={placeholder}
          disabled={disabled}
          readOnly={readOnly}
          required={required}
          min={min}
          max={max}
          step={step}
          aria-label={ariaLabel}
          aria-invalid={hasError || undefined}
          {...secretAttrs}
          onChange={(event) => handleChange(event.target.value)}
          onKeyDown={handleKeyDown}
          onCopy={handleClipboard}
          onCut={handleClipboard}
          className={cn(
            "min-w-0 flex-1 bg-transparent py-xs text-body text-fg outline-none placeholder:text-placeholder",
            variant === "number" && "kit-tabular",
            variant === "secret" && !revealed && "tracking-wider",
            "disabled:cursor-not-allowed",
          )}
        />

        {variant === "number" && unit ? <span className="shrink-0 text-small text-fg-muted select-none">{unit}</span> : null}

        {showClear ? (
          <IconButton
            size="xs"
            variant="ghost"
            label="Clear search"
            onClick={handleClear}
            icon={<X className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
          />
        ) : null}

        {showReveal ? (
          <IconButton
            size="xs"
            variant="ghost"
            label={revealed ? "Hide secret" : "Reveal secret"}
            onClick={() => setRevealed((prev) => !prev)}
            icon={
              revealed ? (
                <EyeOff className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />
              ) : (
                <Eye className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />
              )
            }
          />
        ) : null}
      </div>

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
