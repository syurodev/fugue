// The parts of CodeEditorHandle that SQL files use (FUG-293): the selection, appending a statement, selecting a range and marking the place a
// statement failed. Kept out of CodeEditorImpl, which is at its size limit.

import { EditorSelection } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { markErrorEffect } from "./sqlExtension";
import type { CodeEditorHandle } from "./types";

const clamp = (n: number, max: number): number => Math.min(Math.max(Number.isFinite(n) ? Math.trunc(n) : 0, 0), max);

export function sqlHandle(view: () => EditorView | null): Pick<CodeEditorHandle, "selection" | "append" | "select" | "markError"> {
  return {
    selection() {
      const main = view()?.state.selection.main;
      return main ? { from: main.from, to: main.to } : { from: 0, to: 0 };
    },
    append(text) {
      const v = view();
      if (!v) return;
      const end = v.state.doc.length;
      const tail = v.state.doc.sliceString(Math.max(end - 2, 0), end);
      const lead = end === 0 || tail.endsWith("\n\n") ? "" : tail.endsWith("\n") ? "\n" : "\n\n";
      const insert = lead + text;
      v.dispatch({
        changes: { from: end, insert },
        selection: EditorSelection.range(end + lead.length, end + insert.length),
        scrollIntoView: true,
        userEvent: "input.paste",
      });
      v.focus();
    },
    select(from, to) {
      const v = view();
      if (!v) return;
      const max = v.state.doc.length;
      const a = clamp(from, max);
      const b = clamp(to, max);
      v.dispatch({ selection: EditorSelection.range(Math.min(a, b), Math.max(a, b)), scrollIntoView: true });
      v.focus();
    },
    markError(at) {
      view()?.dispatch({ effects: markErrorEffect(at) });
    },
  };
}
