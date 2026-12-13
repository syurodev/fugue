import { Field as BaseField } from "@base-ui/react/field";
import type { ReactNode } from "react";
import { cn } from "./cn";
import { Combobox, ComboboxContent, ComboboxEmpty, ComboboxInput, ComboboxItem, ComboboxList } from "./combobox";

export interface ComboboxOption {
  /** What goes into the field when the suggestion is chosen: the exact text. */
  readonly value: string;
  /** What the list shows: text a server sent should arrive here with its hidden characters already made visible. */
  readonly label: string;
}

export interface ComboboxFieldProps {
  /** The names offered. The field also takes text that is not in the list: the list suggests, it does not restrict. */
  options: readonly ComboboxOption[];
  /** The text in the field. */
  value: string;
  onValueChange: (value: string) => void;
  /** Called as the list opens or closes; a caller that reads the suggestions from a server reads them on the first open. */
  onOpenChange?: (open: boolean) => void;
  label?: string;
  /** Shown after the label (the agent prefill marker of a field an agent filled). */
  labelAdornment?: ReactNode;
  placeholder?: string;
  helper?: string;
  error?: string;
  disabled?: boolean;
  /** Shown in the list when nothing matches. */
  emptyText?: string;
  className?: string;
}

/**
 * The suggestions for what is typed: they narrow as the user types, and a field that holds a whole suggestion shows all of
 * them, so the other choices stay reachable.
 */
export function suggestionsFor(options: readonly ComboboxOption[], value: string): readonly ComboboxOption[] {
  const needle = value.trim().toLowerCase();
  if (needle === "" || options.some((o) => o.value.toLowerCase() === needle)) return options;
  return options.filter((o) => o.value.toLowerCase().includes(needle) || o.label.toLowerCase().includes(needle));
}

/**
 * A labelled text field with suggestions, built from the shadcn base-nova `combobox` parts (kit/combobox.tsx). It is controlled by
 * its text: choosing a suggestion and typing both call `onValueChange`.
 */
export function ComboboxField({
  options,
  value,
  onValueChange,
  onOpenChange,
  label,
  labelAdornment,
  placeholder,
  helper,
  error,
  disabled = false,
  emptyText = "No suggestions",
  className,
}: ComboboxFieldProps) {
  const hasError = Boolean(error);
  const shown = suggestionsFor(options, value);
  return (
    <BaseField.Root invalid={hasError} disabled={disabled} className={cn("flex w-full flex-col gap-xs", className)}>
      {label ? (
        <BaseField.Label className="text-label text-fg select-none">
          {label}
          {labelAdornment}
        </BaseField.Label>
      ) : null}
      <Combobox
        items={shown as ComboboxOption[]}
        filter={null}
        inputValue={value}
        onInputValueChange={(next) => onValueChange(next)}
        value={options.find((o) => o.value === value) ?? null}
        onValueChange={(next) => {
          if (next) onValueChange(next.value);
        }}
        itemToStringValue={(o) => o.value}
        itemToStringLabel={(o) => o.value}
        onOpenChange={(open) => onOpenChange?.(open)}
        openOnInputClick
        disabled={disabled}
      >
        <ComboboxInput
          placeholder={placeholder}
          aria-invalid={hasError || undefined}
          className="h-[var(--control-md)] w-full rounded-md border-0 bg-fill-soft [&_input]:text-body"
        />
        <ComboboxContent className="border border-border-subtle bg-surface-raised">
          <ComboboxEmpty>{emptyText}</ComboboxEmpty>
          <ComboboxList>
            {(item: ComboboxOption) => (
              <ComboboxItem key={item.value} value={item}>
                <span className="truncate">{item.label}</span>
              </ComboboxItem>
            )}
          </ComboboxList>
        </ComboboxContent>
      </Combobox>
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
