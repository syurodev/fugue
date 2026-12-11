import { ExternalLink, FolderOpen, Link2, SquareArrowOutUpRight } from "lucide-react";
import type { ReactNode } from "react";
import { CodeBlockContent, CodeBlockLine, CodeBlockShell, FileTypeIcon, IconButton, type SyntaxToken, shortenPath, TokenSpans } from "../../kit";
import { FILE_ACTION_LABELS, type FileAction, formatFileSize, type LocalFileRead, snippetRange } from "../data";
import { useHighlight } from "./highlight/highlightClient";
import { grammarFor } from "./highlight/languages";
import type { FileActionsApi } from "./useFileActions";

const BUTTON_ICONS: Readonly<Partial<Record<FileAction, typeof Link2>>> = {
  "open-in-slot": SquareArrowOutUpRight,
  "open-default": ExternalLink,
  reveal: FolderOpen,
  "copy-path": Link2,
};

type Lines = readonly (readonly SyntaxToken[])[] | undefined;

/** The lines of a snippet, numbered from `first`, with the referenced line marked. */
function Snippet({
  text,
  language,
  first,
  line,
  lineEnd,
}: {
  readonly text: string;
  readonly language: string;
  readonly first: number;
  readonly line?: number;
  readonly lineEnd?: number;
}) {
  const tokens: Lines = useHighlight(text, language, grammarFor(language) !== undefined);
  const rows = text.split("\n");
  let offset = 0;
  return (
    <CodeBlockShell className="rounded-none border-0 border-y border-border-subtle bg-surface-base" size="sm">
      <CodeBlockContent lineNumbers startLine={first} className="max-h-[17rem] text-code-small">
        {rows.map((row, i) => {
          const key = offset;
          offset += row.length + 1;
          const number = first + i;
          const marked = line !== undefined && number >= line && number <= (lineEnd ?? line);
          const spans = tokens?.[i];
          return (
            <CodeBlockLine key={key} variant={marked ? "highlighted" : "default"} data-current={marked || undefined}>
              {spans?.length ? <TokenSpans tokens={spans} /> : row}
            </CodeBlockLine>
          );
        })}
      </CodeBlockContent>
    </CodeBlockShell>
  );
}

/** What the hover card says about the file; `read` is the host's answer for the snippet range. */
export function FileRefCard({
  path,
  line,
  lineEnd,
  read,
  api,
  folder,
}: {
  readonly path: string;
  readonly line?: number;
  readonly lineEnd?: number;
  readonly read: LocalFileRead;
  readonly api: FileActionsApi;
  readonly folder: boolean;
}) {
  const file = read.data;
  const shown = file?.rootRelativePath || path;
  const range = snippetRange(line, lineEnd);
  const short = shortenPath(shown, 56);
  let body: ReactNode = null;
  let meta = "";
  if (read.isLoading) body = <p className="m-0 px-md py-sm text-small text-fg-muted">Reading…</p>;
  else if (read.failure === "denied") body = <p className="m-0 px-md py-sm text-small text-fg-muted">This path cannot be shown.</p>;
  else if (read.failure) body = <p className="m-0 px-md py-sm text-small text-fg-muted">Could not read it.</p>;
  else if (file?.kind === "directory") meta = "Folder";
  else if (file?.kind === "binary") body = <p className="m-0 px-md py-sm text-small text-fg-muted">Binary file: no preview.</p>;
  else if (file?.kind === "too_large") body = <p className="m-0 px-md py-sm text-small text-fg-muted">Too large to preview.</p>;
  else if (file?.kind === "text") {
    meta = `${formatFileSize(file.sizeBytes)} · ${file.totalLines} ${file.totalLines === 1 ? "line" : "lines"}`;
    body =
      file.content === "" ? (
        <p className="m-0 px-md py-sm text-small text-fg-muted">Empty file.</p>
      ) : (
        <Snippet text={file.content} language={file.language} first={range.start} line={line} lineEnd={lineEnd} />
      );
  }
  if (file && file.kind !== "text" && file.kind !== "directory") meta = formatFileSize(file.sizeBytes);

  return (
    <div data-part="file-ref-card" className="flex min-w-0 flex-col">
      <div className="flex min-w-0 items-center gap-sm px-md py-sm">
        <FileTypeIcon name={shown} folder={folder || file?.kind === "directory"} size="sm" />
        <span className="min-w-0 flex-1 truncate font-mono text-code-small text-fg" title={shown}>
          {short.head}
          {short.tail}
        </span>
        {meta ? <span className="kit-tabular shrink-0 text-caption text-fg-muted">{meta}</span> : null}
      </div>
      {body}
      <div className="flex min-w-0 items-center gap-xs px-sm py-xs">
        {api.actions
          .filter((a) => a in BUTTON_ICONS)
          .map((action) => {
            const Icon = BUTTON_ICONS[action] ?? Link2;
            return (
              <IconButton
                key={action}
                size="xs"
                variant="ghost"
                label={FILE_ACTION_LABELS[action]}
                icon={<Icon className="size-3.5" strokeWidth={1.5} aria-hidden />}
                onClick={() => api.run(action)}
              />
            );
          })}
        {api.note ? (
          <span role="status" className="min-w-0 flex-1 truncate text-caption text-fg-muted">
            {api.note}
          </span>
        ) : null}
      </div>
    </div>
  );
}
