import { FileText, X } from "lucide-react";
import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from "react";
import { Button, cn, Dialog, FileTypeIcon, ShadcnTabs, ShadcnTabsList, ShadcnTabsTrigger, SlotContainer } from "../../../kit";
import { NO_TURN_BASELINE, useRefreshLocalFile, useVendorSessions, useWorkspaceFiles } from "../../data";
import {
  closeFileTab,
  type FileTab,
  mergeFileTabs,
  notifyUnsaved,
  registerUnsaved,
  type SlotProps,
  useSlotActions,
  useSlotChrome,
  useSlotShortcut,
} from "../../slot";
import { EMPTY_NAVIGATION, forget, goBack, goForward, type Navigation, type Place, visit } from "./definitionHistory";
import { type FileNavigation, FileViewer } from "./FileViewer";
import { turnInProgress } from "./fileDiffModel";
import { FileTabController } from "./fileEditController";

const baseName = (path: string): string => path.replace(/\/+$/, "").split("/").pop() || path;

/** How long the caret and scroll of the editor must rest before they go into the layout. */
const VIEW_STATE_DELAY_MS = 700;

interface TabEntry {
  readonly controller: FileTabController;
  /** The path inside the root the host edits and watches; empty until the viewer has read the file. */
  editPath: string;
}

/**
 * The File companion slot (FUG-261, FUG-265): the files a session's transcript pointed at, one tab each, beside the
 * session. The tabs live on the pane, so opening a file that is already open only focuses its tab. Each tab can be turned
 * into the lite editor; the slot keeps the editing state of every tab (a tab with unsaved changes is never dropped),
 * tells the host which files are open, and hears when they change on disk.
 */
export function FileSlot({ pane }: SlotProps) {
  const chrome = useSlotChrome();
  const actions = useSlotActions();
  const { data: sessions = [] } = useVendorSessions();
  const wf = useWorkspaceFiles();
  const refreshLocalFile = useRefreshLocalFile();
  const session = sessions.find((s) => s.sessionId === pane.sessionId);
  const workspaceId = session?.workspaceId ?? pane.workspaceId ?? "";
  const rootName = session?.rootName ?? "";
  const files = useMemo(() => pane.files ?? [], [pane.files]);
  const active = files.find((f) => f.path === pane.activeFile) ?? files.at(-1);
  const [, bump] = useReducer((n: number) => n + 1, 0);
  const [editPaths, setEditPaths] = useState<Readonly<Record<string, string>>>({});
  const [closing, setClosing] = useState<string | null>(null);

  const latest = useRef({ pane, files, workspaceId, rootName, wf, refreshLocalFile, actions });
  latest.current = { pane, files, workspaceId, rootName, wf, refreshLocalFile, actions };
  const entries = useRef(new Map<string, TabEntry>());

  const entryFor = (tab: FileTab): TabEntry => {
    const known = entries.current.get(tab.path);
    if (known) return known;
    const entry: TabEntry = {
      editPath: "",
      controller: new FileTabController(
        {
          read: () => {
            const { wf: host, workspaceId: ws, rootName: root } = latest.current;
            if (!host) return Promise.reject(new Error("no host"));
            return host.editor.read(ws, root, entry.editPath);
          },
          write: (baseVersion, content) => {
            const { wf: host, workspaceId: ws, rootName: root } = latest.current;
            if (!host) return Promise.reject(new Error("no host"));
            return host.editor.write({ workspaceId: ws, rootName: root, path: entry.editPath, baseVersion, content });
          },
          refreshView: () => latest.current.refreshLocalFile(latest.current.workspaceId, latest.current.rootName, tab.path),
          // The copy the host kept of the file from the start of the agent turn that last changed it (the diff's baseline).
          readBaseline: () => {
            const { wf: host, workspaceId: ws, rootName: root, pane: current } = latest.current;
            if (!host || !current.sessionId || entry.editPath === "") return Promise.resolve(NO_TURN_BASELINE);
            return host.editor.readTurnBaseline(current.sessionId, ws, root, entry.editPath);
          },
        },
        { caret: tab.caret ?? 0, scrollTop: tab.scrollTop ?? 0 },
      ),
    };
    entry.controller.subscribe(() => {
      bump();
      notifyUnsaved();
    });
    entries.current.set(tab.path, entry);
    return entry;
  };
  for (const f of files) entryFor(f);

  // The files this window has open, for the host's watcher.
  useEffect(() => {
    if (!wf || workspaceId === "") return;
    const refs = files.flatMap((f) => {
      const editPath = editPaths[f.path] ?? "";
      return editPath === "" ? [] : [{ workspaceId, rootName, path: editPath }];
    });
    wf.openFiles.set(pane.id, refs);
    return () => wf.openFiles.remove(pane.id);
  }, [wf, workspaceId, rootName, files, pane.id, editPaths]);

  // The host takes its copy of a file when a turn ends, so the baselines are asked again whenever the session's turn state moves.
  // The diff says its baseline is from the turn before while the turn runs (FUG-272), and keeps saying so until the new
  // baselines have been read, so the bar does not claim a baseline it does not hold yet.
  const running = turnInProgress(session?.state);
  const turnState = `${session?.state ?? ""}:${session?.activity === "" ? "idle" : "busy"}`;
  const [settling, setSettling] = useState(false);
  const wasRunning = useRef(running);
  useEffect(() => {
    void turnState;
    let live = true;
    const ended = wasRunning.current && !running;
    wasRunning.current = running;
    if (ended) setSettling(true);
    void Promise.all([...entries.current.values()].map((entry) => entry.controller.refreshBaseline())).then(() => {
      if (live && !running) setSettling(false);
    });
    return () => {
      live = false;
    };
  }, [turnState, running]);
  const turnRunning = running || settling;

  // Changes of those files on disk go to the tab that holds the file.
  useEffect(
    () =>
      wf?.watch.subscribe((event) => {
        for (const entry of entries.current.values()) {
          if (event.kind === "resync") entry.controller.recheck();
          else if (
            entry.editPath !== "" &&
            event.change.workspaceId === workspaceId &&
            event.change.rootName === rootName &&
            event.change.path === entry.editPath
          ) {
            entry.controller.onDiskChange(event.change);
            void entry.controller.refreshBaseline();
          }
        }
      }),
    [wf, workspaceId, rootName],
  );

  // Tabs that were closed leave nothing behind.
  useEffect(() => {
    const open = new Set(files.map((f) => f.path));
    for (const path of [...entries.current.keys()]) if (!open.has(path)) entries.current.delete(path);
  }, [files]);

  // Unsaved buffers, for the frame's close questions.
  useEffect(
    () =>
      registerUnsaved(pane.id, {
        names: () => [...entries.current.entries()].filter(([, e]) => e.controller.dirty).map(([path]) => baseName(path)),
        has: (path) => entries.current.get(path)?.controller.dirty ?? false,
        saveAll: async () => {
          const results = await Promise.all([...entries.current.values()].filter((e) => e.controller.dirty).map((e) => e.controller.save()));
          return results.every((r) => r === "saved");
        },
      }),
    [pane.id],
  );

  // Caret and scroll of the editors go into the layout (never the text): after they rest, and when the tab changes.
  const withViewState = useCallback((): { readonly files: readonly FileTab[]; readonly changed: boolean } => {
    let changed = false;
    const next = latest.current.files.map((f) => {
      const entry = entries.current.get(f.path);
      if (entry?.controller.getSnapshot().phase !== "edit") return f;
      const view = entry.controller.viewState();
      if (view.caret === (f.caret ?? 0) && Math.abs(view.scrollTop - (f.scrollTop ?? 0)) < 1) return f;
      changed = true;
      return { ...f, caret: view.caret, scrollTop: Math.round(view.scrollTop) };
    });
    return { files: next, changed };
  }, []);
  const persist = useCallback(() => {
    const { files: next, changed } = withViewState();
    if (changed) latest.current.actions.openInThisSlot({ ...latest.current.pane, files: next });
  }, [withViewState]);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const onViewChange = useCallback(() => {
    if (timer.current !== null) clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      timer.current = null;
      persist();
    }, VIEW_STATE_DELAY_MS);
  }, [persist]);
  useEffect(
    () => () => {
      if (timer.current !== null) clearTimeout(timer.current);
    },
    [],
  );

  // Go to definition: where the user jumped from, for Back and Forward (file editor §6).
  const history = useRef<Navigation>(EMPTY_NAVIGATION);
  const openPlace = (place: Place) => {
    const merged = mergeFileTabs(
      withViewState().files,
      [{ path: place.path, line: place.line, column: place.column, jump: (latest.current.files.find((f) => f.path === place.path)?.jump ?? 0) + 1 }],
      (path) => entries.current.get(path)?.controller.dirty ?? false,
    );
    history.current = forget(history.current, new Set(merged.files.map((f) => f.path)));
    actions.openInThisSlot({ ...pane, files: merged.files, activeFile: merged.active });
  };
  const here = (): Place => ({ path: active?.path ?? "", line: active?.line ?? 1, column: active?.column ?? 1 });
  const navigation: FileNavigation = {
    jump: (from, to) => {
      history.current = visit(history.current, from);
      openPlace(to);
    },
    canBack: history.current.back.length > 0,
    canForward: history.current.forward.length > 0,
    back: () => {
      const step = goBack(history.current, here());
      if (!step) return;
      history.current = step.history;
      openPlace(step.to);
    },
    forward: () => {
      const step = goForward(history.current, here());
      if (!step) return;
      history.current = step.history;
      openPlace(step.to);
    },
  };
  // Alt+Left and Alt+Right (Linux, Windows); on macOS Alt is word movement, so Ctrl+- and Ctrl+Shift+- (file editor §6).
  const mac = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform);
  useSlotShortcut(
    mac ? "ctrl+-" : "alt+arrowleft",
    (event) => {
      event.preventDefault();
      navigation.back();
    },
    { inTextInput: true },
  );
  useSlotShortcut(
    mac ? "ctrl+shift+_" : "alt+arrowright",
    (event) => {
      event.preventDefault();
      navigation.forward();
    },
    { inTextInput: true },
  );

  const select = (path: string) => actions.openInThisSlot({ ...pane, files: withViewState().files, activeFile: path });
  const remove = (path: string) => {
    const next = closeFileTab(files, active?.path, path);
    if (next.files.length === 0 && actions.canClose) actions.close();
    else actions.openInThisSlot({ ...pane, files: next.files, activeFile: next.active });
  };
  const requestClose = (path: string) => {
    if (entries.current.get(path)?.controller.dirty) setClosing(path);
    else remove(path);
  };
  const closingEntry = closing === null ? undefined : entries.current.get(closing);

  // The tab strip scrolls without a bar (like the Team board's tabs): the wheel moves it sideways, and the active tab is kept in view.
  const strip = useRef<HTMLDivElement>(null);
  const hasTabs = active !== undefined;
  useEffect(() => {
    void hasTabs;
    const el = strip.current;
    if (!el) return;
    const onWheel = (event: WheelEvent) => {
      // A trackpad already sends deltaX; a wheel sends deltaY only, which a strip with nothing to scroll vertically turns sideways.
      if (event.deltaX !== 0 || event.deltaY === 0 || el.scrollWidth <= el.clientWidth) return;
      el.scrollLeft += event.deltaMode === WheelEvent.DOM_DELTA_LINE ? event.deltaY * 16 : event.deltaY;
      event.preventDefault();
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [hasTabs]);
  const activePath = active?.path;
  const tabCount = files.length;
  useEffect(() => {
    void activePath;
    void tabCount;
    const el = strip.current;
    const tab = el?.querySelector<HTMLElement>('[data-part="file-tab"][data-selected]');
    if (!el || !tab) return;
    const box = el.getBoundingClientRect();
    const at = tab.getBoundingClientRect();
    if (at.left < box.left) el.scrollLeft -= box.left - at.left;
    else if (at.right > box.right) el.scrollLeft += at.right - box.right;
  }, [activePath, tabCount]);

  const tabsNode = active ? (
    <ShadcnTabs value={active.path} onValueChange={(v) => typeof v === "string" && select(v)} className="max-w-[65%] min-w-0 flex-none gap-0">
      <ShadcnTabsList
        ref={strip}
        variant="line"
        aria-label="Open files"
        data-part="file-tabs"
        className="h-9 w-full justify-start gap-0 overflow-x-auto overflow-y-hidden overscroll-x-contain rounded-none p-0 group-data-[orientation=horizontal]/tabs:h-9 [scrollbar-width:none]"
      >
        {files.map((f) => {
          const dirty = entries.current.get(f.path)?.controller.dirty ?? false;
          return (
            <div
              key={f.path}
              data-part="file-tab"
              data-modified={dirty || undefined}
              data-selected={f.path === active.path || undefined}
              className="group/file-tab relative flex max-w-full shrink-0 items-center"
            >
              <ShadcnTabsTrigger
                value={f.path}
                title={f.path}
                className={cn("h-9 min-w-0 flex-initial gap-xs rounded-none ps-md pe-7 text-small group-data-[orientation=horizontal]/tabs:after:bottom-0")}
              >
                <FileTypeIcon name={f.path} size="xs" />
                <span className="max-w-[14rem] min-w-0 truncate">{baseName(f.path)}</span>
                {dirty ? (
                  <span data-part="modified-dot" role="img" aria-label="Unsaved changes" className="size-1.5 shrink-0 rounded-full bg-status-warning" />
                ) : null}
              </ShadcnTabsTrigger>
              <button
                type="button"
                aria-label={`Close ${baseName(f.path)}`}
                onClick={() => requestClose(f.path)}
                className="kit-focus-ring absolute end-1 z-sticky flex size-5 cursor-pointer items-center justify-center rounded-sm text-icon-muted hover:bg-hover-wash hover:text-fg"
              >
                <X className="size-3" strokeWidth={1.75} aria-hidden />
              </button>
            </div>
          );
        })}
      </ShadcnTabsList>
    </ShadcnTabs>
  ) : null;

  return (
    <SlotContainer
      chrome={chrome}
      layout="flush"
      scroll="virtual"
      empty={files.length === 0}
      emptyProps={{
        icon: <FileText className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
        title: "No file open",
        description: "Click a file in the transcript to read it here.",
      }}
    >
      {active ? (
        <>
          <FileViewer
            tabs={tabsNode}
            workspaceId={workspaceId}
            rootName={rootName}
            tab={active}
            navigation={navigation}
            turnRunning={turnRunning}
            editing={{
              controller: entryFor(active).controller,
              available: wf !== undefined,
              onResolved: (editPath) => {
                const entry = entries.current.get(active.path);
                if (entry && entry.editPath !== editPath) {
                  entry.editPath = editPath;
                  setEditPaths((known) => ({ ...known, [active.path]: editPath }));
                  void entry.controller.refreshBaseline();
                }
              },
              onViewChange,
            }}
          />
        </>
      ) : null}
      <Dialog
        open={closing !== null}
        onOpenChange={(open) => {
          if (!open) setClosing(null);
        }}
        variant="confirm"
        title={`Save changes to ${closing === null ? "" : baseName(closing)}?`}
        description="Your changes are only in this window. They are lost if you close the tab without saving."
        footer={
          <>
            <Button variant="secondary" onClick={() => setClosing(null)}>
              Cancel
            </Button>
            <Button
              variant="danger"
              onClick={() => {
                const path = closing;
                setClosing(null);
                if (path !== null) remove(path);
              }}
            >
              Discard
            </Button>
            <Button
              variant="primary"
              onClick={() => {
                const path = closing;
                void (closingEntry?.controller.save() ?? Promise.resolve("idle")).then((outcome) => {
                  if (outcome !== "saved") return;
                  setClosing(null);
                  if (path !== null) remove(path);
                });
              }}
            >
              Save
            </Button>
          </>
        }
      />
    </SlotContainer>
  );
}
