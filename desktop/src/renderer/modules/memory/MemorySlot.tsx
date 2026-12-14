// The workspace Memory slot (workspace-memory §10): entries on the left, the
// selected entry on the right, laid out like a settings-style two pane view.
// Narrow slots show one pane at a time. This file owns the view state and the
// header actions; the panes and dialogs are in their own files.

import { Brain, Download, Plus, Upload } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Banner, Button, cn, IconButton, SlotContainer, Tooltip } from "../../../kit";
import {
  countEntries,
  countsText,
  DEFAULT_MEMORY_FILTERS,
  filterEntries,
  type MemoryEntryVM,
  MemoryFailure,
  type MemoryFilters,
  type MemoryImportPreviewVM,
  type MemoryImportResultVM,
  memoryFailureText,
  orderBySearch,
  useMemoryCall,
  useMemoryEntries,
  useMemorySearch,
} from "../../data";
import { type SlotProps, useSlotChrome } from "../../slot";
import { ImportDialog, type ImportSource } from "./ImportDialog";
import { InvalidateDialog } from "./InvalidateDialog";
import { MemoryDetail } from "./MemoryDetail";
import { MemoryEditForm } from "./MemoryEditForm";
import { MemoryHistory } from "./MemoryHistory";
import { MemoryList } from "./MemoryList";
import { exportFileName, memoryFileDialogs } from "./memoryFiles";

type Mode = "view" | "edit" | "new" | "history";

interface Notice {
  readonly kind: "info" | "danger";
  readonly text: string;
}

const SEARCH_DEBOUNCE_MS = 250;
const ICON = "size-[var(--icon-sm)] text-icon-muted";

function useDebounced(value: string, ms: number): string {
  const [held, setHeld] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setHeld(value), ms);
    return () => clearTimeout(timer);
  }, [value, ms]);
  return held;
}

const failureText = (error: unknown): string => memoryFailureText(error instanceof MemoryFailure ? error : new MemoryFailure("failed"));

/** One view per workspace: opening another workspace's memory in the same slot starts clean. */
export function MemorySlot({ pane }: SlotProps) {
  return <MemoryView key={pane.workspaceId ?? ""} pane={pane} />;
}

function MemoryView({ pane }: SlotProps) {
  const chrome = useSlotChrome();
  const workspaceId = pane.workspaceId ?? "";
  const entries = useMemoryEntries(workspaceId);
  const [query, setQuery] = useState("");
  const [filters, setFilters] = useState<MemoryFilters>(DEFAULT_MEMORY_FILTERS);
  const search = useMemorySearch(workspaceId, useDebounced(query, SEARCH_DEBOUNCE_MS), filters);
  const [selectedId, setSelectedId] = useState<string | undefined>(undefined);
  const [mode, setMode] = useState<Mode>("view");
  // Narrow slots: true while the detail pane is the one showing.
  const [detailOpen, setDetailOpen] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [invalidating, setInvalidating] = useState(false);
  const [importing, setImporting] = useState<{ readonly source: ImportSource; readonly preview: MemoryImportPreviewVM } | null>(null);
  const dialogs = useMemo(memoryFileDialogs, []);

  const all = entries.data ?? [];
  const searching = search.data !== undefined;
  const visible = useMemo(() => filterEntries(search.data ? orderBySearch(all, search.data.hits) : all, filters), [all, search.data, filters]);
  const selected: MemoryEntryVM | undefined = visible.find((e) => e.id === selectedId) ?? (mode === "new" ? undefined : visible[0]);

  const verify = useMemoryCall((a, entry: MemoryEntryVM) => a.verify(workspaceId, entry));
  const exportCall = useMemoryCall<void, Uint8Array>((a) => a.exportMarkdown(workspaceId));
  const previewCall = useMemoryCall((a, content: Uint8Array) => a.previewImport(workspaceId, content));

  const choose = (id: string) => {
    setSelectedId(id);
    setMode("view");
    setActionError(null);
    setDetailOpen(true);
  };

  const startNew = () => {
    setMode("new");
    setActionError(null);
    setDetailOpen(true);
  };

  const saved = (entry: MemoryEntryVM) => {
    setSelectedId(entry.id);
    setMode("view");
  };

  const doVerify = async (entry: MemoryEntryVM) => {
    setActionError(null);
    try {
      await verify.write(entry);
    } catch (e) {
      setActionError(failureText(e));
    }
  };

  const doExport = async () => {
    if (!dialogs) return;
    try {
      const saved = await dialogs.save(await exportCall.write(), exportFileName(pane.subtitle ?? ""));
      if (saved !== null) setNotice({ kind: "info", text: `Exported memory to ${saved}.` });
    } catch (e) {
      // A refusal from the host has its own text; a failed disk write has none worth showing.
      setNotice({ kind: "danger", text: e instanceof MemoryFailure ? memoryFailureText(e) : "The file could not be saved." });
    }
  };

  const doImport = async () => {
    if (!dialogs) return;
    try {
      const file = await dialogs.open();
      if (file === null) return;
      setImporting({ source: file, preview: await previewCall.write(file.content) });
    } catch (e) {
      setNotice({ kind: "danger", text: e instanceof MemoryFailure ? memoryFailureText(e) : "The file could not be read." });
    }
  };

  const imported = (result: MemoryImportResultVM) => {
    setImporting(null);
    setNotice({ kind: "info", text: `Imported: ${result.added} added, ${result.updated} updated, ${result.skipped} skipped.` });
  };

  const headerExtras = (
    <div className="flex shrink-0 items-center gap-xs">
      <span className="hidden whitespace-nowrap text-caption text-fg-subtle @sm:inline" data-testid="memory-counts">
        {entries.data ? countsText(countEntries(all)) : ""}
      </span>
      {/* Below the header's `@sm` container width the counts and the label drop out, so the title keeps its room at the 280 px minimum (FUG-334). */}
      <Tooltip content="New entry" side="bottom">
        <Button
          size="xs"
          variant="ghost"
          aria-label="New entry"
          className="@max-sm:gap-0 @max-sm:px-sm"
          icon={<Plus className={ICON} strokeWidth={1.5} aria-hidden />}
          onClick={startNew}
          disabled={entries.data === undefined}
        >
          <span className="hidden @sm:inline">New entry</span>
        </Button>
      </Tooltip>
      {dialogs ? (
        <>
          <Tooltip content="Export memory" side="bottom">
            <IconButton
              size="xs"
              variant="ghost"
              label="Export memory"
              busy={exportCall.isPending}
              icon={<Download className={ICON} strokeWidth={1.5} aria-hidden />}
              onClick={() => void doExport()}
            />
          </Tooltip>
          <Tooltip content="Import memory" side="bottom">
            <IconButton
              size="xs"
              variant="ghost"
              label="Import memory"
              busy={previewCall.isPending}
              icon={<Upload className={ICON} strokeWidth={1.5} aria-hidden />}
              onClick={() => void doImport()}
            />
          </Tooltip>
        </>
      ) : null}
    </div>
  );

  const noEntries = entries.data !== undefined && entries.data.length === 0 && mode !== "new";

  const detail = (() => {
    if (mode === "new") return <MemoryEditForm key="new" workspaceId={workspaceId} entry={null} onSaved={saved} onCancel={() => setMode("view")} />;
    if (!selected) {
      return <p className="m-0 flex flex-1 items-center justify-center p-xl text-small text-fg-muted">Select an entry to read it.</p>;
    }
    if (mode === "edit")
      return <MemoryEditForm key={selected.id} workspaceId={workspaceId} entry={selected} onSaved={saved} onCancel={() => setMode("view")} />;
    if (mode === "history")
      return <MemoryHistory key={selected.id} workspaceId={workspaceId} entry={selected} onClose={() => setMode("view")} onRestored={() => setMode("view")} />;
    return (
      <MemoryDetail
        entry={selected}
        busy={verify.isPending}
        error={actionError}
        onEdit={() => setMode("edit")}
        onVerify={() => void doVerify(selected)}
        onInvalidate={() => setInvalidating(true)}
        onHistory={() => setMode("history")}
        onBack={() => setDetailOpen(false)}
        onDismissError={() => setActionError(null)}
      />
    );
  })();

  return (
    <>
      <SlotContainer
        chrome={chrome}
        headerExtras={headerExtras}
        layout="flush"
        scroll="virtual"
        loading={entries.isLoading}
        error={entries.error ? memoryFailureText(entries.error) : null}
        onRetry={entries.refetch}
        empty={noEntries}
        emptyProps={{
          testId: "memory-empty",
          icon: <Brain className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
          title: "No memory yet",
          description:
            "Add the first entry to keep a fact, a decision or a how-to for this workspace. Agents also write here during sessions; what they add shows as Unverified until you check it.",
          action: (
            <>
              <Button size="sm" variant="primary" icon={<Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />} onClick={startNew}>
                New entry
              </Button>
              {dialogs ? (
                <Button
                  size="sm"
                  variant="bordered"
                  icon={<Upload className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                  onClick={() => void doImport()}
                >
                  Import
                </Button>
              ) : null}
            </>
          ),
        }}
        banner={notice ? <Banner kind={notice.kind} message={notice.text} dismissible onDismiss={() => setNotice(null)} /> : undefined}
      >
        <div className="@container flex min-h-0 flex-1" data-testid="memory-slot" data-mode={mode}>
          <MemoryList
            entries={visible}
            selectedId={selected?.id}
            onSelect={choose}
            query={query}
            onQuery={setQuery}
            filters={filters}
            onFilters={setFilters}
            searching={searching}
            searchApproximate={search.data?.approximate ?? false}
            searchBusy={search.isLoading}
            className={cn("w-full border-border-subtle @[640px]:w-[280px] @[640px]:shrink-0 @[640px]:border-e", detailOpen ? "hidden @[640px]:flex" : "flex")}
          />
          <div className={cn("min-w-0 flex-1 flex-col", detailOpen ? "flex" : "hidden @[640px]:flex")}>{detail}</div>
        </div>
      </SlotContainer>
      {invalidating && selected ? (
        <InvalidateDialog workspaceId={workspaceId} entry={selected} onClose={() => setInvalidating(false)} onInvalidated={() => setInvalidating(false)} />
      ) : null}
      {importing ? (
        <ImportDialog
          workspaceId={workspaceId}
          source={importing.source}
          preview={importing.preview}
          onPreview={(preview) => setImporting({ source: importing.source, preview })}
          onClose={() => setImporting(null)}
          onApplied={imported}
        />
      ) : null}
    </>
  );
}
