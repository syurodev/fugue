import { lazy, Suspense } from "react";
import type { CodeLineProps } from "./codeEditor/types";

export type { CodeLineProps, CodeLineSuggestion } from "./codeEditor/types";

// Like the file editor, CodeMirror loads when the first line mounts and not with the screens around it.
const Line = lazy(() => import("./codeEditor/CodeLineImpl"));

/** A one-line code input with SQL colours and name completion: the WHERE bar of the table workbench. */
export function CodeLine(props: CodeLineProps) {
  return (
    <Suspense fallback={<div className="h-[var(--control-sm)] min-w-0 flex-1" aria-hidden />}>
      <Line {...props} />
    </Suspense>
  );
}
