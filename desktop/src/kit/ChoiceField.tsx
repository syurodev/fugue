// A labelled single choice among a few (the shadcn base-nova `toggle-group`, kit/toggle-group.tsx): connection type, sign-in, scope.
// The label is the fieldset's legend, so each group has a name for assistive technology, and the chosen item is told apart by a fill and a border.

import type { ReactNode } from "react";
import { ToggleGroup, ToggleGroupItem } from "./toggle-group";

export interface ChoiceOption<T extends string> {
  readonly value: T;
  readonly label: string;
  readonly disabled?: boolean;
}

export function ChoiceField<T extends string>({
  label,
  labelAdornment,
  value,
  options,
  onChange,
  disabled = false,
}: {
  readonly label: string;
  /** Shown after the label (the agent prefill marker of a field an agent filled). */
  readonly labelAdornment?: ReactNode;
  readonly value: T;
  readonly options: readonly ChoiceOption<T>[];
  readonly onChange: (next: T) => void;
  readonly disabled?: boolean;
}) {
  return (
    <fieldset className="m-0 flex min-w-0 flex-col gap-xs border-0 p-0" data-part="db-choice" data-label={label}>
      <legend className="p-0 pb-xs text-label text-fg">
        {label}
        {labelAdornment}
      </legend>
      <ToggleGroup
        value={[value]}
        // A single choice cannot be switched off: pressing the chosen item again keeps it.
        onValueChange={(next) => {
          const chosen = next[0];
          if (chosen !== undefined) onChange(chosen as T);
        }}
        variant="outline"
        disabled={disabled}
        aria-label={label}
      >
        {options.map((o) => (
          <ToggleGroupItem
            key={o.value}
            value={o.value}
            disabled={o.disabled}
            className="data-[pressed]:border-action data-[pressed]:bg-action data-[pressed]:text-action-fg data-[pressed]:hover:bg-action-hover data-[pressed]:hover:text-action-fg"
          >
            {o.label}
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
    </fieldset>
  );
}
