import { FileDiff } from "lucide-react";
import { Badge, Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceIcon, TraceLine, TraceTitle } from "../../../../../kit";
import type { TranscriptItemVM } from "../../../../data";
import { FileBadge } from "../../../../markdown";
import { useOpenState } from "../../viewStore";
import { parseFileChange, summarizeTurnDiff } from "../turnDiffModel";
import { DiffStat } from "./ToolRow";

/**
 * The files a turn changed (git-guard §3.2, desktop-app §5.4): one quiet line with the file count, opening to the
 * sealed file list. The diff text itself is never stored, so the list names paths and line counts, never diff lines.
 */
export function TurnDiffRow({ item }: { readonly item: TranscriptItemVM }) {
  const diff = summarizeTurnDiff(item);
  const [open, setOpen] = useOpenState(`turn-diff:${item.id}`, false);

  const line = (
    <TraceLine>
      <TraceIcon>
        <FileDiff strokeWidth={1.5} />
      </TraceIcon>
      <TraceTitle className="truncate text-body">{diff.label}</TraceTitle>
      {diff.partial ? (
        <Badge variant="status" status="warning">
          partial
        </Badge>
      ) : null}
      {diff.overlapped ? <Badge variant="neutral">overlapped</Badge> : null}
    </TraceLine>
  );

  return (
    <div data-part="turn-diff-row" className="flex min-h-[var(--row-height)] min-w-0 flex-col justify-center">
      <Trace>
        {diff.files.length === 0 ? (
          line
        ) : (
          <TraceCollapsible open={open} onOpenChange={setOpen} className="min-w-0">
            <TraceCollapsibleTrigger>{line}</TraceCollapsibleTrigger>
            <TraceCollapsibleContent>
              <div className="flex min-w-0 flex-col gap-xxs py-xs">
                {diff.files.map((file) => {
                  const change = parseFileChange(file.header);
                  return (
                    <div key={file.header} data-part="turn-diff-file" className="flex min-w-0 items-center justify-between gap-sm">
                      {change ? (
                        <span className="flex min-w-0 items-center gap-xs">
                          <span className="shrink-0 text-small text-fg-muted">{change.kind}</span>
                          <FileBadge path={change.path} struck={change.kind === "deleted"} />
                        </span>
                      ) : (
                        <span className="truncate font-mono text-code-small text-fg">{file.header}</span>
                      )}
                      <DiffStat added={file.added} removed={file.removed} />
                    </div>
                  );
                })}
                {diff.partial ? <span className="text-caption text-fg-subtle">The list is shorter than the count: the snapshot left files out.</span> : null}
              </div>
            </TraceCollapsibleContent>
          </TraceCollapsible>
        )}
      </Trace>
    </div>
  );
}
