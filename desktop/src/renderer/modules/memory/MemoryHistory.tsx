// The revision list of one entry with the revision's text next to it. Restore
// writes the opened revision as a new one (a user write, so the entry becomes
// verified); the old revisions stay (workspace-memory §2).

import { ArrowLeft, RotateCcw } from "lucide-react";
import { useState } from "react";
import { Badge, Banner, Button, cn, ScrollArea, Spinner } from "../../../kit";
import {
  formatLocalTime,
  type MemoryEntryVM,
  MemoryFailure,
  type MemoryOperationVM,
  type MemoryRevisionVM,
  memoryFailureText,
  provenanceText,
  useMemoryCall,
  useMemoryHistory,
} from "../../data";
import { MarkdownView } from "../../markdown";

const OP_LABEL: Readonly<Record<MemoryOperationVM, string>> = {
  add: "Added",
  update: "Edited",
  invalidate: "Invalidated",
  restore: "Restored",
  verify: "Verified",
};

export interface MemoryHistoryProps {
  readonly workspaceId: string;
  readonly entry: MemoryEntryVM;
  readonly onClose: () => void;
  readonly onRestored: (entry: MemoryEntryVM) => void;
}

function RevisionRow({
  rev,
  current,
  selected,
  onSelect,
}: {
  readonly rev: MemoryRevisionVM;
  readonly current: boolean;
  readonly selected: boolean;
  readonly onSelect: () => void;
}) {
  return (
    <button
      type="button"
      data-part="memory-revision"
      data-revision={rev.revision}
      aria-current={selected ? "true" : undefined}
      onClick={onSelect}
      className={cn(
        "kit-focus-ring flex w-full min-w-0 cursor-pointer items-center gap-md rounded-md px-lg py-sm text-left transition-colors duration-[var(--duration-snappy)]",
        selected ? "bg-selected-wash" : "hover:bg-hover-wash active:bg-pressed-wash",
      )}
    >
      <span className="w-8 shrink-0 font-mono text-code-small text-fg-muted">r{rev.revision}</span>
      <span className="min-w-0 flex-1 truncate text-body text-fg">{OP_LABEL[rev.op]}</span>
      <span className="shrink-0 text-small text-fg-muted">{rev.author === "user" ? "you" : "agent"}</span>
      <span className="shrink-0 font-mono text-code-small text-fg-muted">{formatLocalTime(rev.writtenAtMs)}</span>
      {current ? <Badge className="shrink-0 px-1.5 py-0 text-caption">Current</Badge> : null}
    </button>
  );
}

export function MemoryHistory({ workspaceId, entry, onClose, onRestored }: MemoryHistoryProps) {
  const history = useMemoryHistory(workspaceId, entry.id, true);
  const [picked, setPicked] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const restore = useMemoryCall((a, revision: number) => a.restore(workspaceId, entry, revision));

  const revisions = history.data ?? [];
  const opened = revisions.find((r) => r.revision === picked) ?? revisions[0];

  const doRestore = async (revision: number) => {
    setError(null);
    try {
      onRestored(await restore.write(revision));
    } catch (e) {
      setError(memoryFailureText(e instanceof MemoryFailure ? e : new MemoryFailure("failed")));
    }
  };

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col" data-part="memory-history">
      <div className="flex items-center gap-md px-xl pt-lg pb-md">
        <Button
          size="xs"
          variant="ghost"
          className="-ms-sm"
          icon={<ArrowLeft className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
          onClick={onClose}
        >
          Back
        </Button>
        <h3 className="m-0 text-heading font-semibold text-fg">History</h3>
        <span className="min-w-0 truncate text-small text-fg-muted">{entry.label || entry.summary}</span>
      </div>
      {error ? <Banner kind="danger" message={error} dismissible onDismiss={() => setError(null)} className="mx-xl mb-md" /> : null}
      {history.isLoading ? (
        <div className="flex flex-1 items-center justify-center">
          <Spinner size="md" label="Loading history" />
        </div>
      ) : history.error ? (
        <Banner kind="danger" message={memoryFailureText(history.error)} actionLabel="Retry" onAction={history.refetch} className="mx-xl" />
      ) : (
        <>
          <div className="mx-xl max-h-[34%] shrink-0 rounded-lg border border-border-subtle bg-surface-base" data-testid="memory-revisions">
            <ScrollArea className="max-h-full">
              <div className="flex flex-col gap-xxs p-xs">
                {revisions.map((rev) => (
                  <RevisionRow
                    key={rev.revision}
                    rev={rev}
                    current={rev.revision === entry.revision}
                    selected={rev.revision === opened?.revision}
                    onSelect={() => setPicked(rev.revision)}
                  />
                ))}
              </div>
            </ScrollArea>
          </div>
          {opened ? (
            <div
              className="mx-xl mt-md mb-xl flex min-h-0 flex-1 flex-col rounded-lg border border-border-subtle bg-surface-base"
              data-testid="memory-revision-detail"
            >
              <div className="flex items-center justify-between gap-md border-b border-border-subtle px-lg py-md">
                <div className="flex min-w-0 flex-col">
                  <span className="truncate text-label text-fg">{opened.label}</span>
                  <span className="truncate text-caption text-fg-muted">
                    {opened.author === "user" ? `${OP_LABEL[opened.op]} by you` : provenanceText(opened.author, opened.provenance)}
                  </span>
                </div>
                <Button
                  size="sm"
                  variant="bordered"
                  busy={restore.isPending}
                  disabled={opened.revision === entry.revision}
                  icon={<RotateCcw className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                  onClick={() => void doRestore(opened.revision)}
                >
                  Restore
                </Button>
              </div>
              <ScrollArea className="min-h-0 flex-1">
                <div className="flex flex-col gap-md p-lg">
                  {opened.summary ? <p className="m-0 text-body text-fg-muted">{opened.summary}</p> : null}
                  {opened.body ? (
                    <MarkdownView text={opened.body} trust="untrusted" />
                  ) : (
                    <p className="m-0 text-small text-fg-subtle">This revision has no body.</p>
                  )}
                </div>
              </ScrollArea>
            </div>
          ) : null}
        </>
      )}
    </div>
  );
}
