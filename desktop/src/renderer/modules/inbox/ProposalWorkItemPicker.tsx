import { Link2, Pencil, Plus } from "lucide-react";
import { useMemo, useState } from "react";
import { Button, Command, CommandInput, CommandItem, CommandList, Popover } from "../../../kit";
import { parseWorkItemInput, useWorkItemWrite, type WorkItemSummaryVM, workItemFailureText } from "../../data";
import { WorkItemStatusGlyph } from "./ProposalWorkItemChip";

export interface ProposalWorkItemPickerProps {
  readonly workspaceId: string;
  readonly items: readonly WorkItemSummaryVM[];
  readonly excludeKeys: ReadonlySet<string>;
  readonly label: string;
  readonly triggerAriaLabel?: string;
  readonly mode?: "add" | "change";
  readonly disabled?: boolean;
  readonly testId?: string;
  readonly onSelectKey: (key: string) => void;
}

type PickerEntry =
  | { readonly kind: "item"; readonly id: string; readonly item: WorkItemSummaryVM }
  | { readonly kind: "link-reference"; readonly id: "link-reference"; readonly key: string }
  | { readonly kind: "create-local"; readonly id: "create-local"; readonly title: string };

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
  mode = "add",
  disabled = false,
  testId,
  onSelectKey,
}: ProposalWorkItemPickerProps) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [failure, setFailure] = useState<string | undefined>();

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

  const close = () => {
    setOpen(false);
    setQuery("");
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
    if (createLocal.isPending) return;
    setFailure(undefined);
    try {
      const created = await createLocal.write({ title: entry.title });
      onSelectKey(created.key);
      close();
    } catch (error) {
      setFailure(workItemFailureText(error as never) ?? "Could not create the local work item.");
    }
  };

  const TriggerIcon = mode === "change" ? Pencil : Plus;

  const trigger = (
    <Button
      size="xs"
      variant="ghost"
      aria-label={triggerAriaLabel}
      data-testid={testId}
      icon={<TriggerIcon className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
      disabled={disabled}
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
      <div data-part="proposal-work-item-dropdown" className="flex min-w-0 flex-col">
        <Command shouldFilter={false} className="rounded-none bg-transparent p-0">
          <CommandInput
            autoFocus
            aria-label="Search work items or paste a Jira key or URL"
            placeholder="Search, or paste a Jira key or URL"
            value={query}
            onValueChange={(next) => {
              setQuery(next);
              setFailure(undefined);
            }}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing) event.stopPropagation();
            }}
          />
          {failure ? (
            <p role="alert" className="px-lg py-xs text-small text-status-danger">
              {failure}
            </p>
          ) : null}
          <CommandList aria-label="Work items" className="max-h-64 px-xs pb-xs pt-xs">
            {entries.length === 0 ? (
              <div className="px-md py-sm text-small text-fg-muted">
                {query.trim() === "" ? "No work items yet. Paste a Jira key or URL." : "No matching work items."}
              </div>
            ) : (
              entries.map((entry) => {
                if (entry.kind === "item") {
                  return (
                    <CommandItem
                      key={entry.id}
                      value={entry.id}
                      data-testid="proposal-work-item-option"
                      data-item-key={entry.item.key}
                      onSelect={() => void activate(entry)}
                      className="min-h-[var(--control-md)] cursor-pointer gap-sm rounded-md px-md py-xs"
                    >
                      <WorkItemStatusGlyph category={entry.item.statusCategory} />
                      <span className="shrink-0 font-mono text-code-small text-fg">{entry.item.key}</span>
                      <span className="min-w-0 flex-1 truncate text-body text-fg-muted">{entry.item.title}</span>
                    </CommandItem>
                  );
                }
                const actionText = entry.kind === "link-reference" ? `Link ${entry.key}` : `Create local work item “${entry.title}”`;
                const isDisabled = entry.kind === "create-local" && createLocal.isPending;
                return (
                  <CommandItem
                    key={entry.id}
                    value={entry.id}
                    disabled={isDisabled}
                    data-testid="proposal-work-item-action"
                    onSelect={() => void activate(entry)}
                    className="min-h-[var(--control-md)] cursor-pointer gap-sm rounded-md px-md py-xs text-body text-fg"
                  >
                    <Link2 className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
                    <span className="min-w-0 truncate">{actionText}</span>
                  </CommandItem>
                );
              })
            )}
          </CommandList>
        </Command>
      </div>
    </Popover>
  );
}
