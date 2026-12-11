// The File slot's viewer (FUG-261). It is read-only today. FileDocument is the one place a file's text is drawn, so
// the lite editor that is planned replaces it there (the same props plus the edit handlers) without touching the
// tabs, the toolbar or the host read.

import { Copy, ExternalLink, FileQuestion, FolderOpen, Link2 } from "lucide-react";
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
  DiffBlock,
  EmptyState,
  FileTypeIcon,
  IconButton,
  Menu,
  MenuItem,
  parseUnifiedDiff,
  ScrollArea,
  ShadcnTabs,
  ShadcnTabsList,
  ShadcnTabsTrigger,
  Spinner,
  shortenPath,
  TokenSpans,
} from "../../../kit";
import { FILE_ACTION_LABELS, formatFileSize, type LocalFileVM, useLocalFile } from "../../data";
import { grammarFor, useFileActions, useHighlight } from "../../markdown";
import type { FileTab } from "../../slot";
import { inReference, lineWindow, moveWindow, scrollTarget } from "./fileViewModel";

interface FileDocumentProps {
  readonly content: string;
  readonly language: string;
  readonly totalLines: number;
  readonly line?: number;
  readonly lineEnd?: number;
}

/** The text of a file with line numbers, highlighted by the worker, scrolled to the referenced line. Read-only. */
function FileDocument({ content, language, totalLines, line, lineEnd }: FileDocumentProps) {
  const lines = useMemo(() => content.split("\n"), [content]);
  const target = scrollTarget(line, lines.length);
  const [window, setWindow] = useState(() => lineWindow(lines.length, target));
  const text = useMemo(() => lines.slice(window.start, window.end).join("\n"), [lines, window]);
  const tokens = useHighlight(text, language, grammarFor(language) !== undefined);
  const root = useRef<HTMLDivElement>(null);
  const jumped = useRef<string>("");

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

function Body({
  file,
  failure,
  loading,
  tab,
}: {
  readonly file: LocalFileVM | undefined;
  readonly failure: string | undefined;
  readonly loading: boolean;
  readonly tab: FileTab;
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
  return <FileDocument content={file.content} language={file.language} totalLines={file.totalLines} line={tab.line} lineEnd={tab.lineEnd} />;
}

/** One open file: a toolbar (path, size, File | Diff, actions) over the file or its diff. */
export function FileViewer({ workspaceId, rootName, tab }: { readonly workspaceId: string; readonly rootName: string; readonly tab: FileTab }) {
  const read = useLocalFile(workspaceId, rootName, tab.path, undefined, true);
  const file = read.data;
  const diffLines = useMemo(() => (tab.diff ? parseUnifiedDiff(tab.diff) : []), [tab.diff]);
  const hasDiff = diffLines.length > 0;
  const [view, setView] = useState<"file" | "diff">("file");
  const api = useFileActions(file, tab);
  const shown = file?.rootRelativePath || tab.path;
  const short = shortenPath(shown, 60);
  const has = (action: (typeof api.actions)[number]) => api.actions.includes(action);

  return (
    <div data-part="file-viewer" data-path={tab.path} className="flex min-h-0 min-w-0 flex-1 flex-col">
      <div className="flex min-w-0 shrink-0 items-center gap-sm border-b border-border-subtle px-lg py-xs">
        <FileTypeIcon name={shown} folder={file?.kind === "directory"} size="sm" />
        <span className="min-w-0 truncate font-mono text-code-small text-fg" title={file?.resolvedPath || tab.path}>
          {short.head}
          {short.tail}
        </span>
        {file ? <span className="kit-tabular shrink-0 text-caption text-fg-muted">{formatFileSize(file.sizeBytes)}</span> : null}
        <div className="ms-auto flex shrink-0 items-center gap-xs">
          {hasDiff && file?.kind === "text" ? (
            <ShadcnTabs value={view} onValueChange={(v) => setView(v === "diff" ? "diff" : "file")} className="gap-0">
              <ShadcnTabsList aria-label="View" className="h-7">
                <ShadcnTabsTrigger value="file" className="px-md text-caption">
                  File
                </ShadcnTabsTrigger>
                <ShadcnTabsTrigger value="diff" className="px-md text-caption">
                  Diff
                </ShadcnTabsTrigger>
              </ShadcnTabsList>
            </ShadcnTabs>
          ) : null}
          {has("open-default") ? (
            <IconButton
              size="xs"
              variant="ghost"
              label={FILE_ACTION_LABELS["open-default"]}
              icon={<ExternalLink className="size-3.5" strokeWidth={1.5} aria-hidden />}
              onClick={() => api.run("open-default")}
            />
          ) : null}
          {has("reveal") ? (
            <IconButton
              size="xs"
              variant="ghost"
              label={FILE_ACTION_LABELS.reveal}
              icon={<FolderOpen className="size-3.5" strokeWidth={1.5} aria-hidden />}
              onClick={() => api.run("reveal")}
            />
          ) : null}
          {has("copy-path") ? (
            <Menu
              side="bottom"
              align="end"
              trigger={<IconButton size="xs" variant="ghost" label="Copy path" icon={<Copy className="size-3.5" strokeWidth={1.5} aria-hidden />} />}
            >
              <MenuItem icon={<Link2 className="size-3.5" strokeWidth={1.5} aria-hidden />} onClick={() => api.run("copy-path")}>
                {FILE_ACTION_LABELS["copy-path"]}
              </MenuItem>
              {has("copy-relative-path") ? (
                <MenuItem icon={<Link2 className="size-3.5" strokeWidth={1.5} aria-hidden />} onClick={() => api.run("copy-relative-path")}>
                  {FILE_ACTION_LABELS["copy-relative-path"]}
                </MenuItem>
              ) : null}
            </Menu>
          ) : null}
        </div>
      </div>
      {api.note ? (
        <p role="status" className="m-0 shrink-0 border-b border-border-subtle bg-surface-base px-lg py-xs text-caption text-fg-muted">
          {api.note}
        </p>
      ) : null}
      <ScrollArea orientation="both" className="min-h-0 min-w-0 flex-1">
        {view === "diff" && hasDiff ? (
          <div data-part="file-diff" className="p-md">
            <DiffBlock filePath={shown} lines={diffLines} />
          </div>
        ) : (
          <Body file={file} failure={read.failure} loading={read.isLoading} tab={tab} />
        )}
      </ScrollArea>
    </div>
  );
}
