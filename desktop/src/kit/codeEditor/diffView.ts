// The diff half of the code editor (FUG-266, file editor §4.4): what the agent changed, shown against a baseline inside the
// buffer's own editor, with a decision per hunk. `@codemirror/merge` draws it and finds the hunks; this file makes the
// decisions edits of the buffer:
//
//   Reject  puts the baseline's text back in the hunk: an ordinary transaction on the buffer, so it is undoable and it
//           counts as an edit (the tab turns "modified"); nothing is written to disk.
//   Accept  keeps the hunk and stops showing it: the baseline moves to the buffer's text there. The buffer does not change,
//           but the move is recorded in the undo history (an inverted effect), so Ctrl/Cmd+Z brings the hunk back.
//
// Unified is one editor with the merge extension in a compartment, so toggling File | Diff keeps the undo history. Side by
// side is a `MergeView` whose right-hand editor is the buffer; it starts from the buffer's text.

import { invertedEffects } from "@codemirror/commands";
import { getChunks, getOriginalDoc, type MergeView, originalDocChangeEffect, unifiedMergeView, updateOriginalDoc } from "@codemirror/merge";
import { ChangeSet, type EditorState, type Extension, Facet, type Text } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { minimalChange } from "./textDiff";
import type { CodeDiffProps } from "./types";

/** Which baseline the unified diff in this state was built from: empty when there is none. A new value means a new baseline. */
export const diffKey = Facet.define<string, string>({ combine: (values) => values[0] ?? "" });

/** The merge extension's accept moves the baseline, which the history knows nothing about: make it undoable. */
export const undoableAccept: Extension = invertedEffects.of((tr) => {
  const out = [];
  for (const effect of tr.effects) {
    if (!effect.is(updateOriginalDoc)) continue;
    const before = getOriginalDoc(tr.startState);
    out.push(updateOriginalDoc.of({ doc: before, changes: effect.value.changes.invert(before) }));
  }
  return out;
});

/** How many hunks the unified diff of this state has; 0 when it shows none. */
export function hunkCount(state: EditorState): number {
  return getChunks(state)?.chunks.length ?? 0;
}

/** A hunk button drawn inside the editor, in the theme's tokens (see `theme.ts`). */
function hunkButton(kind: "accept" | "reject", onDown: (event: MouseEvent) => void, compact = false): HTMLElement {
  const button = document.createElement("button");
  button.type = "button";
  button.name = kind;
  button.className = `cm-hunk-button cm-hunk-${kind}`;
  const label = kind === "accept" ? "Accept this change" : "Reject this change";
  // The column between the two texts is narrow, and hunks can be a line apart: symbols there, words above the deleted text.
  button.textContent = compact ? (kind === "accept" ? "\u2713" : "\u2715") : kind === "accept" ? "Accept" : "Reject";
  button.setAttribute("aria-label", label);
  button.title = kind === "accept" ? "Keep this change" : "Put the old text back";
  button.addEventListener("mousedown", onDown);
  // The column of the side-by-side view is outside both editors, so their theme does not reach it: the tokens go inline.
  if (compact) {
    Object.assign(button.style, {
      position: "static",
      width: "auto",
      font: "inherit",
      fontFamily: "var(--font-sans)",
      fontSize: "var(--text-caption)",
      lineHeight: "var(--text-caption--line-height)",
      color: kind === "accept" ? "var(--tone-success-fg)" : "var(--tone-danger-fg)",
      backgroundColor: "var(--surface-base)",
      border: "1px solid var(--line-rest)",
      borderRadius: "var(--radius-sm)",
      padding: "0 var(--space-xs)",
      cursor: "pointer",
    });
  }
  return button;
}

/** The unified diff of the buffer against `diff.baseline`, as an extension to put in a compartment. */
export function unifiedDiff(diff: CodeDiffProps, state: EditorState): Extension {
  return [
    unifiedMergeView({
      original: state.toText(diff.baseline),
      gutter: true,
      highlightChanges: true,
      collapseUnchanged: { margin: 3, minSize: 6 },
      diffConfig: { scanLimit: 500, timeout: diff.timeoutMs },
      mergeControls: diff.reviewable ? (type, action) => hunkButton(type, action) : false,
    }),
    diffKey.of(diff.revision),
  ];
}

/** Accept every hunk of a unified diff: the baseline becomes the buffer. */
export function acceptAllUnified(view: EditorView): void {
  const original = getOriginalDoc(view.state);
  const change = minimalChange(original.toString(), view.state.doc.toString());
  if (!change) return;
  const changes = ChangeSet.of({ from: change.from, to: change.to, insert: change.insert }, original.length);
  view.dispatch({ effects: originalDocChangeEffect(view.state, changes), userEvent: "accept" });
}

/** Reject every hunk of a unified diff: the buffer becomes the baseline, as one undoable edit. */
export function rejectAllUnified(view: EditorView): void {
  const change = minimalChange(view.state.doc.toString(), getOriginalDoc(view.state).toString());
  if (change) view.dispatch({ changes: change, userEvent: "revert" });
}

/** Both sides of a side-by-side diff: replace the whole of `target` with the text of `source`, as the smallest change. */
function replaceWith(target: EditorView, source: Text, userEvent: string): void {
  const change = minimalChange(target.state.doc.toString(), source.toString());
  if (change) target.dispatch({ changes: change, userEvent });
}

export const acceptAllSplit = (merge: MergeView): void => replaceWith(merge.a, merge.b.state.doc, "accept");
export const rejectAllSplit = (merge: MergeView): void => replaceWith(merge.b, merge.a.state.doc, "revert");

/**
 * The controls beside a hunk of a side-by-side diff. Reject is `MergeView`'s own revert (the left text goes into the
 * buffer, undoable); Accept is ours: the left text becomes the buffer's text there.
 */
export function splitControls(merge: () => MergeView | null, onChange: () => void): () => HTMLElement {
  return () => {
    const group = document.createElement("div");
    group.className = "cm-hunk-controls";
    Object.assign(group.style, { position: "absolute", left: "0", right: "0", display: "flex", justifyContent: "center", gap: "var(--space-xxs)" });
    group.append(
      hunkButton(
        "accept",
        (event) => {
          // The revert handler of the merge view listens on the column; this click is ours alone.
          event.stopPropagation();
          event.preventDefault();
          const view = merge();
          const chunk = view?.chunks[Number(group.dataset.chunk)];
          if (!view || !chunk) return;
          const insert = view.b.state.sliceDoc(chunk.fromB, Math.max(chunk.fromB, chunk.toB - 1));
          const tail = chunk.fromB !== chunk.toB && chunk.toA <= view.a.state.doc.length ? view.b.state.lineBreak : "";
          view.a.dispatch({
            changes: { from: chunk.fromA, to: Math.min(view.a.state.doc.length, chunk.toA), insert: insert + tail },
            userEvent: "accept",
          });
          onChange();
        },
        true,
      ),
      hunkButton("reject", () => undefined, true),
    );
    return group;
  };
}
