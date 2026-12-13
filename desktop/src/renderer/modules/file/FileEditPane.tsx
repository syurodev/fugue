// The editing half of a File tab (FUG-265): the CodeMirror editor, or the side-by-side Compare, under the banners that
// say what happened on disk. The editor mounts only here, so a tab that is only read never loads CodeMirror (FE-13).

import { Copy, X } from "lucide-react";
import { useCallback, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { Banner, Button, CodeCompare, type CodeCompareHandle, CodeEditor, type CodeEditorHandle, type DefinitionAt, type SqlEditorProps } from "../../../kit";
import { copyText } from "../../data";
import { DiffBar, type DiffLayout, editorDiff, type UsableBase } from "./FileDiffPane";
import type { FileTabController } from "./fileEditController";

/** File | Diff on the buffer's own editor: the baseline, the layout, and how the layout is changed. */
export interface EditorDiff {
  readonly base: UsableBase;
  readonly layout: DiffLayout;
  readonly onLayout: (layout: DiffLayout) => void;
  /** The session's turn is still running: the bar says the baseline is the previous turn's. */
  readonly turnRunning: boolean;
}

export function FileEditPane({
  controller,
  fileName,
  onSave,
  onOverwrite,
  onViewChange,
  onGoToDefinition,
  diff,
  sql,
  onHandle,
}: {
  readonly controller: FileTabController;
  readonly fileName: string;
  readonly onSave: () => void;
  readonly onOverwrite: () => void;
  readonly onViewChange: () => void;
  /** F12 or Ctrl or Cmd with a click on a name in the buffer. */
  readonly onGoToDefinition?: (at: DefinitionAt) => void;
  /** Set while the File | Diff switch is on Diff. */
  readonly diff?: EditorDiff | undefined;
  /** What an addon makes of the editor (FUG-293: a SQL dialect, completion and Run). */
  readonly sql?: SqlEditorProps | undefined;
  /** The editor's handle, for an addon that reads the selection and marks the buffer; null when it goes away. */
  readonly onHandle?: ((handle: CodeEditorHandle | null) => void) | undefined;
}) {
  const snap = useSyncExternalStore(controller.subscribe, controller.getSnapshot);
  const buffer = useRef<CodeEditorHandle | null>(null);
  const compare = useRef<CodeCompareHandle | null>(null);
  // Read through a ref: the callback below must stay the same function for the life of the tab.
  const latestOnHandle = useRef(onHandle);
  latestOnHandle.current = onHandle;
  const [copied, setCopied] = useState(false);
  const [hunks, setHunks] = useState(0);
  const mine = useMemo(() => (snap.compare ? (buffer.current?.text() ?? "") : ""), [snap.compare]);
  const preserve = snap.lineEnding === "mixed";
  // One function for the life of the tab: a new one on every render would detach and attach the editor each time.
  const attach = useCallback(
    (handle: CodeEditorHandle | null) => {
      if (!handle) return;
      buffer.current = handle;
      controller.attach(handle);
      latestOnHandle.current?.(handle);
      return () => {
        controller.detach();
        buffer.current = null;
        latestOnHandle.current?.(null);
      };
    },
    [controller],
  );

  return (
    <div data-part="file-editor" data-disk={snap.disk} className="flex min-h-0 min-w-0 flex-1 flex-col">
      {snap.disk === "changed" ? (
        <Banner
          kind="warning"
          title="Changed on disk"
          message={
            snap.keptMine
              ? "You kept your version. Saving will replace what is on disk."
              : "This file was changed outside the editor. Your edits are still here."
          }
          className="shrink-0 rounded-none"
          actions={
            <>
              <Button size="sm" variant="secondary" onClick={() => controller.reload()}>
                Reload
              </Button>
              <Button size="sm" variant="secondary" disabled={snap.compare} onClick={() => controller.openCompare()}>
                Compare
              </Button>
              {snap.keptMine ? (
                <Button size="sm" variant="danger" busy={snap.saving} onClick={onOverwrite}>
                  Overwrite
                </Button>
              ) : (
                <Button size="sm" variant="secondary" onClick={() => controller.keepMine()}>
                  Keep mine
                </Button>
              )}
            </>
          }
        />
      ) : null}
      {snap.disk === "deleted" ? (
        <Banner
          kind="danger"
          title="Deleted on disk"
          message="The file no longer exists. Your text is still here, but it cannot be saved."
          className="shrink-0 rounded-none"
          actions={
            <Button
              size="sm"
              variant="secondary"
              icon={<Copy className="size-3.5" strokeWidth={1.5} aria-hidden />}
              onClick={() => void copyText(buffer.current?.text() ?? "").then(setCopied)}
            >
              {copied ? "Copied" : "Copy text"}
            </Button>
          }
        />
      ) : null}
      {snap.saveError ? (
        <p
          role="status"
          data-part="save-error"
          className="m-0 shrink-0 border-b border-border-subtle bg-tone-danger-bg px-lg py-xs text-caption text-tone-danger-fg"
        >
          {snap.saveError === "too_large"
            ? "Not saved: the text is over the 1 MiB limit."
            : snap.saveError === "read_only"
              ? "Not saved: the host does not allow writing this file."
              : "Not saved: the host did not answer. Try again."}
        </p>
      ) : null}
      {snap.compare ? (
        <div data-part="compare-header" className="flex shrink-0 items-center gap-md border-b border-border-subtle px-lg py-xs">
          <span className="min-w-0 flex-1 truncate text-caption text-fg-muted">On disk. Copy hunks across with the arrows.</span>
          <span className="min-w-0 flex-1 truncate text-caption text-fg-muted">Your changes</span>
          <Button size="xs" variant="primary" onClick={() => controller.applyCompare(compare.current?.mergedText() ?? mine)}>
            Use this result
          </Button>
          <Button size="xs" variant="ghost" icon={<X className="size-3.5" strokeWidth={1.5} aria-hidden />} onClick={() => controller.closeCompare()}>
            Back
          </Button>
        </div>
      ) : null}
      {snap.compare ? <CodeCompare ref={compare} original={snap.diskText} modified={mine} fileName={fileName} preserveCarriageReturns={preserve} /> : null}
      {diff && !snap.compare ? (
        <DiffBar
          base={diff.base}
          hunks={hunks}
          layout={diff.layout}
          onLayout={diff.onLayout}
          reviewable
          turnRunning={diff.turnRunning}
          onAcceptAll={() => buffer.current?.acceptAll()}
          onRejectAll={() => buffer.current?.rejectAll()}
        />
      ) : null}
      <div
        className={snap.compare ? "hidden" : "flex min-h-0 min-w-0 flex-1 flex-col"}
        data-part={diff ? "file-diff" : undefined}
        data-mode={diff ? "review" : undefined}
      >
        <CodeEditor
          ref={attach}
          aria-label={`Editing ${fileName}`}
          text={snap.start.text}
          snapshot={snap.start.snapshot}
          caret={snap.start.caret}
          scrollTop={snap.start.scrollTop}
          fileName={fileName}
          preserveCarriageReturns={preserve}
          onModifiedChange={(modified) => controller.modifiedChanged(modified)}
          onUserEdit={() => controller.userEdited()}
          onSave={onSave}
          onViewChange={onViewChange}
          onGoToDefinition={onGoToDefinition}
          sql={sql}
          diff={diff ? editorDiff(diff.base, diff.layout, true) : undefined}
          onHunksChange={setHunks}
        />
      </div>
    </div>
  );
}
