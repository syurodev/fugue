// The read-only body of a File tab (FUG-261): the text of a file with line numbers, highlighted by the worker, or the notice that says why there is
// none (a binary file, a folder, one that is too large, one the host could not read). Split out of FileViewer, which is the toolbar and the modes.

import { FileQuestion } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  Button,
  CodeBlockActions,
  CodeBlockContent,
  CodeBlockCopyButton,
  CodeBlockHeader,
  CodeBlockLine,
  CodeBlockShell,
  CodeBlockTitle,
  type DefinitionAt,
  EmptyState,
  Spinner,
  TokenSpans,
} from "../../../kit";
import { formatFileSize, type LocalFileVM } from "../../data";
import { grammarFor, useHighlight } from "../../markdown";
import type { FileTab } from "../../slot";
import { inReference, lineWindow, moveWindow, scrollTarget } from "./fileViewModel";
import { positionAtPoint } from "./viewerPosition";

interface FileDocumentProps {
  readonly content: string;
  readonly language: string;
  readonly totalLines: number;
  readonly line?: number;
  readonly lineEnd?: number;
  /** Ctrl or Cmd with a click on a name asks for its definition. */
  readonly onGoToDefinition?: (at: DefinitionAt) => void;
}

/** The text of a file with line numbers, highlighted by the worker, scrolled to the referenced line. Read-only. */
function FileDocument({ content, language, totalLines, line, lineEnd, onGoToDefinition }: FileDocumentProps) {
  const lines = useMemo(() => content.split("\n"), [content]);
  const target = scrollTarget(line, lines.length);
  const [window, setWindow] = useState(() => lineWindow(lines.length, target));
  const text = useMemo(() => lines.slice(window.start, window.end).join("\n"), [lines, window]);
  const tokens = useHighlight(text, language, grammarFor(language) !== undefined);
  const root = useRef<HTMLDivElement>(null);
  const jumped = useRef<string>("");

  // Ctrl or Cmd with a click on a name asks for its definition. A listener, not a prop: the text is read-only, not a control.
  useEffect(() => {
    const el = root.current;
    if (!el || !onGoToDefinition) return;
    const onClick = (event: MouseEvent) => {
      if (event.button !== 0 || !(event.ctrlKey || event.metaKey)) return;
      const at = positionAtPoint(event.clientX, event.clientY);
      if (!at) return;
      event.preventDefault();
      onGoToDefinition(at);
    };
    el.addEventListener("click", onClick);
    return () => el.removeEventListener("click", onClick);
  }, [onGoToDefinition]);

  useEffect(() => {
    const key = `${content.length}:${line ?? 0}`;
    if (jumped.current === key) return;
    root.current?.querySelector<HTMLElement>('[data-current="true"]')?.scrollIntoView?.({ block: "center" });
    jumped.current = key;
  });

  let offset = 0;
  return (
    <div ref={root} data-part="file-document" className="min-w-0">
      <CodeBlockShell className="rounded-none border-0 bg-canvas-bg">
        <CodeBlockHeader>
          <CodeBlockTitle className="font-mono text-code-small">
            {language || "text"}
            <span className="kit-tabular ms-md font-sans text-caption font-normal text-fg-muted">
              {totalLines} {totalLines === 1 ? "line" : "lines"}
            </span>
          </CodeBlockTitle>
          <CodeBlockActions>
            <CodeBlockCopyButton value={content} />
          </CodeBlockActions>
        </CodeBlockHeader>
        {window.start > 0 ? (
          <div className="px-lg pb-xs">
            <Button size="xs" variant="ghost" onClick={() => setWindow(moveWindow(window, lines.length, "earlier"))}>
              Show earlier lines (1–{window.start})
            </Button>
          </div>
        ) : null}
        <CodeBlockContent lineNumbers startLine={window.start + 1} className="text-code-small">
          {text.split("\n").map((row, i) => {
            const key = offset;
            offset += row.length + 1;
            const number = window.start + i + 1;
            const marked = inReference(number, line, lineEnd);
            const spans = tokens?.[i];
            return (
              <CodeBlockLine key={key} variant={marked ? "highlighted" : "default"} data-line={number} data-current={marked || undefined}>
                {spans?.length ? <TokenSpans tokens={spans} /> : row}
              </CodeBlockLine>
            );
          })}
        </CodeBlockContent>
        {window.end < lines.length ? (
          <div className="px-lg pt-xs pb-md">
            <Button size="xs" variant="ghost" onClick={() => setWindow(moveWindow(window, lines.length, "later"))}>
              Show later lines ({window.end + 1}–{lines.length})
            </Button>
          </div>
        ) : null}
      </CodeBlockShell>
    </div>
  );
}

function Notice({ title, description }: { readonly title: string; readonly description: string }) {
  return <EmptyState icon={<FileQuestion className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />} title={title} description={description} />;
}

export function Body({
  file,
  failure,
  loading,
  tab,
  onGoToDefinition,
}: {
  readonly file: LocalFileVM | undefined;
  readonly failure: string | undefined;
  readonly loading: boolean;
  readonly tab: FileTab;
  readonly onGoToDefinition?: (at: DefinitionAt) => void;
}) {
  if (loading) {
    return (
      <div className="flex flex-1 items-center justify-center p-6">
        <Spinner size="md" label="Reading the file" />
      </div>
    );
  }
  if (failure === "not_found") return <Notice title="File not found" description="It may have been moved, deleted or never created." />;
  if (failure === "denied") return <Notice title="This path cannot be shown" description="The host does not serve files from Fugue's own folders." />;
  if (failure || !file) return <Notice title="Could not read the file" description="The host did not answer. Try again in a moment." />;
  if (file.kind === "directory") return <Notice title="This is a folder" description="Open it in the file manager to see what is inside." />;
  if (file.kind === "binary")
    return <Notice title="Binary file" description={`${formatFileSize(file.sizeBytes)}. There is no preview for this kind of file.`} />;
  if (file.kind === "too_large")
    return <Notice title="File too large to show" description={`${formatFileSize(file.sizeBytes)} is over the 1 MiB preview limit.`} />;
  return (
    <FileDocument
      content={file.content}
      language={file.language}
      totalLines={file.totalLines}
      line={tab.line}
      lineEnd={tab.lineEnd}
      onGoToDefinition={onGoToDefinition}
    />
  );
}
