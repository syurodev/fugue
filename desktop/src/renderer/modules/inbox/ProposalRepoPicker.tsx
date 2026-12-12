import { ChevronDown } from "lucide-react";
import { useState } from "react";
import { Command, CommandEmpty, CommandInput, CommandItem, CommandList, Popover } from "../../../kit";

export interface ProposalRepoPickerProps {
  /** The visible label and the accessible name of the trigger. */
  readonly label: string;
  /** The repository names the host listed; names only, drawn as text. */
  readonly repos: readonly string[];
  /** The chosen repository; "" shows the placeholder. */
  readonly value: string;
  readonly disabled?: boolean;
  readonly onSelect: (repo: string) => void;
}

/**
 * A searchable repository picker (FUG-220). A root can hold hundreds of
 * repositories, so a plain select is not usable: the list opens in a popover
 * with a filter, and choosing a name closes it. Names are untrusted text.
 */
export function ProposalRepoPicker({ label, repos, value, disabled = false, onSelect }: ProposalRepoPickerProps) {
  const [open, setOpen] = useState(false);
  const trigger = (
    <button
      type="button"
      role="combobox"
      aria-label={label}
      aria-haspopup="listbox"
      aria-expanded={open}
      disabled={disabled || repos.length === 0}
      className="kit-focus-ring inline-flex h-[var(--control-md)] min-w-[var(--menu-min-w)] cursor-pointer select-none items-center justify-between gap-md rounded-md bg-fill-soft px-lg text-body text-fg transition-colors duration-[var(--duration-snappy)] ease-[var(--ease-snappy)] hover:bg-fill-soft-hover disabled:cursor-not-allowed disabled:opacity-[var(--opacity-disabled)]"
    >
      <span className={`truncate text-left ${value === "" ? "text-placeholder" : ""}`}>{value === "" ? "Choose a repository" : value}</span>
      <ChevronDown className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
    </button>
  );
  return (
    <div data-part="proposal-repo-picker" className="flex flex-col gap-xs">
      <span className="text-label text-fg select-none">{label}</span>
      <Popover open={open} onOpenChange={setOpen} trigger={trigger} align="start" className="w-[min(22rem,calc(100vw-var(--space-xl)))] p-0">
        <Command className="rounded-none bg-transparent p-0">
          <CommandInput
            autoFocus
            aria-label={`Search ${label.toLowerCase()}`}
            placeholder={`Search ${repos.length} repositories`}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing) event.stopPropagation();
            }}
          />
          <CommandList aria-label="Repositories" className="max-h-64 px-xs pb-xs pt-xs">
            <CommandEmpty className="px-md py-sm text-left text-small text-fg-muted">No matching repository.</CommandEmpty>
            {repos.map((name) => (
              <CommandItem
                key={name}
                value={name}
                data-checked={name === value}
                onSelect={() => {
                  onSelect(name);
                  setOpen(false);
                }}
                className="min-h-[var(--control-md)] cursor-pointer gap-sm rounded-md px-md py-xs text-body text-fg"
              >
                <span className="min-w-0 flex-1 truncate">{name}</span>
              </CommandItem>
            ))}
          </CommandList>
        </Command>
      </Popover>
    </div>
  );
}
