// The right pane in view mode: title, meta lines, the toolbar and the body in
// a rounded inset scroll area, like the reference dialog. "Invalidate" is this
// pane's Delete: Fugue never deletes an entry (WM-07).

import { ArrowLeft, History, Pencil, ShieldCheck, Trash2 } from "lucide-react";
import { Badge, Banner, Button, ScrollArea } from "../../../kit";
import { formatLocalTime, MEMORY_KIND_NAME, type MemoryEntryVM, provenanceText, rowTitle } from "../../data";
import { MarkdownView } from "../../markdown";
import { MemoryTags } from "./MemoryTags";

export interface MemoryDetailProps {
  readonly entry: MemoryEntryVM;
  readonly busy: boolean;
  readonly error: string | null;
  readonly onEdit: () => void;
  readonly onVerify: () => void;
  readonly onInvalidate: () => void;
  readonly onHistory: () => void;
  /** Narrow slots show one pane at a time; this returns to the list. */
  readonly onBack: () => void;
  readonly onDismissError: () => void;
}

const ICON = "size-[var(--icon-sm)]";

const FRESHNESS_BADGE = {
  fresh: { label: "Fresh", status: "success" },
  stale: { label: "Changed", status: "warning" },
  unknown: { label: "Not checked", status: undefined },
} as const;

function Anchors({ entry }: { readonly entry: MemoryEntryVM }) {
  if (entry.anchors.length === 0) return null;
  return (
    <section aria-label="Anchors" className="flex flex-col gap-xs" data-testid="memory-anchors">
      <h4 className="m-0 text-caption font-medium text-fg-subtle">Anchors</h4>
      <ul className="m-0 flex list-none flex-col gap-xs p-0">
        {entry.anchors.map((a) => {
          const badge = FRESHNESS_BADGE[a.freshness];
          return (
            <li key={`${a.rootName}/${a.relPath}`} className="flex min-w-0 items-center gap-md">
              <span className="min-w-0 truncate font-mono text-code-small text-fg">
                {a.rootName}/{a.relPath}
              </span>
              {badge.status ? (
                <Badge variant="status" status={badge.status} className="shrink-0 px-1.5 py-0 text-caption">
                  {badge.label}
                </Badge>
              ) : (
                <Badge className="shrink-0 px-1.5 py-0 text-caption">{badge.label}</Badge>
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}

export function MemoryDetail({ entry, busy, error, onEdit, onVerify, onInvalidate, onHistory, onBack, onDismissError }: MemoryDetailProps) {
  const live = entry.validity === "valid";
  const meta = [MEMORY_KIND_NAME[entry.kind].toLowerCase(), entry.author, `r${entry.revision}`].join(" · ");
  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col" data-part="memory-detail" data-entry-id={entry.id}>
      <div className="flex flex-col gap-xs px-xl pt-lg pb-md">
        <Button
          size="xs"
          variant="ghost"
          className="-ms-sm mb-xs @[640px]:hidden"
          icon={<ArrowLeft className={ICON} strokeWidth={1.5} aria-hidden />}
          onClick={onBack}
        >
          All entries
        </Button>
        <div className="flex min-w-0 items-center gap-md">
          <h3 className="m-0 min-w-0 truncate text-heading font-semibold text-fg" data-testid="memory-detail-title">
            {rowTitle(entry)}
          </h3>
          <MemoryTags entry={entry} className="shrink-0" />
        </div>
        <p className="m-0 truncate font-mono text-code-small text-fg-muted" title={`Entry ${entry.id}`} data-testid="memory-detail-meta">
          {meta}
        </p>
        <p className="m-0 text-small text-fg-muted" data-testid="memory-detail-provenance">
          {provenanceText(entry.author, entry.provenance)} · Updated {formatLocalTime(entry.updatedAtMs)}
        </p>
        <div role="toolbar" aria-label="Entry actions" className="flex flex-wrap items-center gap-xs pt-sm">
          {live ? (
            <Button size="sm" variant="bordered" disabled={busy} icon={<Pencil className={ICON} strokeWidth={1.5} aria-hidden />} onClick={onEdit}>
              Edit
            </Button>
          ) : null}
          {live && !entry.verified ? (
            <Button size="sm" variant="bordered" busy={busy} icon={<ShieldCheck className={ICON} strokeWidth={1.5} aria-hidden />} onClick={onVerify}>
              Verify
            </Button>
          ) : null}
          <Button size="sm" variant="bordered" disabled={busy} icon={<History className={ICON} strokeWidth={1.5} aria-hidden />} onClick={onHistory}>
            History
          </Button>
          {live ? (
            <Button
              size="sm"
              variant="bordered"
              className="text-danger-fg"
              disabled={busy}
              icon={<Trash2 className={ICON} strokeWidth={1.5} aria-hidden />}
              onClick={onInvalidate}
            >
              Invalidate
            </Button>
          ) : null}
        </div>
        {error ? <Banner kind="danger" message={error} dismissible onDismiss={onDismissError} className="mt-sm" /> : null}
      </div>
      <div className="mx-xl mb-xl min-h-0 flex-1 rounded-lg border border-border-subtle bg-surface-base" data-part="memory-body">
        <ScrollArea className="h-full">
          <div className="flex flex-col gap-lg p-xl">
            {entry.validity === "invalid" ? <Banner kind="warning" title="Invalidated" message={entry.invalidReason || "No reason was recorded."} /> : null}
            {entry.validity === "superseded" ? (
              <Banner kind="info" title="Superseded" message={entry.supersededBy ? `Replaced by entry ${entry.supersededBy}.` : "Replaced by a newer entry."} />
            ) : null}
            {entry.summary ? <p className="m-0 text-body text-fg-muted">{entry.summary}</p> : null}
            {entry.body ? <MarkdownView text={entry.body} trust="untrusted" /> : <p className="m-0 text-small text-fg-subtle">This entry has no body.</p>}
            {entry.keywords.length > 0 ? (
              <div className="flex flex-wrap items-center gap-xs" data-testid="memory-keywords">
                {entry.keywords.map((k) => (
                  <Badge key={k} code className="px-1.5 py-0">
                    {k}
                  </Badge>
                ))}
              </div>
            ) : null}
            <Anchors entry={entry} />
          </div>
        </ScrollArea>
      </div>
    </div>
  );
}
