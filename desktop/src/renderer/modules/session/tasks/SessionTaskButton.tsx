// C1 (task-hub §8.2): the one button on the session header and the Popover it
// opens: a search field that also takes a Jira key or URL, the linked items by
// last_at, a Suggested section and an Open Tasks footer. ↑↓ select, Enter opens
// the detail in the companion slot, Backspace dismisses the selected link.

import { Link2, ListTodo, X } from "lucide-react";
import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { Button, cn, IconButton, Popover, Separator, TextField, Tooltip } from "../../../../kit";
import { useWorkItemWrite, workItemFailureText } from "../../../data";
import { useSlotActions } from "../../../slot";
import { StatusGlyph } from "./StatusGlyph";
import { flattenSections, moveEntry, type SessionTaskRow, selectionAfterRemoval, type TaskEntry, taskButtonLabel, taskSections } from "./taskLinksModel";
import { useSessionTasks } from "./useSessionTasks";

export interface SessionTaskButtonProps {
  readonly sessionId: string;
  readonly workspaceId: string;
}

export function SessionTaskButton({ sessionId, workspaceId }: SessionTaskButtonProps) {
  const actions = useSlotActions();
  const tasks = useSessionTasks(sessionId, workspaceId);
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  // Rows dismissed a moment ago stay out of the list until the host's answer arrives.
  const [hidden, setHidden] = useState<ReadonlySet<string>>(new Set());
  const [failure, setFailure] = useState<string | undefined>();
  const panelRef = useRef<HTMLDivElement | null>(null);

  const link = useWorkItemWrite((a, args: { reference: { itemId: string } | { key: string } | { url: string } }) =>
    a.link({ workspaceId, ...args.reference, targetKind: "session", targetRef: sessionId }),
  );
  const dismiss = useWorkItemWrite((a, args: { itemId: string }) => a.dismissLink(args.itemId, "session", sessionId));
  const createLocal = useWorkItemWrite((a, args: { title: string }) => a.createLocal(workspaceId, args.title));

  const visible = {
    linked: tasks.linked.filter((row) => !hidden.has(row.itemId)),
    suggested: tasks.suggested.filter((row) => !hidden.has(row.itemId)),
  };
  const sections = taskSections(visible, query, workspaceId !== "");
  const entries = flattenSections(sections);
  const label = taskButtonLabel(visible.linked);
  const selected = entries.find((entry) => entry.id === selectedId);

  // The search field keeps focus; the highlighted option is announced through aria-activedescendant.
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

  const openDetail = (row: SessionTaskRow) => {
    actions.openInNewSlot({ kind: "workitems", title: row.key, subtitle: row.title || undefined, itemId: row.itemId });
    close();
  };

  const run = async (work: () => Promise<unknown>) => {
    setFailure(undefined);
    try {
      await work();
      return true;
    } catch (error) {
      setFailure(workItemFailureText(error as never) ?? "The work item call failed.");
      return false;
    }
  };

  const linkRow = async (row: SessionTaskRow) => {
    if (await run(() => link.write({ reference: { itemId: row.itemId } }))) {
      setHidden((current) => withoutId(current, row.itemId));
    }
  };

  const dismissRow = async (row: SessionTaskRow, all: readonly TaskEntry[]) => {
    const next = selectionAfterRemoval(all, `${row.state}:${row.itemId}`);
    setHidden((current) => new Set(current).add(row.itemId));
    setSelectedId(next);
    if (!(await run(() => dismiss.write({ itemId: row.itemId })))) setHidden((current) => withoutId(current, row.itemId));
  };

  const activate = async (entry: TaskEntry) => {
    if (entry.kind === "item") return openDetail(entry.row);
    if (entry.kind === "link-reference") {
      const reference = entry.reference.kind === "url" ? { url: entry.reference.url } : { key: entry.reference.key };
      if (await run(() => link.write({ reference }))) setQuery("");
      return;
    }
    const created = await run(async () => {
      const item = await createLocal.write({ title: entry.title });
      await link.write({ reference: { itemId: item.itemId } });
    });
    if (created) setQuery("");
  };

  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.nativeEvent.isComposing) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      setSelectedId(moveEntry(entries, selectedId, event.key === "ArrowDown" ? 1 : -1));
    } else if (event.key === "Enter" && selected) {
      event.preventDefault();
      void activate(selected);
    } else if (event.key === "Backspace" && query === "" && selected?.kind === "item") {
      event.preventDefault();
      void dismissRow(selected.row, entries);
    }
  };

  const busy = link.isPending || dismiss.isPending || createLocal.isPending;
  const name = label ? `Tasks: ${label.key}${label.more > 0 ? `, ${label.more} more` : ""}` : "Link task";
  // Below the slot header's `@sm` container width the button keeps only its icon: the key and the count move to the
  // accessible name and the tooltip, so the title keeps its room (FUG-334). The header is the `@container` (FUG-330).
  const trigger = (
    <span className="inline-flex shrink-0">
      <Tooltip content={name} side="bottom">
        <Button
          type="button"
          variant="ghost"
          size="xs"
          data-testid="task-button"
          aria-label={name}
          className="@max-sm:gap-0 @max-sm:px-sm"
          icon={<ListTodo className="size-3.5 text-icon-muted" strokeWidth={1.5} aria-hidden />}
        >
          <span data-part="task-button-label" className="hidden @sm:inline">
            {label ? (
              <>
                <span className="font-mono text-code-small">{label.key}</span>
                {label.more > 0 ? <span className="kit-tabular ml-xs text-fg-muted">+{label.more}</span> : null}
              </>
            ) : (
              "Link task"
            )}
          </span>
        </Button>
      </Tooltip>
    </span>
  );

  return (
    <Popover
      open={open}
      onOpenChange={(next) => (next ? setOpen(true) : close())}
      trigger={trigger}
      align="end"
      className="w-[min(26rem,calc(100vw-var(--space-xl)))] p-0"
    >
      {/* biome-ignore lint/a11y/noStaticElementInteractions: the key handler belongs to the search field inside; it sees the field's events as they bubble */}
      <div ref={panelRef} data-part="task-dropdown" className="flex min-w-0 flex-col" onKeyDown={onKeyDown}>
        <div className="p-sm">
          <TextField
            variant="search"
            ariaLabel="Search tasks or link a Jira key or URL"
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
        <div role="listbox" aria-label="Linked tasks" className="flex max-h-80 flex-col overflow-y-auto px-sm pb-sm">
          <Section
            title="Linked"
            entries={sections.linked}
            selectedId={selectedId}
            empty={query === "" ? "No task linked to this session yet." : "No linked task matches."}
            {...handlers()}
          />
          {sections.suggested.length > 0 ? <Section title="Suggested" entries={sections.suggested} selectedId={selectedId} {...handlers()} /> : null}
          {sections.actions.length > 0 ? (
            <div className="flex flex-col gap-xxs pt-sm">
              {sections.actions.map((entry) => (
                <ActionOption
                  key={entry.id}
                  entry={entry}
                  selected={entry.id === selectedId}
                  busy={busy}
                  onActivate={() => void activate(entry)}
                  onHover={() => setSelectedId(entry.id)}
                />
              ))}
            </div>
          ) : null}
        </div>
        <Separator />
        <div className="flex items-center justify-between gap-sm p-sm">
          <Button
            type="button"
            variant="ghost"
            size="xs"
            data-testid="open-tasks"
            onClick={() => {
              actions.openInNewSlot({ kind: "workitems", title: "Tasks" });
              close();
            }}
          >
            Open Tasks
          </Button>
          <span className="text-caption text-fg-subtle">↑↓ select · Enter open · ⌫ dismiss</span>
        </div>
      </div>
    </Popover>
  );

  function handlers() {
    return {
      onHover: (id: string) => setSelectedId(id),
      onOpen: openDetail,
      onLink: (row: SessionTaskRow) => void linkRow(row),
      onDismiss: (row: SessionTaskRow) => void dismissRow(row, entries),
    };
  }
}

const withoutId = (set: ReadonlySet<string>, id: string): ReadonlySet<string> => {
  const next = new Set(set);
  next.delete(id);
  return next;
};

const optionDomId = (entryId: string): string => `task-option-${entryId.replace(/[^A-Za-z0-9_-]/g, "_")}`;

interface SectionProps {
  readonly title: string;
  readonly entries: readonly TaskEntry[];
  readonly selectedId: string | null;
  readonly empty?: string;
  readonly onHover: (id: string) => void;
  readonly onOpen: (row: SessionTaskRow) => void;
  readonly onLink: (row: SessionTaskRow) => void;
  readonly onDismiss: (row: SessionTaskRow) => void;
}

function Section({ title, entries, selectedId, empty, onHover, onOpen, onLink, onDismiss }: SectionProps) {
  return (
    // biome-ignore lint/a11y/useSemanticElements: a listbox group; a fieldset would add a form control's chrome
    <div role="group" aria-label={title} data-testid={`task-section-${title.toLowerCase()}`} className="flex flex-col gap-xxs">
      <div className="px-md pt-sm pb-xxs text-caption text-fg-subtle">{title}</div>
      {entries.length === 0 && empty ? <div className="px-md py-sm text-small text-fg-muted">{empty}</div> : null}
      {entries.map((entry) =>
        entry.kind === "item" ? (
          <ItemOption
            key={entry.id}
            id={entry.id}
            row={entry.row}
            selected={entry.id === selectedId}
            onHover={() => onHover(entry.id)}
            onOpen={() => onOpen(entry.row)}
            onLink={() => onLink(entry.row)}
            onDismiss={() => onDismiss(entry.row)}
          />
        ) : null,
      )}
    </div>
  );
}

function ItemOption({
  id,
  row,
  selected,
  onHover,
  onOpen,
  onLink,
  onDismiss,
}: {
  readonly id: string;
  readonly row: SessionTaskRow;
  readonly selected: boolean;
  readonly onHover: () => void;
  readonly onOpen: () => void;
  readonly onLink: () => void;
  readonly onDismiss: () => void;
}) {
  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: keyboard selection and Enter run on the search field that owns focus (aria-activedescendant)
    <div
      id={optionDomId(id)}
      role="option"
      tabIndex={-1}
      aria-selected={selected}
      data-testid="task-option"
      data-item-key={row.key}
      data-state={row.state}
      onMouseEnter={onHover}
      onClick={onOpen}
      className={cn(
        "group flex min-h-[var(--control-md)] cursor-pointer items-center gap-sm rounded-md px-md py-xs",
        selected ? "bg-fill-soft" : "hover:bg-hover-wash",
      )}
    >
      <StatusGlyph category={row.statusCategory} />
      <span className="shrink-0 font-mono text-code-small text-fg">{row.key}</span>
      <span className="min-w-0 flex-1 truncate text-body text-fg-muted">{row.title}</span>
      {row.state === "suggested" ? (
        <Button
          type="button"
          variant="ghost"
          size="xs"
          tabIndex={-1}
          icon={<Link2 className="size-3.5" strokeWidth={1.5} aria-hidden />}
          onClick={(event) => {
            event.stopPropagation();
            onLink();
          }}
        >
          Link
        </Button>
      ) : null}
      <IconButton
        type="button"
        variant="ghost"
        size="xs"
        tabIndex={-1}
        label={`Dismiss ${row.key}`}
        icon={<X className="size-3.5 text-icon-muted" strokeWidth={1.5} aria-hidden />}
        onClick={(event) => {
          event.stopPropagation();
          onDismiss();
        }}
      />
    </div>
  );
}

function ActionOption({
  entry,
  selected,
  busy,
  onActivate,
  onHover,
}: {
  readonly entry: TaskEntry;
  readonly selected: boolean;
  readonly busy: boolean;
  readonly onActivate: () => void;
  readonly onHover: () => void;
}) {
  const text =
    entry.kind === "link-reference" ? `Link ${entry.reference.key} to this session` : entry.kind === "create-local" ? `Create local task “${entry.title}”` : "";
  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: keyboard selection and Enter run on the search field that owns focus (aria-activedescendant)
    <div
      id={optionDomId(entry.id)}
      role="option"
      tabIndex={-1}
      aria-selected={selected}
      aria-disabled={busy || undefined}
      data-testid="task-action"
      onMouseEnter={onHover}
      onClick={busy ? undefined : onActivate}
      className={cn(
        "flex min-h-[var(--control-md)] cursor-pointer items-center gap-sm rounded-md px-md py-xs text-body text-fg",
        selected ? "bg-fill-soft" : "hover:bg-hover-wash",
      )}
    >
      <Link2 className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
      <span className="min-w-0 truncate">{text}</span>
    </div>
  );
}
