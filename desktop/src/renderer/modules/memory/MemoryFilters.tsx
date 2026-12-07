import { SlidersHorizontal } from "lucide-react";
import { Button, IconButton, Popover, Select, Tooltip } from "../../../kit";
import { DEFAULT_MEMORY_FILTERS, type MemoryFilters as Filters, hasActiveFilters, MEMORY_KIND_NAME, MEMORY_KIND_ORDER } from "../../data";

const option = <T extends string>(value: T, label: string) => ({ value, label });

const KIND_OPTIONS = [option("all", "All kinds"), ...MEMORY_KIND_ORDER.map((k) => option<string>(k, MEMORY_KIND_NAME[k]))];
const VERIFIED_OPTIONS = [option("all", "Any"), option("verified", "Verified"), option("unverified", "Unverified")];
const AUTHOR_OPTIONS = [option("all", "Anyone"), option("user", "You"), option("agent", "Agents")];
const FRESHNESS_OPTIONS = [option("all", "Any"), option("fresh", "Fresh"), option("stale", "May be outdated"), option("unknown", "No anchors")];
const VALIDITY_OPTIONS = [option("valid", "Valid only"), option("all", "All"), option("invalid", "Invalid"), option("superseded", "Superseded")];

export interface MemoryFiltersProps {
  readonly filters: Filters;
  readonly onChange: (next: Filters) => void;
}

/** The kind, verified, author, freshness and validity filters, in a popover so the list keeps its width. */
export function MemoryFilters({ filters, onChange }: MemoryFiltersProps) {
  const active = hasActiveFilters(filters);
  const set = <K extends keyof Filters>(key: K, value: string | null) => value !== null && onChange({ ...filters, [key]: value });
  return (
    <Popover
      align="end"
      title="Filter entries"
      className="w-[260px]"
      trigger={
        <span className="relative inline-flex">
          <Tooltip content="Filters" side="bottom">
            <IconButton
              size="sm"
              variant="ghost"
              label={active ? "Filters (active)" : "Filters"}
              toggled={active}
              icon={<SlidersHorizontal className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
            />
          </Tooltip>
        </span>
      }
    >
      <div className="flex flex-col gap-md" data-testid="memory-filters">
        <Select block label="Kind" options={KIND_OPTIONS} value={filters.kind} onValueChange={(v) => set("kind", v)} />
        <Select block label="Verified" options={VERIFIED_OPTIONS} value={filters.verified} onValueChange={(v) => set("verified", v)} />
        <Select block label="Author" options={AUTHOR_OPTIONS} value={filters.author} onValueChange={(v) => set("author", v)} />
        <Select block label="Freshness" options={FRESHNESS_OPTIONS} value={filters.freshness} onValueChange={(v) => set("freshness", v)} />
        <Select block label="Validity" options={VALIDITY_OPTIONS} value={filters.validity} onValueChange={(v) => set("validity", v)} />
        <Button size="sm" variant="ghost" disabled={!active} onClick={() => onChange(DEFAULT_MEMORY_FILTERS)}>
          Reset filters
        </Button>
      </div>
    </Popover>
  );
}
