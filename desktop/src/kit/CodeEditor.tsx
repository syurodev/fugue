import { lazy, Suspense } from "react";
import type { CodeCompareProps, CodeEditorProps } from "./codeEditor/types";
import { Spinner } from "./Spinner";

export { parseGoTo } from "./codeEditor/gotoLine";
export { minimalChange } from "./codeEditor/textDiff";
export type {
  CodeCompareHandle,
  CodeCompareProps,
  CodeDiffProps,
  CodeEditorHandle,
  CodeEditorProps,
  CodeEditorSnapshot,
  DefinitionAt,
  SqlEditorDialect,
  SqlEditorProps,
  SqlSchemaNames,
  SqlStatementRange,
} from "./codeEditor/types";

// CodeMirror is a chunk of its own: it loads the first time one of these mounts (a tab entering Edit, a Compare), never with the
// transcript. This file holds no static import of it, and `codeEditorBundle.test.ts` keeps it that way.
const Editor = lazy(() => import("./codeEditor/CodeEditorImpl"));
const Compare = lazy(() => import("./codeEditor/CodeCompareImpl"));

const loading = (
  <div className="flex flex-1 items-center justify-center p-6">
    <Spinner size="md" label="Loading the editor" />
  </div>
);

/** The code editor of the File slot (ui-kit §6.30, FE-01): CodeMirror 6 on the theme's syntax tokens, find and replace, go to line. */
export function CodeEditor(props: CodeEditorProps) {
  return (
    <Suspense fallback={loading}>
      <Editor {...props} />
    </Suspense>
  );
}

/** Two versions of a text side by side, the left one copyable into the right one. */
export function CodeCompare(props: CodeCompareProps) {
  return (
    <Suspense fallback={loading}>
      <Compare {...props} />
    </Suspense>
  );
}
