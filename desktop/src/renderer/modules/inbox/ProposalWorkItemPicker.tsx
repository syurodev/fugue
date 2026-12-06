import { Link2, Plus } from "lucide-react";
import { type KeyboardEvent, useEffect, useMemo, useRef, useState } from "react";
import { Button, cn, Popover, TextField } from "../../../kit";
import { parseWorkItemInput, useWorkItemWrite, type WorkItemSummaryVM, workItemFailureText } from "../../data";
import { WorkItemStatusGlyph } from "./ProposalWorkItemChip";

export interface ProposalWorkItemPickerProps {
  readonly workspaceId: string;
  readonly items: readonly WorkItemSummaryVM[];
  readonly excludeKeys: ReadonlySet<string>;
  readonly label: string;
  readonly triggerAriaLabel?: string;
  readonly disabled?: boolean;
  readonly testId?: string;
  readonly onSelectKey: (key: string) => void;
}

type PickerEntry =
  | { readonly kind: "item"; readonly id: string; readonly item: WorkItemSummaryVM }
  | { readonly kind: "link-reference"; readonly id: "link-reference"; readonly key: string }
  | { readonly kind: "create-local"; readonly id: "create-local"; readonly title: string };

const optionDomId = (id: string): string => `proposal-wi-option-${id.replace(/[^A-Za-z0-9_-]/g, "_")}`;

/**
 * C1-style search dropdown for attaching a Jira key, Jira browse URL, or
 * workspace work item to a team proposal or one of its tasks (TH-12).
 */
export function ProposalWorkItemPicker({
  workspaceId,
  items,
  excludeKeys,
  label,
  triggerAriaLabel,
  disabled = false,
  testId,
  onSelectKey,
}: ProposalWorkItemPickerProps) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | undefined>();
  const panelRef = useRef<HTMLDivElement | null>(null);

  const createLocal = useWorkItemWrite((a, args: { title: string }) => a.createLocal(workspaceId, args.title));

  const entries = useMemo<readonly PickerEntry[]>(() => {
    const needle = query.trim().toLowerCase();
    const matched = items
      .filter((item) => item.archivedAtMs === null && !excludeKeys.has(item.key))
      .filter((item) => needle === "" || item.key.toLowerCase().includes(needle) || item.title.toLowerCase().includes(needle))
      .slice(0, 30)
      .map((item): PickerEntry => ({ kind: "item", id: `item:${item.itemId}`, item }));

    const ref = parseWorkItemInput(query);
    if (ref && !excludeKeys.has(ref.key) && !matched.some((e) => e.kind === "item" && e.item.key === ref.key)) {
      return [...matched, { kind: "link-reference", id: "link-reference", key: ref.key }];
    }
    if (!ref && query.trim() !== "" && workspaceId !== "" && matched.length === 0) {
      return [{ kind: "create-local", id: "create-local", title: query.trim() }];
    }
    return matched;
  }, [excludeKeys, items, query, workspaceId]);

  const selected = entries.find((e) => e.id === selectedId);

  useEffect(() => {
    const input = panelRef.current?.querySelector("input");
    if (!input) return;
    if (selectedId === null) input.removeAttribute("aria-activedescendant");
    else input.setAttribute("aria-activedescendant", optionDomId(selectedId));
  });

  const close = () => {
    setOpen(false);
    setQuery("");
    setSelectedId(null);
    setFailure(undefined);
  };

  const activate = async (entry: PickerEntry) => {
    if (entry.kind === "item") {
      onSelectKey(entry.item.key);
      close();
      return;
    }
    if (entry.kind === "link-reference") {
      onSelectKey(entry.key);
      close();
      return;
    }
    setFailure(undefined);
    try {
      const created = await createLocal.write({ title: entry.title });
      onSelectKey(created.key);
      close();
    } catch (error) {
      setFailure(workItemFailureText(error as never) ?? "Could not create the local work item.");
    }
  };

  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.nativeEvent.isComposing || entries.length === 0) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const idx = entries.findIndex((e) => e.id === selectedId);
      const delta = event.key === "ArrowDown" ? 1 : -1;
      const next = idx < 0 ? (delta > 0 ? entries[0] : entries[entries.length - 1]) : entries[Math.min(entries.length - 1, Math.max(0, idx + delta))];
      setSelectedId(next?.id ?? null);
    } else if (event.key === "Enter" && selected) {
      event.preventDefault();
      void activate(selected);
    }
  };

  const trigger = (
    <Button
      type="button"
      size="xs"
      variant="ghost"
      disabled={disabled}
      data-testid={testId}
      aria-label={triggerAriaLabel ?? label}
      icon={<Plus className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
    >
      {label}
    </Button>
  );

  return (
    <Popover
      open={open}
      onOpenChange={(next) => (next ? setOpen(true) : close())}
      trigger={trigger}
      align="start"
      className="w-[min(24rem,calc(100vw-var(--space-xl)))] p-0"
    >
      {/* biome-ignore lint/a11y/noStaticElementInteractions: keyboard navigation is driven from the search input inside */}
      <div ref={panelRef} data-part="proposal-work-item-dropdown" className="flex min-w-0 flex-col" onKeyDown={onKeyDown}>
        <div className="p-sm">
          <TextField
            variant="search"
            ariaLabel="Search work items or paste a Jira key or URL"
            placeholder="Search, or paste a Jira key or URL"
            value={query}
            onValueChange={(next) => {
              setQuery(next);
              setSelectedId(null);
              setFailure(undefined);
            }}
          />
        </div>
        {failure ? (
          <p role="alert" className="px-lg pb-sm text-small text-status-danger">
            {failure}
          </p>
        ) : null}
        <div role="listbox" aria-label="Work items" className="flex max-h-64 flex-col overflow-y-auto px-sm pb-sm">
          {entries.length === 0 ? (
            <div className="px-md py-sm text-small text-fg-muted">
              {query.trim() === "" ? "No matching work items. Paste a Jira key or URL." : "No matching work items."}
            </div>
          ) : (
            entries.map((entry) => {
              const isSelected = entry.id === selectedId;
              if (entry.kind === "item") {
                return (
                  // biome-ignore lint/a11y/useKeyWithClickEvents: keyboard selection runs on the search input (aria-activedescendant)
                  <div
                    key={entry.id}
                    id={optionDomId(entry.id)}
                    role="option"
                    tabIndex={-1}
                    aria-selected={isSelected}
                    data-testid="proposal-work-item-option"
                    data-item-key={entry.item.key}
                    onMouseEnter={() => setSelectedId(entry.id)}
                    onClick={() => void activate(entry)}
                    className={cn(
                      "flex min-h-[var(--control-md)] cursor-pointer items-center gap-sm rounded-md px-md py-xs",
                      isSelected ? "bg-fill-soft" : "hover:bg-hover-wash",
                    )}
                  >
                    <WorkItemStatusGlyph category={entry.item.statusCategory} />
                    <span className="shrink-0 font-mono text-code-small text-fg">{entry.item.key}</span>
                    <span className="min-w-0 flex-1 truncate text-body text-fg-muted">{entry.item.title}</span>
                  </div>
                );
              }
              const actionText = entry.kind === "link-reference" ? `Link ${entry.key}` : `Create local task “${entry.title}”`;
              return (
                // biome-ignore lint/a11y/useKeyWithClickEvents: keyboard selection runs on the search input (aria-activedescendant)
                <div
                  key={entry.id}
                  id={optionDomId(entry.id)}
                  role="option"
                  tabIndex={-1}
                  aria-selected={isSelected}
                  aria-disabled={createLocal.isPending || undefined}
                  data-testid="proposal-work-item-action"
                  onMouseEnter={() => setSelectedId(entry.id)}
                  onClick={createLocal.isPending ? undefined : () => void activate(entry)}
                  className={cn(
                    "flex min-h-[var(--control-md)] cursor-pointer items-center gap-sm rounded-md px-md py-xs text-body text-fg",
                    isSelected ? "bg-fill-soft" : "hover:bg-hover-wash",
                  )}
                >
                  <Link2 className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
                  <span className="min-w-0 truncate">{actionText}</span>
                </div>
              );
            })
          )}
        </div>
      </div>
    </Popover>
  );
}
