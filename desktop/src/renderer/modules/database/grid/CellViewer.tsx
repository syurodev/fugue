// The cell viewer (FUG-292): one value in a sheet, read whole. A cut value is fetched with FetchCell when the sheet opens; JSON is laid out
// for reading, binary is a hex dump with its length, text keeps its lines. Everything is a text node: control and bidi characters are made
// visible, and nothing is rendered as markup or linked.

import { Copy } from "lucide-react";
import { useEffect, useState } from "react";
import { Badge, Button, Sheet, SheetCloseButton, SheetContent, SheetDescription, SheetHeader, SheetTitle, Spinner } from "../../../../kit";
import { type CellKind, type CellVM, classifyDbError, dbFailureText, type FullCellVM, type ResultColumnVM, visibleText } from "../../../data";
import { prettyJson } from "./jsonText";

/** The most characters the sheet lays out; a larger value is cut in the view, and Copy still takes the whole of it. */
export const VIEWER_SHOWN_MAX = 256 * 1024;

export interface OpenCell {
  readonly row: number;
  readonly col: number;
  readonly cell: CellVM;
  readonly column: ResultColumnVM;
}

export interface CellViewerProps {
  readonly open: OpenCell | null;
  /** Reads the cell whole (FetchCell); used only for a cell the page cut. */
  readonly load: (row: number, col: number) => Promise<FullCellVM>;
  readonly onClose: () => void;
}

type Loaded = { readonly state: "loading" } | { readonly state: "error"; readonly text: string } | { readonly state: "ready"; readonly cell: FullCellVM };

/** Text lines kept, every other control or bidi character made visible. A tab becomes spaces: it is common in code and carries no risk. */
export function multilineText(text: string): string {
  return text
    .split("\n")
    .map((line) =>
      line
        .split("\t")
        .map((part) => visibleText(part, Number.MAX_SAFE_INTEGER))
        .join("    "),
    )
    .join("\n");
}

/** A hex dump: sixteen bytes a line, with the offset. `hex` is the hex digits. */
export function hexDump(hex: string): string {
  const lines: string[] = [];
  for (let at = 0; at < hex.length; at += 32) {
    const chunk = hex.slice(at, at + 32).match(/../g) ?? [];
    lines.push(`${(at / 2).toString(16).padStart(8, "0")}  ${chunk.join(" ")}`);
  }
  return lines.join("\n");
}

/** The body the sheet shows for a value, and the text Copy takes. */
export function viewOf(kind: CellKind, text: string): { readonly shown: string; readonly copy: string } {
  if (kind === "binary") return { shown: hexDump(text), copy: text };
  const body = kind === "json" ? (prettyJson(text) ?? text) : text;
  const cut = Array.from(body).length > VIEWER_SHOWN_MAX ? `${Array.from(body).slice(0, VIEWER_SHOWN_MAX).join("")}` : body;
  return { shown: multilineText(cut), copy: text };
}

export function CellViewer({ open, load, onClose }: CellViewerProps) {
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const target = open?.cell.truncated ? open : null;
  useEffect(() => {
    if (!target) {
      setLoaded(null);
      return;
    }
    let live = true;
    setLoaded({ state: "loading" });
    load(target.row, target.col).then(
      (cell) => live && setLoaded({ state: "ready", cell }),
      (error: unknown) => live && setLoaded({ state: "error", text: dbFailureText(classifyDbError(error)) }),
    );
    return () => {
      live = false;
    };
  }, [target, load]);

  return (
    <Sheet open={open !== null} onOpenChange={(next) => !next && onClose()}>
      <SheetContent className="w-[min(40rem,calc(100vw-var(--space-xxl)))]" data-part="cell-viewer">
        {open ? <Body open={open} loaded={loaded} /> : null}
      </SheetContent>
    </Sheet>
  );
}

function Body({ open, loaded }: { readonly open: OpenCell; readonly loaded: Loaded | null }) {
  const full = loaded?.state === "ready" ? loaded.cell : null;
  const kind = full?.kind ?? open.cell.kind;
  const text = full ? full.text : open.cell.text;
  const length = full?.length ?? open.cell.length;
  const view = open.cell.kind === "null" ? { shown: "NULL", copy: "" } : viewOf(kind, text);
  const pending = open.cell.truncated && loaded?.state !== "ready";
  const stillCut = (full?.truncated ?? false) || (open.cell.truncated && loaded?.state === "error");
  return (
    <>
      <SheetHeader className="items-center">
        <div className="flex min-w-0 flex-1 flex-col">
          <SheetTitle className="truncate">{visibleText(open.column.name, 120)}</SheetTitle>
          <SheetDescription className="truncate">
            Row {open.row + 1} · {visibleText(open.column.typeName, 60)}
          </SheetDescription>
        </div>
        <Badge code>{kind.replace("_", " ")}</Badge>
        <SheetCloseButton />
      </SheetHeader>
      <div className="flex min-h-0 flex-1 flex-col gap-sm px-lg">
        {pending && loaded?.state !== "error" ? (
          <div className="flex items-center gap-sm text-small text-fg-muted" role="status">
            <Spinner size="sm" label="Reading the whole value" /> Reading the whole value…
          </div>
        ) : null}
        {loaded?.state === "error" ? (
          <p role="alert" className="m-0 text-small text-status-danger">
            {loaded.text} Showing the part the page held.
          </p>
        ) : null}
        <pre
          data-part="cell-value"
          data-kind={kind}
          className="m-0 min-h-0 flex-1 overflow-auto rounded-md border border-border-subtle bg-canvas-bg p-md font-mono text-code-small whitespace-pre-wrap break-all text-fg"
        >
          {view.shown}
        </pre>
      </div>
      <div className="flex items-center gap-sm px-lg pb-lg">
        <span className="min-w-0 flex-1 truncate text-caption text-fg-muted kit-tabular">
          {length.toLocaleString("en-US")} bytes
          {stillCut ? " · larger than the 16 MiB the host serves, the end is cut" : ""}
        </span>
        <Button
          size="sm"
          variant="bordered"
          disabled={open.cell.kind === "null"}
          icon={<Copy className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
          onClick={() => void navigator.clipboard?.writeText(view.copy).catch(() => undefined)}
        >
          Copy value
        </Button>
      </div>
    </>
  );
}
