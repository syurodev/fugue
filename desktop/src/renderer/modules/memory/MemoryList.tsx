// The left pane: search, filters, entries grouped by kind and a footer note.
// While a search is on, the host's ranking decides the order and the kind
// groups give way to one list (the order is the point of a search).

import { Badge, cn, ScrollArea, TextField } from "../../../kit";
import { type MemoryFilters as Filters, groupEntries, type MemoryEntryVM, rowTitle } from "../../data";
import { MemoryFilters } from "./MemoryFilters";
import { MemoryTags } from "./MemoryTags";

export interface MemoryListProps {
  readonly entries: readonly MemoryEntryVM[];
  readonly selectedId: string | undefined;
  readonly onSelect: (id: string) => void;
  readonly query: string;
  readonly onQuery: (query: string) => void;
  readonly filters: Filters;
  readonly onFilters: (next: Filters) => void;
  /** A search is on and the entries are in the host's ranking. */
  readonly searching: boolean;
  readonly searchApproximate: boolean;
  readonly searchBusy: boolean;
  readonly className?: string;
}

function Row({ entry, selected, onSelect }: { readonly entry: MemoryEntryVM; readonly selected: boolean; readonly onSelect: () => void }) {
  const tagged = !entry.verified || entry.freshness === "stale" || entry.validity !== "valid";
  return (
    <button
      type="button"
      data-part="memory-row"
      data-entry-id={entry.id}
      aria-current={selected ? "true" : undefined}
      onClick={onSelect}
      className={cn(
        "kit-focus-ring flex w-full min-w-0 cursor-pointer flex-col gap-xxs rounded-md px-lg py-sm text-left transition-colors duration-[var(--duration-snappy)]",
        selected ? "bg-selected-wash" : "hover:bg-hover-wash active:bg-pressed-wash",
      )}
    >
      <span className="truncate text-body text-fg">{rowTitle(entry)}</span>
      {tagged ? <MemoryTags entry={entry} /> : null}
    </button>
  );
}

function Caption({ children }: { readonly children: string }) {
  return <h4 className="m-0 px-lg pt-md pb-xs text-caption font-medium text-fg-subtle">{children}</h4>;
}

export function MemoryList({
  entries,
  selectedId,
  onSelect,
  query,
  onQuery,
  filters,
  onFilters,
  searching,
  searchApproximate,
  searchBusy,
  className,
}: MemoryListProps) {
  return (
    <section aria-label="Memory entries" data-part="memory-list" className={cn("flex min-h-0 min-w-0 flex-col", className)}>
      <div className="flex items-center gap-xs px-md pt-md pb-sm">
        <div className="min-w-0 flex-1">
          <TextField
            variant="search"
            ariaLabel="Search memory"
            placeholder="Search memory…"
            value={query}
            onValueChange={onQuery}
            onClear={() => onQuery("")}
          />
        </div>
        <MemoryFilters filters={filters} onChange={onFilters} />
      </div>
      {searching && searchApproximate ? (
        <div className="px-lg pb-xs">
          <Badge variant="status" status="info" className="px-1.5 py-0 text-caption">
            Approximate matches
          </Badge>
        </div>
      ) : null}
      <ScrollArea className="min-h-0 flex-1" viewportClassName="px-sm pb-sm">
        {entries.length === 0 ? (
          <p className="m-0 px-lg py-xl text-center text-small text-fg-muted" data-testid="memory-list-empty">
            {searchBusy ? "Searching…" : searching ? "No entries match this search." : "No entries match these filters."}
          </p>
        ) : searching ? (
          <div className="flex flex-col gap-xxs pt-xs">
            {entries.map((e) => (
              <Row key={e.id} entry={e} selected={e.id === selectedId} onSelect={() => onSelect(e.id)} />
            ))}
          </div>
        ) : (
          groupEntries(entries).map((group) => (
            <section key={group.kind} aria-label={group.title} data-part="memory-group" data-kind={group.kind} className="flex flex-col gap-xxs">
              <Caption>{group.title}</Caption>
              {group.entries.map((e) => (
                <Row key={e.id} entry={e} selected={e.id === selectedId} onSelect={() => onSelect(e.id)} />
              ))}
            </section>
          ))
        )}
      </ScrollArea>
      <p className="m-0 border-t border-border-subtle px-lg py-md text-caption text-fg-subtle" data-testid="memory-footer-note">
        Agents also write here. Check entries marked Unverified before you rely on them.
      </p>
    </section>
  );
}
