import { useEffect, useState } from "react";
import { Command, CommandDialog, CommandEmpty, CommandInput, CommandItem, CommandList, FileTypeIcon, Kbd } from "../../../kit";
import { useVendorSessions, useWorkspaceFileSearch, useWorkspaceRoots } from "../../data";
import { tabPathFor } from "./filesModel";
import type { FilesSelection, OpenFileRequest } from "./types";

export interface QuickOpenProps {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly selection: FilesSelection;
  readonly onOpenFile: (request: OpenFileRequest) => void;
  /** How the frame writes the modifier on this platform ("Ctrl" or "⌘"), for the hint under the list. */
  readonly modLabel: string;
}

const SEARCH_DELAY_MS = 120;

/** The query, after it has been still for a moment, so typing is one search and not one per key. */
function useSettled(value: string, delay: number): string {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const id = window.setTimeout(() => setSettled(value), delay);
    return () => window.clearTimeout(id);
  }, [value, delay]);
  return settled;
}

/** An item's value starts with its index in the answer, so it is unique and survives cmdk's own cleaning of values. */
const valueIndex = (value: string): number => Number.parseInt(value, 10);

const itemValue = (index: number, file: { readonly rootName: string; readonly path: string }): string => `${index}:${file.rootName}/${file.path}`;

const splitPath = (path: string): { readonly name: string; readonly dir: string } => {
  const at = path.lastIndexOf("/");
  return at < 0 ? { name: path, dir: "" } : { name: path.slice(at + 1), dir: path.slice(0, at) };
};

/**
 * Quick open (file editor §3.1): a fuzzy search over the file paths of every root of the selected workspace. The host
 * ranks; this only shows its answer, in its order. Enter opens the file in the session's File slot, Ctrl or Cmd with
 * Enter (or a modified click) opens it beside the current slot.
 */
export function QuickOpen({ open, onOpenChange, selection, onOpenFile, modLabel }: QuickOpenProps) {
  const [query, setQuery] = useState("");
  const [active, setActive] = useState("");
  const settled = useSettled(query, SEARCH_DELAY_MS);
  const workspaceId = selection.workspaceId ?? "";
  const search = useWorkspaceFileSearch(workspaceId, settled.trim(), open);
  const roots = useWorkspaceRoots(workspaceId === "" || !open ? [] : [workspaceId])[workspaceId];
  const { data: sessions = [] } = useVendorSessions();
  const sessionRoot = sessions.find((s) => s.sessionId === selection.sessionId)?.rootName;
  const files = search.data?.files ?? [];
  const multipleRoots = new Set(files.map((f) => f.rootName)).size > 1;

  // The first result is highlighted whenever the answer changes: the list is controlled, so cmdk would otherwise keep a
  // highlight on a value that is no longer in it.
  const firstValue = files[0] ? itemValue(0, files[0]) : "";
  useEffect(() => setActive(firstValue), [firstValue]);

  // A palette opens empty each time.
  useEffect(() => {
    if (open) return;
    setQuery("");
    setActive("");
  }, [open]);

  const openValue = (value: string, side: boolean) => {
    const file = files[valueIndex(value)];
    if (!file || selection.sessionId === undefined || selection.workspaceId === undefined) return;
    const rootPath = roots?.status === "ready" ? roots.roots.find((r) => r.name === file.rootName)?.path : undefined;
    onOpenFile({ sessionId: selection.sessionId, workspaceId: selection.workspaceId, path: tabPathFor(file, sessionRoot, rootPath), side });
    onOpenChange(false);
  };

  const noSession = selection.sessionId === undefined;
  return (
    <CommandDialog open={open} onOpenChange={onOpenChange} title="Quick open" description="Search the files of the selected workspace by path.">
      <Command
        shouldFilter={false}
        value={active}
        onValueChange={setActive}
        data-part="quick-open"
        className="rounded-none bg-transparent p-0"
        onKeyDown={(event) => {
          if (event.key === "Enter" && (event.ctrlKey || event.metaKey) && !event.nativeEvent.isComposing) {
            event.preventDefault();
            openValue(active, true);
          }
        }}
      >
        <CommandInput autoFocus value={query} onValueChange={setQuery} placeholder="Search files by path" aria-label="Search files by path" />
        <CommandList className="max-h-80" aria-label="Files">
          {workspaceId === "" ? (
            <div className="px-3 py-6 text-center text-small text-fg-muted">Select a workspace to search its files.</div>
          ) : search.error ? (
            <div role="alert" className="px-3 py-6 text-center text-small text-status-danger">
              Could not search the files of this workspace.
            </div>
          ) : search.isLoading ? (
            <div role="status" className="px-3 py-6 text-center text-small text-fg-muted">
              Searching…
            </div>
          ) : (
            <>
              <CommandEmpty>No file matches.</CommandEmpty>
              {files.map((file, index) => {
                const { name, dir } = splitPath(file.path);
                const value = itemValue(index, file);
                return (
                  <CommandItem
                    key={value}
                    value={value}
                    data-part="quick-open-item"
                    onSelect={() => openValue(value, false)}
                    onClick={(event) => {
                      if (event.ctrlKey || event.metaKey) {
                        event.preventDefault();
                        openValue(value, true);
                      }
                    }}
                    className="gap-2"
                  >
                    <FileTypeIcon name={file.path} size="sm" />
                    <span className="shrink-0 text-body text-fg">{name}</span>
                    <span className="min-w-0 flex-1 truncate text-caption text-fg-muted">{dir}</span>
                    {multipleRoots ? <span className="shrink-0 text-caption text-fg-subtle">{file.rootName}</span> : null}
                  </CommandItem>
                );
              })}
            </>
          )}
        </CommandList>
        <div
          data-part="quick-open-footer"
          className="flex items-center justify-between gap-2 border-t border-border-subtle px-3 py-2 text-caption text-fg-muted"
        >
          {noSession ? (
            <span>Select a session to open files in its File slot.</span>
          ) : (
            <span className="flex items-center gap-1">
              <Kbd>Enter</Kbd> open <Kbd>{modLabel}+Enter</Kbd> open to the side
            </span>
          )}
          {search.data?.truncated ? <span>Some files are not indexed.</span> : null}
        </div>
      </Command>
    </CommandDialog>
  );
}
