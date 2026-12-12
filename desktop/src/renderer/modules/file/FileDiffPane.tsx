// The pieces of File | Diff around the editor (FUG-266, file editor §4.4): the bar that says which baseline the diff is against and
// offers Accept all and Reject all, the read-only diff of a file that cannot be edited, and the plain diff a change too large to
// diff falls back to. The diff itself is drawn by the code editor, in the buffer's own editor, so a decision is a buffer edit.

import { Check, RotateCcw } from "lucide-react";
import { useState } from "react";
import type { DiffLine } from "../../../kit";
import { Banner, Button, CodeEditor, DiffBlock, EmptyState, ScrollArea, ShadcnTabs, ShadcnTabsList, ShadcnTabsTrigger } from "../../../kit";
import { baselineLabel, DIFF_TIMEOUT_MS } from "./fileDiffModel";
import type { DiffBase } from "./fileEditController";

export type DiffLayout = "unified" | "split";

/** A baseline that can be compared with (a turn snapshot or the last version the tab saw). */
export type UsableBase = Extract<DiffBase, { text: string }>;

export function isUsable(base: DiffBase): base is UsableBase {
  return base.kind === "turn" || base.kind === "seen";
}

/** What the editor is given to draw the diff. */
export function editorDiff(base: UsableBase, layout: DiffLayout, reviewable: boolean) {
  return { baseline: base.text, layout, reviewable, revision: base.revision, timeoutMs: DIFF_TIMEOUT_MS } as const;
}

export function DiffBar({
  base,
  hunks,
  layout,
  onLayout,
  reviewable,
  turnRunning,
  onAcceptAll,
  onRejectAll,
}: {
  readonly base: UsableBase;
  readonly hunks: number;
  readonly layout: DiffLayout;
  readonly onLayout: (layout: DiffLayout) => void;
  readonly reviewable: boolean;
  /** The session's turn is still running, so the baseline is the one of the turn before (FUG-272). */
  readonly turnRunning: boolean;
  readonly onAcceptAll: () => void;
  readonly onRejectAll: () => void;
}) {
  const label = baselineLabel(base, turnRunning);
  return (
    <div
      data-part="diff-bar"
      data-source={base.kind}
      data-turn-running={turnRunning || undefined}
      className="flex shrink-0 flex-wrap items-center gap-md border-b border-border-subtle px-lg py-xs"
    >
      <span data-part="baseline-label" title={label.long} className="flex min-w-0 flex-1 items-center gap-xs text-caption text-fg-muted">
        {turnRunning ? (
          <span data-part="running-dot" aria-hidden className="size-1.5 shrink-0 animate-pulse rounded-full bg-status-info motion-reduce:animate-none" />
        ) : null}
        <span className="min-w-0 truncate">{label.short}</span>
      </span>
      <span data-part="hunk-count" className="kit-tabular shrink-0 text-caption text-fg-muted">
        {hunks === 0 ? "No changes" : `${hunks} ${hunks === 1 ? "change" : "changes"}`}
      </span>
      {reviewable ? (
        <>
          <Button
            size="xs"
            variant="secondary"
            disabled={hunks === 0}
            icon={<Check className="size-3.5" strokeWidth={1.5} aria-hidden />}
            title="Keep every change"
            onClick={onAcceptAll}
          >
            Accept all
          </Button>
          <Button
            size="xs"
            variant="secondary"
            disabled={hunks === 0}
            icon={<RotateCcw className="size-3.5" strokeWidth={1.5} aria-hidden />}
            title="Put the old text back everywhere. Undo with Ctrl+Z or Cmd+Z."
            onClick={onRejectAll}
          >
            Reject all
          </Button>
        </>
      ) : null}
      <ShadcnTabs value={layout} onValueChange={(v) => onLayout(v === "split" ? "split" : "unified")} className="gap-0">
        <ShadcnTabsList aria-label="Diff layout" className="h-7">
          <ShadcnTabsTrigger value="unified" className="px-md text-caption">
            Unified
          </ShadcnTabsTrigger>
          <ShadcnTabsTrigger value="split" className="px-md text-caption">
            Side by side
          </ShadcnTabsTrigger>
        </ShadcnTabsList>
      </ShadcnTabs>
    </div>
  );
}

/** The diff of a file that cannot be edited (outside the workspace, a read-only folder): the same view, no decisions. */
export function ReadOnlyDiff({
  text,
  base,
  fileName,
  turnRunning,
}: {
  readonly text: string;
  readonly base: UsableBase;
  readonly fileName: string;
  readonly turnRunning: boolean;
}) {
  const [layout, setLayout] = useState<DiffLayout>("unified");
  const [hunks, setHunks] = useState(0);
  return (
    <div data-part="file-diff" data-mode="read-only" className="flex min-h-0 min-w-0 flex-1 flex-col">
      <DiffBar
        base={base}
        hunks={hunks}
        layout={layout}
        onLayout={setLayout}
        reviewable={false}
        turnRunning={turnRunning}
        onAcceptAll={() => undefined}
        onRejectAll={() => undefined}
      />
      <CodeEditor aria-label={`Diff of ${fileName}`} text={text} fileName={fileName} readOnly diff={editorDiff(base, layout, false)} onHunksChange={setHunks} />
    </div>
  );
}

/**
 * The plain diff, read-only, for a change the editor's diff is not built for, or a file with nothing to compare with. `why`
 * says why it is not the editor's diff, when that is news; the lines are the diff of the agent's edit when the tab was opened from one.
 */
export function PlainDiff({ why, filePath, lines }: { readonly why?: string; readonly filePath: string; readonly lines: readonly DiffLine[] }) {
  return (
    <div data-part="file-diff" data-mode="plain" className="flex min-h-0 min-w-0 flex-1 flex-col">
      {why ? <Banner kind="info" message={why} className="shrink-0 rounded-none" /> : null}
      {lines.length > 0 ? (
        <ScrollArea orientation="both" className="min-h-0 min-w-0 flex-1">
          <div className="p-md">
            <DiffBlock filePath={filePath} lines={lines} />
          </div>
        </ScrollArea>
      ) : (
        <EmptyState title="No diff to show" description="The file is too large to compare, and this tab was not opened from an edit." />
      )}
    </div>
  );
}
