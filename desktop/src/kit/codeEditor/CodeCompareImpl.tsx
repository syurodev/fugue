import { syntaxHighlighting } from "@codemirror/language";
import { MergeView } from "@codemirror/merge";
import { EditorState, StateEffect } from "@codemirror/state";
import { EditorView, lineNumbers } from "@codemirror/view";
import { useEffect, useImperativeHandle, useRef } from "react";
import { cn } from "../cn";
import { loadLanguage } from "./languages";
import { editorTheme, highlightStyle } from "./theme";
import type { CodeCompareHandle, CodeCompareProps } from "./types";

/** Two texts side by side with `@codemirror/merge`: the one on the left is read-only, the right one takes the hunks copied from the left. */
export default function CodeCompareImpl({ original, modified, fileName, preserveCarriageReturns = false, ref, className }: CodeCompareProps) {
  const host = useRef<HTMLDivElement>(null);
  const merge = useRef<MergeView | null>(null);
  const start = useRef({ original, modified, preserveCarriageReturns });

  useEffect(() => {
    const parent = host.current;
    if (!parent) return;
    const first = start.current;
    const common = [
      lineNumbers(),
      syntaxHighlighting(highlightStyle),
      editorTheme,
      ...(first.preserveCarriageReturns ? [EditorState.lineSeparator.of("\n")] : []),
    ];
    // In a shadow root, so the stylesheets are adopted and not written as <style> elements, which the page's CSP refuses.
    const shadow = parent.attachShadow({ mode: "open" });
    const mount = document.createElement("div");
    shadow.append(mount);
    const view = new MergeView({
      a: { doc: first.original, extensions: [...common, EditorState.readOnly.of(true), EditorView.editable.of(false)] },
      b: { doc: first.modified, extensions: common },
      parent: mount,
      root: shadow,
      orientation: "a-b",
      revertControls: "a-to-b",
      highlightChanges: true,
      gutter: true,
      collapseUnchanged: { margin: 3, minSize: 6 },
    });
    merge.current = view;
    return () => {
      view.destroy();
      merge.current = null;
    };
  }, []);

  useEffect(() => {
    let alive = true;
    void loadLanguage(fileName).then((support) => {
      const view = merge.current;
      if (!alive || !support || !view) return;
      for (const side of [view.a, view.b]) side.dispatch({ effects: StateEffect.appendConfig.of(support) });
    });
    return () => {
      alive = false;
    };
  }, [fileName]);

  useImperativeHandle(ref, (): CodeCompareHandle => ({ mergedText: () => merge.current?.b.state.doc.toString() ?? "" }), []);

  return <div ref={host} data-part="code-compare" className={cn("min-h-0 min-w-0 flex-1 overflow-auto", className)} />;
}
