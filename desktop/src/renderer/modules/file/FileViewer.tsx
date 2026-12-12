// The File slot's viewer (FUG-261) and, once Edit is pressed, its lite editor (FUG-265). FileDocument is the one place a
// file's text is drawn read-only, with the worker's highlighter; Edit swaps it for the CodeMirror editor of FileEditPane
// in the same tab, under the same toolbar and the same host read.

import { ArrowLeft, ArrowRight, Copy, ExternalLink, FileQuestion, FolderOpen, Link2, Pencil, Save, X } from "lucide-react";
import { type ReactNode, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import {
  Badge,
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
  IconButton,
  Menu,
  MenuItem,
  parseUnifiedDiff,
  ScrollArea,
  ShadcnTabs,
  ShadcnTabsList,
  ShadcnTabsTrigger,
  Spinner,
  TokenSpans,
} from "../../../kit";
import { type DefinitionLocation, FILE_ACTION_LABELS, formatFileSize, type LocalFileVM, useLocalFile } from "../../data";
import { grammarFor, useFileActions, useHighlight } from "../../markdown";
import { type FileTab, useSlotShortcut } from "../../slot";
import { DefinitionNotice } from "./DefinitionNotice";
import type { Place } from "./definitionHistory";
import { type DiffLayout, isUsable, PlainDiff, ReadOnlyDiff } from "./FileDiffPane";
import { FileEditPane } from "./FileEditPane";
import { bufferForm, diffGate } from "./fileDiffModel";
import type { FileTabController } from "./fileEditController";
import { inReference, lineWindow, moveWindow, readOnlyLabel, scrollTarget } from "./fileViewModel";
import { useDefinition } from "./useDefinition";
import { positionAtPoint, positionOfSelection } from "./viewerPosition";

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

function Body({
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

/** What a tab of the slot hands its viewer: the controller of the tab's editing state and the ways to report back. */
export interface FileEditing {
  readonly controller: FileTabController;
  /** The host can read and write files for editing (a host is connected). */
  readonly available: boolean;
  /** The path inside the root that editing and watching use, known once the file was read. */
  readonly onResolved: (editPath: string) => void;
  readonly onViewChange: () => void;
}

/** What the slot hands a tab for go to definition and for Back and Forward (FUG-268). */
export interface FileNavigation {
  /** The user jumped from `from` to `to`; Back returns to `from`. */
  jump(from: Place, to: Place): void;
  readonly canBack: boolean;
  readonly canForward: boolean;
  back(): void;
  forward(): void;
}

const isMac = (): boolean => typeof navigator !== "undefined" && /Mac/i.test(navigator.platform);

const baseName = (path: string): string => path.replace(/\/+$/, "").split("/").pop() || path;

/** One open file: a toolbar (path, size, File | Diff, Edit and Save, actions) over the file, its diff or its editor. */
export function FileViewer({
  workspaceId,
  rootName,
  tab,
  editing,
  navigation,
  tabs,
  turnRunning,
}: {
  readonly workspaceId: string;
  readonly rootName: string;
  readonly tab: FileTab;
  readonly editing: FileEditing;
  readonly navigation: FileNavigation;
  /** The slot's tab strip: it shares one row with this file's path, size and controls, and is not remounted when another tab is chosen. */
  readonly tabs: ReactNode;
  /** The session's agent turn is still running (FUG-272): the diff says its baseline is from the turn before. */
  readonly turnRunning: boolean;
}) {
  const { controller } = editing;
  const read = useLocalFile(workspaceId, rootName, tab.path, undefined, true);
  const file = read.data;
  const edit = useSyncExternalStore(controller.subscribe, controller.getSnapshot);
  const diffLines = useMemo(() => (tab.diff ? parseUnifiedDiff(tab.diff) : []), [tab.diff]);
  // File | Diff is offered when there is something to compare with: the host's start-of-turn copy, the last version this tab
  // saw, or the diff of the agent's edit this tab was opened from.
  const base = edit.diffBase;
  const hasDiff = base.kind !== "none" || diffLines.length > 0;
  const [chosen, setChosen] = useState<{ readonly path: string; readonly view: "file" | "diff" }>({ path: tab.path, view: "file" });
  const view = chosen.path === tab.path && hasDiff ? chosen.view : "file";
  const setView = (next: "file" | "diff") => setChosen({ path: tab.path, view: next });
  const [layout, setLayout] = useState<DiffLayout>("unified");
  const api = useFileActions(file, tab);
  const shown = file?.rootRelativePath || tab.path;
  const has = (action: (typeof api.actions)[number]) => api.actions.includes(action);
  const insideRoot = file?.kind === "text" && file.rootRelativePath !== "";

  const { onResolved } = editing;
  const editPath = file?.rootRelativePath ?? "";
  useEffect(() => {
    if (editPath !== "") onResolved(editPath);
  }, [editPath, onResolved]);

  // A file the agent changed while this tab only shows it: the viewer's read ran again, and the new text gets the chip.
  const shownContent = file?.kind === "text" ? file.content : undefined;
  const lastContent = useRef<{ readonly path: string; readonly content: string | undefined }>({ path: tab.path, content: undefined });
  useEffect(() => {
    const last = lastContent.current;
    if (last.path === tab.path && last.content !== undefined && shownContent !== undefined && shownContent !== last.content)
      controller.markViewUpdated(bufferForm(last.content));
    lastContent.current = { path: tab.path, content: shownContent };
  }, [shownContent, controller, tab.path]);
  // The chip lasts while the tab is on screen.
  useEffect(() => () => controller.dismissChip(), [controller]);

  const editable = editing.available && insideRoot && edit.readOnlyReason === "" && view === "file";
  const readOnlyWhy = file?.kind === "text" ? (edit.readOnlyReason !== "" ? edit.readOnlyReason : insideRoot ? "" : "outside_root") : "";
  const save = () => void controller.save();
  const overwrite = () => void controller.overwrite();
  const overwriting = edit.disk === "changed" && edit.keptMine;

  // File | Diff. The diff is drawn by the buffer's own editor, so Diff on a file that can be edited turns the tab to the editor
  // first; a file that cannot be edited gets the same diff read-only; a change over the cap gets the plain diff.
  const name = baseName(shown);
  const gate = diffGate(base, edit.phase === "edit" ? edit.diskText.length : file?.kind === "text" ? file.content.length : 0);
  const canReview = editing.available && insideRoot && edit.readOnlyReason === "" && edit.loadFailure === "";
  const viewer = useRef<HTMLDivElement>(null);
  const definition = useDefinition({
    workspaceId,
    rootName,
    path: insideRoot ? editPath : "",
    fileName: name,
    controller,
    onOpen: (location, from) => navigation.jump(placeOf(tab, from), targetOf(location, tab, rootName, editPath)),
  });
  // In the editor CodeMirror owns F12; here the position is the one the user clicked.
  useSlotShortcut(
    "f12",
    (event) => {
      if (edit.phase === "edit" || !viewer.current) return;
      event.preventDefault();
      const at = positionOfSelection(viewer.current);
      if (at) definition.request(at);
    },
    { inTextInput: true },
  );
  // A definition opened in this tab moves the editor's caret; the viewer scrolls to the line by itself.
  const { controller: tabController } = editing;
  useEffect(() => {
    if (tab.jump !== undefined && tab.line !== undefined) tabController.goTo(tab.line, tab.column ?? 1);
  }, [tab.jump, tab.line, tab.column, tabController]);
  const needsEditor = view === "diff" && gate.kind === "ok" && canReview && edit.phase === "view";
  useEffect(() => {
    if (needsEditor) void controller.startEdit();
  }, [needsEditor, controller]);
  const editPane = (
    <FileEditPane
      key={tab.path}
      controller={controller}
      fileName={name}
      onSave={save}
      onOverwrite={overwrite}
      onViewChange={editing.onViewChange}
      onGoToDefinition={definition.request}
      diff={view === "diff" && isUsable(base) ? { base, layout, onLayout: setLayout, turnRunning } : undefined}
    />
  );
  let content: ReactNode;
  if (view === "diff" && gate.kind === "too_large") {
    content = <PlainDiff key={tab.path} why={gate.reason} filePath={shown} lines={diffLines} />;
  } else if (view === "diff" && gate.kind === "none") {
    content = <PlainDiff key={tab.path} filePath={shown} lines={diffLines} />;
  } else if (view === "diff" && isUsable(base) && edit.phase !== "edit" && !canReview && file?.kind === "text") {
    content = <ReadOnlyDiff key={tab.path} text={bufferForm(file.content)} base={base} fileName={name} turnRunning={turnRunning} />;
  } else if (view === "diff" && isUsable(base) && edit.phase !== "edit") {
    content = (
      <div key={tab.path} className="flex flex-1 items-center justify-center p-6">
        <Spinner size="md" label="Opening the diff" />
      </div>
    );
  } else if (edit.phase === "edit") {
    content = editPane;
  } else {
    content = (
      <ScrollArea key={tab.path} orientation="both" className="min-h-0 min-w-0 flex-1">
        <Body file={file} failure={read.failure} loading={read.isLoading} tab={tab} onGoToDefinition={insideRoot ? definition.request : undefined} />
      </ScrollArea>
    );
  }

  return (
    <div ref={viewer} data-part="file-viewer" data-path={tab.path} data-phase={edit.phase} className="flex min-h-0 min-w-0 flex-1 flex-col">
      <div data-part="file-tab-row" className="@container flex h-9 min-w-0 shrink-0 items-center border-b border-border-subtle">
        {tabs}
        <div className="flex min-w-0 flex-1 items-center justify-end gap-sm ps-md pe-sm">
          {file ? (
            // In a narrow slot the path and size give way to the tabs and the actions, whole rather than clipped.
            <span className="hidden min-w-0 items-baseline gap-sm text-fg-muted @[28rem]:flex">
              {/* Cut from the start, so the file name at the end stays in view. */}
              <span
                data-part="file-path"
                className="min-w-0 truncate text-left font-mono text-code-small [direction:rtl]"
                title={file.resolvedPath || tab.path}
              >
                <bdi>{shown}</bdi>
              </span>
              <span className="kit-tabular shrink-0 text-caption">{formatFileSize(file.sizeBytes)}</span>
            </span>
          ) : null}
          {edit.updatedByAgent ? (
            <span data-part="updated-chip" className="inline-flex shrink-0 items-center gap-xxs">
              <Badge variant="status" status="info">
                Updated by agent
              </Badge>
              <IconButton
                size="xs"
                variant="ghost"
                label="Dismiss"
                icon={<X className="size-3" strokeWidth={1.75} aria-hidden />}
                onClick={() => controller.dismissChip()}
              />
            </span>
          ) : null}
          <div className="flex shrink-0 items-center gap-xs">
            {readOnlyWhy !== "" ? (
              <Badge variant="neutral" title={readOnlyLabel(readOnlyWhy, true)}>
                {readOnlyLabel(readOnlyWhy, false)}
              </Badge>
            ) : null}
            {edit.phase === "edit" ? (
              overwriting ? (
                <Button size="xs" variant="danger" busy={edit.saving} icon={<Save className="size-3.5" strokeWidth={1.5} aria-hidden />} onClick={overwrite}>
                  Overwrite
                </Button>
              ) : (
                <Button
                  size="xs"
                  variant="primary"
                  busy={edit.saving}
                  disabled={!edit.modified || edit.disk !== "synced"}
                  title="Save (Ctrl+S or Cmd+S)"
                  icon={<Save className="size-3.5" strokeWidth={1.5} aria-hidden />}
                  onClick={save}
                >
                  Save
                </Button>
              )
            ) : editable ? (
              <Button
                size="xs"
                variant="secondary"
                busy={edit.phase === "loading"}
                icon={<Pencil className="size-3.5" strokeWidth={1.5} aria-hidden />}
                onClick={() => void controller.startEdit()}
              >
                Edit
              </Button>
            ) : null}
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
            {navigation.canBack || navigation.canForward ? (
              <span data-part="definition-history" className="inline-flex items-center">
                <IconButton
                  size="xs"
                  variant="ghost"
                  label="Back"
                  title={isMac() ? "Back (Ctrl+-)" : "Back (Alt+Left)"}
                  disabled={!navigation.canBack}
                  icon={<ArrowLeft className="size-3.5" strokeWidth={1.5} aria-hidden />}
                  onClick={navigation.back}
                />
                <IconButton
                  size="xs"
                  variant="ghost"
                  label="Forward"
                  title={isMac() ? "Forward (Ctrl+Shift+-)" : "Forward (Alt+Right)"}
                  disabled={!navigation.canForward}
                  icon={<ArrowRight className="size-3.5" strokeWidth={1.5} aria-hidden />}
                  onClick={navigation.forward}
                />
              </span>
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
      </div>
      {api.note ? (
        <p role="status" className="m-0 shrink-0 border-b border-border-subtle bg-surface-base px-lg py-xs text-caption text-fg-muted">
          {api.note}
        </p>
      ) : null}
      <DefinitionNotice definition={definition} />
      {edit.loadFailure !== "" && edit.loadFailure !== "outside_root" ? (
        <p
          role="status"
          data-part="edit-failure"
          className="m-0 shrink-0 border-b border-border-subtle bg-tone-warning-bg px-lg py-xs text-caption text-tone-warning-fg"
        >
          {edit.loadFailure === "not_text"
            ? "This file is not UTF-8 text, so it stays read-only."
            : "Could not open the file for editing. Try again in a moment."}
        </p>
      ) : null}
      {content}
    </div>
  );
}

/** Where the user is, in the places Back remembers: a tab and the 1-based line and column of the position they asked from. */
function placeOf(tab: FileTab, at: DefinitionAt): Place {
  return { path: tab.path, line: at.line + 1, column: at.character + 1 };
}

/**
 * The tab a definition opens in. The same file stays in this tab, under the path it was opened with; another file in this root
 * is named by its root-relative path; a file outside the root, or in another root, by its absolute path (read-only).
 */
function targetOf(location: DefinitionLocation, tab: FileTab, rootName: string, openPath: string): Place {
  const spot = { line: location.line + 1, column: location.character + 1 };
  if (location.insideRoot && location.rootName === rootName && location.path === openPath) return { path: tab.path, ...spot };
  if (location.insideRoot && location.rootName === rootName) return { path: location.path, ...spot };
  return { path: location.absolutePath, ...spot };
}
