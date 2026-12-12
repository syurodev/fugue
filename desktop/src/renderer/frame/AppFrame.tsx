import "./frame.css";
import { type ReactNode, useCallback, useEffect, useEffectEvent, useMemo, useReducer, useRef, useState } from "react";
import { AppShell, applyThemeMode, type ThemeMode, TooltipProvider } from "../../kit";
import { formatShortcut } from "../../shared/formatShortcut";
import type { MenuCommand } from "../../shared/menuCommands";
import type { WindowControlsBridge, WindowPlatform } from "../../shared/windowControls";
import type { FilesSelection, OpenFileRequest } from "../modules/registry";
import { FILES_RAIL, SLOT_MODULES } from "../modules/registry";
import { allUnsaved, createSlotShortcutRegistry, type NewPaneInput, subscribeUnsaved, unsavedOfSlot, unsavedTotal } from "../slot";
import type { FrameData } from "./frameData";
import { LeftRail } from "./LeftRail";
import { PlatformContext } from "./platformShortcut";
import { isQuickOpenKey } from "./quickOpenKey";
import { Sidebar } from "./Sidebar";
import { SlotGrid } from "./SlotGrid";
import { EMPTY_SIDEBAR_PREFS, markSeen, type SidebarPrefs, toggleCollapsed, toggleFold } from "./sessionListModel";
import { createInitialSlotGrid, detectPreset, findSlotPosition, listSlots, memoryOpenAction, type SlotGridAction, slotGridReducer } from "./slotGridModel";
import { runSlotGridTransition } from "./slotMotion";
import { TitleBar } from "./TitleBar";
import type { CompanionSection, RailSection, SessionItem, SlotGridState, SlotPreset, WorkspaceItem } from "./types";
import { type UnsavedAsk, UnsavedDialog } from "./UnsavedDialog";
import { useWindowActive } from "./useWindowActive";

export interface AppFrameProps {
  readonly initialTheme?: ThemeMode;
  readonly platformOverride?: WindowPlatform;
  readonly initialPreset?: Exclude<SlotPreset, "custom">;
  /** What the frame shows: workspaces, sessions and the first panes. */
  readonly data: FrameData;
  /** The grid to start from (a restored layout). It wins over `initialPreset` and the data's first panes. */
  readonly initialGrid?: SlotGridState;
  /** Called with the grid after every change, and once with the starting grid. */
  readonly onGridChange?: (state: SlotGridState) => void;
  /** The sidebar's remembered folds (a restored layout's). */
  readonly initialSidebar?: SidebarPrefs;
  /** Called with the sidebar's folds after every change. */
  readonly onSidebarChange?: (prefs: SidebarPrefs) => void;
  readonly connectionLabel?: string;
  readonly connectionStatus?: "info" | "success" | "warning" | "danger";
  readonly statusBanner?: ReactNode;
  readonly windowControlsOverride?: WindowControlsBridge;
  /** Programmatic request to open a companion section (e.g. from window failure banners). */
  readonly requestedSection?: { readonly section: CompanionSection; readonly nonce: number };
}

const OVERLAY_SELECTOR = '[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]';

/** A dialog, menu, popover or select is open: it owns the keyboard. */
function isOverlayOpen(): boolean {
  return document.querySelector(OVERLAY_SELECTOR) !== null;
}

function resolvePlatform(override?: WindowPlatform, bridge?: WindowControlsBridge): WindowPlatform {
  if (override) return override;
  if (bridge) return bridge.platform;
  if (typeof navigator !== "undefined" && /Mac/i.test(navigator.platform)) {
    return "darwin";
  }
  return "linux";
}

function pendingRequestsLabel(count: number): string {
  return count === 1 ? "1 pending request" : `${count} pending requests`;
}

function companionPaneForSection(section: CompanionSection, pendingCount: number, activeWorkspaceId?: string): NewPaneInput {
  switch (section) {
    case "workitems":
      return { kind: "workitems", title: "Tasks" };
    case "inbox":
      return { kind: "inbox", title: "Approvals Inbox", subtitle: pendingRequestsLabel(pendingCount) };
    case "tasks":
      return { kind: "tasks", title: "Teams" };
    case "accounts":
      return { kind: "accounts", title: "Accounts & Quota" };
    case "vault":
      return { kind: "vault", title: "Vault & Secrets", ...(activeWorkspaceId ? { workspaceId: activeWorkspaceId } : {}) };
    case "ssh":
      return { kind: "ssh", title: "SSH configurations", ...(activeWorkspaceId ? { workspaceId: activeWorkspaceId } : {}) };
    case "settings":
      return { kind: "settings", title: "Settings", subtitle: "Desktop preferences" };
  }
}

function resolveActiveWorkspaceId(gridState: SlotGridState, workspaces: readonly WorkspaceItem[]): string | undefined {
  const slots = listSlots(gridState);
  const active = slots.find((slot) => slot.pane.id === gridState.activeSlotId);
  if (active?.pane.workspaceId) return active.pane.workspaceId;
  return slots.find((slot) => slot.pane.workspaceId)?.pane.workspaceId ?? workspaces[0]?.id;
}

/**
 * The grid as the slots show it: a session slot takes its title and subtitle
 * from the session list, so a restored slot, a draft that just started and a
 * session that changed all read the current record.
 */
function withSessionTitles(state: SlotGridState, sessions: readonly SessionItem[], workspaces: readonly WorkspaceItem[]): SlotGridState {
  const pendingLabel = pendingRequestsLabel(sessions.reduce((sum, s) => sum + (s.pendingCount ?? 0), 0));
  const byId = new Map(sessions.map((s) => [s.id, s]));
  const workspaceName = new Map(workspaces.map((w) => [w.id, w.name]));
  let changed = false;
  const columns = state.columns.map((col) => ({
    ...col,
    slots: col.slots.map((pane) => {
      if (pane.kind === "inbox") {
        // The subtitle saved with the pane is the count at open time; it follows the live count.
        if (pane.subtitle === pendingLabel) return pane;
        changed = true;
        return { ...pane, subtitle: pendingLabel };
      }
      if (pane.kind !== "session") return pane;
      if (pane.sessionId === undefined) {
        const lockedName = pane.workspaceId ? workspaceName.get(pane.workspaceId) : undefined;
        if (lockedName === undefined || pane.subtitle === lockedName) return pane;
        changed = true;
        return { ...pane, subtitle: lockedName };
      }
      const session = byId.get(pane.sessionId);
      if (!session) return pane;
      const subtitle = workspaceName.get(session.workspaceId) ?? session.vendor;
      if (pane.title === session.title && pane.subtitle === subtitle && pane.workspaceId === session.workspaceId) return pane;
      changed = true;
      return { ...pane, title: session.title, subtitle, workspaceId: session.workspaceId };
    }),
  }));
  return changed ? { ...state, columns } : state;
}

export function AppFrame({
  initialTheme = "light",
  platformOverride,
  initialPreset = "2-up",
  data,
  initialGrid,
  onGridChange,
  initialSidebar,
  onSidebarChange,
  connectionLabel,
  connectionStatus,
  statusBanner,
  windowControlsOverride,
  requestedSection,
}: AppFrameProps) {
  const bridge = windowControlsOverride ?? (typeof window !== "undefined" ? (window.fugue?.windowControls ?? window.windowControls) : undefined);
  const platform = resolvePlatform(platformOverride, bridge);
  const { workspaces, sessions, initialPanes, fillPanes } = data;

  const theme = initialTheme;
  const windowActive = useWindowActive();
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false);
  const [activeSection, setActiveSection] = useState<RailSection>("sessions");
  const [isMaximized, setIsMaximized] = useState(false);
  const shortcuts = useMemo(() => createSlotShortcutRegistry(), []);
  const [gridState, rawDispatch] = useReducer(
    slotGridReducer,
    { initialPreset, initialPanes, initialGrid },
    (arg) => arg.initialGrid ?? createInitialSlotGrid(arg.initialPreset, arg.initialPanes),
  );
  const applyAction = useCallback((action: SlotGridAction) => {
    // focus_slot changes no layout. drop_slot starts its own transition in useSlotDrag so the
    // drag-transform cleanup lands inside the same update callback as the commit.
    if (action.type === "focus_slot" || action.type === "drop_slot") {
      rawDispatch(action);
      return;
    }
    runSlotGridTransition(() => rawDispatch(action));
  }, []);
  // Closing a slot that holds unsaved editor buffers asks first (FE-07); the window's own close asks the same question below.
  const [unsavedAsk, setUnsavedAsk] = useState<UnsavedAsk | null>(null);
  const dispatch = useCallback(
    (action: SlotGridAction) => {
      const source = action.type === "close_slot" ? unsavedOfSlot(action.slotId) : undefined;
      if (source) setUnsavedAsk({ title: "Close this slot?", names: source.names(), saveAll: source.saveAll, proceed: () => applyAction(action) });
      else applyAction(action);
    },
    [applyAction],
  );
  useEffect(() => {
    const bridge = window.fugue;
    const report = () => bridge?.setUnsavedCount?.(unsavedTotal());
    // A page that has just loaded holds no buffers: say so, so a count left by the page before it (a reload) cannot block the close.
    report();
    const stopCount = subscribeUnsaved(report);
    const stopAsk = bridge?.onCloseRequested?.(() => {
      const all = allUnsaved();
      if (all.names.length === 0) bridge.resolveClose?.(true);
      else
        setUnsavedAsk({
          title: "Close the window?",
          names: all.names,
          saveAll: all.saveAll,
          proceed: () => bridge.resolveClose?.(true),
          cancel: () => bridge.resolveClose?.(false),
        });
    });
    return () => {
      stopCount();
      stopAsk?.();
    };
  }, []);
  const gridChanged = useEffectEvent((state: SlotGridState) => onGridChange?.(state));
  useEffect(() => {
    gridChanged(gridState);
  }, [gridState]);
  const [sidebarPrefs, setSidebarPrefs] = useState<SidebarPrefs>(initialSidebar ?? EMPTY_SIDEBAR_PREFS);
  const sidebarChanged = useEffectEvent((prefs: SidebarPrefs) => {
    if (prefs !== (initialSidebar ?? EMPTY_SIDEBAR_PREFS)) onSidebarChange?.(prefs);
  });
  useEffect(() => {
    sidebarChanged(sidebarPrefs);
  }, [sidebarPrefs]);
  // The sessions a slot shows stay visible in the sidebar, and being open in a slot counts as opened once.
  const slottedSessionIds = useMemo(
    () => listSlots(gridState).flatMap((p) => (p.pane.kind === "session" && p.pane.sessionId !== undefined ? [p.pane.sessionId] : [])),
    [gridState],
  );
  useEffect(() => {
    const errored = new Set(sessions.filter((s) => s.closedByError).map((s) => s.id));
    setSidebarPrefs((prefs) =>
      markSeen(
        prefs,
        slottedSessionIds.filter((id) => errored.has(id)),
      ),
    );
  }, [slottedSessionIds, sessions]);
  const handleToggleFold = useCallback((workspaceId: string) => setSidebarPrefs((prefs) => toggleFold(prefs, workspaceId)), []);
  const handleToggleGroup = useCallback((groupKey: string) => setSidebarPrefs((prefs) => toggleCollapsed(prefs, groupKey)), []);
  const viewState = useMemo(() => withSessionTitles(gridState, sessions, workspaces), [gridState, sessions, workspaces]);
  const pendingInboxCount = useMemo(() => sessions.reduce((sum, s) => sum + (s.pendingCount ?? 0), 0), [sessions]);

  useEffect(() => {
    applyThemeMode(theme);
  }, [theme]);

  useEffect(() => {
    if (!bridge) return;
    let active = true;
    void bridge.isMaximized().then((max) => {
      if (active) setIsMaximized(max);
    });
    const unsubscribe = bridge.onMaximizedChange((max) => {
      if (active) setIsMaximized(max);
    });
    return () => {
      active = false;
      unsubscribe();
    };
  }, [bridge]);

  const toggleSidebar = useCallback(() => {
    setSidebarCollapsed((prev) => !prev);
  }, []);

  const handleNewWindow = useCallback(() => {
    void bridge?.newWindow();
  }, [bridge]);

  const handleSelectSection = useCallback(
    (section: RailSection) => {
      if (section === "sessions" || section === "files") {
        if (activeSection === section) {
          setSidebarCollapsed((collapsed) => !collapsed);
        } else {
          setActiveSection(section);
          setSidebarCollapsed(false);
        }
        return;
      }
      setActiveSection(section);
      const activeWorkspaceId = resolveActiveWorkspaceId(gridState, workspaces);
      dispatch({ type: "open_companion", pane: companionPaneForSection(section, pendingInboxCount, activeWorkspaceId) });
    },
    [activeSection, dispatch, pendingInboxCount, gridState, workspaces],
  );

  const openRequestedSection = useEffectEvent((section: CompanionSection) => {
    handleSelectSection(section);
  });

  useEffect(() => {
    if (requestedSection) openRequestedSection(requestedSection.section);
  }, [requestedSection]);

  const handleSelectSession = useCallback(
    (session: SessionItem, options: { readonly newSlot: boolean }) => {
      const ws = workspaces.find((w) => w.id === session.workspaceId);
      const pane: NewPaneInput = {
        kind: "session",
        title: session.title,
        subtitle: ws?.name ?? session.vendor,
        sessionId: session.id,
        workspaceId: session.workspaceId,
      };
      setActiveSection("sessions");
      const open = listSlots(gridState).some((p) => p.pane.kind === "session" && p.pane.sessionId === session.id);
      // A session that is open is only focused, in whichever way it was asked for.
      if (options.newSlot && !open) dispatch({ type: "split_slot", slotId: gridState.activeSlotId, direction: "right", pane });
      else dispatch({ type: "open_in_slot", pane });
    },
    [dispatch, workspaces, gridState],
  );

  /** The workspace's Memory slot: focused when open, else opened beside the main slot. */
  const handleOpenMemory = useCallback(
    (workspace: WorkspaceItem) => {
      dispatch(memoryOpenAction(gridState, { kind: "memory", title: `Memory · ${workspace.name}`, subtitle: workspace.name, workspaceId: workspace.id }));
    },
    [dispatch, gridState],
  );

  const activePaneNow = useMemo(() => findSlotPosition(gridState, gridState.activeSlotId)?.pane, [gridState]);
  /**
   * Where files open (FUG-267): the File slot of the session in the active slot (a session slot or its File slot),
   * else of the first session open in a slot. The workspace is that session's, else the active slot's, else the first.
   */
  const filesSelection = useMemo<FilesSelection>(() => {
    const sessionId = activePaneNow?.sessionId ?? slottedSessionIds[0];
    const workspaceId = sessions.find((s) => s.id === sessionId)?.workspaceId ?? activePaneNow?.workspaceId ?? workspaces[0]?.id;
    return { ...(sessionId ? { sessionId } : {}), ...(workspaceId ? { workspaceId } : {}) };
  }, [activePaneNow, slottedSessionIds, sessions, workspaces]);

  /** Opens a file as a tab of the session's File slot; beside the current slot when `side`, else beside the session. */
  const handleOpenFile = useCallback(
    (request: OpenFileRequest) => {
      const origin = request.side ? undefined : listSlots(gridState).find((p) => p.pane.kind === "session" && p.pane.sessionId === request.sessionId);
      dispatch({
        type: "open_beside",
        slotId: origin?.pane.id ?? gridState.activeSlotId,
        pane: {
          kind: "file",
          title: "File",
          sessionId: request.sessionId,
          workspaceId: request.workspaceId,
          files: [{ path: request.path }],
          activeFile: request.path,
        },
      });
    },
    [dispatch, gridState],
  );
  const [quickOpenOpen, setQuickOpenOpen] = useState(false);

  const draftCount = useRef(0);

  /** A draft session: no RPC until its first send. From a workspace row the workspace is locked. */
  const handleNewSession = useCallback(
    (workspaceId?: string) => {
      const ws = workspaces.find((w) => w.id === workspaceId);
      setActiveSection("sessions");
      draftCount.current += 1;
      dispatch({
        type: "open_in_slot",
        pane: { kind: "session", title: "New session", subtitle: ws?.name, draftNonce: draftCount.current, ...(ws ? { workspaceId: ws.id } : {}) },
      });
    },
    [dispatch, workspaces],
  );

  const runMenuCommand = useEffectEvent((command: MenuCommand) => {
    switch (command.type) {
      case "new-session":
        handleNewSession();
        return;
      case "close-slot":
        if (listSlots(gridState).length > 1) dispatch({ type: "close_slot", slotId: gridState.activeSlotId });
        return;
      case "open-settings":
        handleSelectSection("settings");
        return;
      case "toggle-sidebar":
        toggleSidebar();
        return;
      case "layout-preset":
        dispatch({ type: "apply_preset", preset: command.preset, fillWith: [...fillPanes] });
        return;
    }
  });

  const menuCommands = typeof window !== "undefined" ? window.fugue?.menuCommands : undefined;
  useEffect(() => menuCommands?.onCommand(runMenuCommand), [menuCommands]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing) return;
      const mod = event.metaKey || event.ctrlKey;
      const lower = event.key.toLowerCase();
      const overlayOpen = isOverlayOpen();

      // Quick open owns Ctrl/Cmd+P; the browser's print dialog never opens in its place.
      if (isQuickOpenKey(event, platform)) {
        event.preventDefault();
        if (!overlayOpen) setQuickOpenOpen(true);
        return;
      }

      // Global keys win over slot shortcuts. While an overlay is open none of them run.
      if (mod && !overlayOpen) {
        if (lower === "b" && !event.shiftKey && !event.altKey) {
          event.preventDefault();
          toggleSidebar();
          return;
        }
        if (lower === "n" && event.shiftKey && !event.altKey) {
          event.preventDefault();
          handleNewWindow();
          return;
        }
        if (event.key === "Enter" && event.shiftKey && !event.altKey) {
          event.preventDefault();
          dispatch({ type: "toggle_maximize", slotId: gridState.activeSlotId });
          return;
        }
        if (!event.shiftKey && !event.altKey && (event.key === "1" || event.key === "2" || event.key === "3" || event.key === "4")) {
          event.preventDefault();
          dispatch({ type: "focus_index", index: Number(event.key) - 1 });
          return;
        }
      }
      shortcuts.dispatch(event, { activeSlotId: gridState.activeSlotId, overlayOpen });
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [dispatch, gridState.activeSlotId, handleNewWindow, platform, shortcuts, toggleSidebar]);

  const activePane = useMemo(() => findSlotPosition(viewState, viewState.activeSlotId)?.pane, [viewState]);
  const contextTitle = activePane?.subtitle ? `${activePane.subtitle} / ${activePane.title}` : (activePane?.title ?? "Fugue");
  const activePreset = detectPreset(gridState);

  return (
    <PlatformContext value={platform}>
      <TooltipProvider>
        <AppShell
          titleBar={
            <TitleBar
              platform={platform}
              contextTitle={contextTitle}
              sidebarCollapsed={sidebarCollapsed}
              activePreset={activePreset}
              isMaximized={isMaximized}
              windowActive={windowActive}
              connectionLabel={connectionLabel}
              connectionStatus={connectionStatus}
              onToggleSidebar={toggleSidebar}
              onSelectPreset={(preset) => dispatch({ type: "apply_preset", preset, fillWith: [...fillPanes] })}
              onNewWindow={handleNewWindow}
              onMinimize={() => void bridge?.minimize()}
              onToggleMaximize={() => void bridge?.toggleMaximize()}
              onClose={() => void bridge?.close()}
            />
          }
          banner={statusBanner}
          rail={
            <LeftRail
              activeSection={activeSection}
              sidebarCollapsed={sidebarCollapsed}
              pendingInboxCount={pendingInboxCount}
              onSelectSection={handleSelectSection}
            />
          }
          sidebarCollapsed={sidebarCollapsed}
          sidebar={
            activeSection === "workitems" && SLOT_MODULES.workitems.Sidebar ? (
              <SLOT_MODULES.workitems.Sidebar />
            ) : activeSection === "files" ? (
              <FILES_RAIL.Sidebar
                workspaces={workspaces}
                selection={filesSelection}
                onOpenFile={handleOpenFile}
                onQuickOpen={() => setQuickOpenOpen(true)}
                quickOpenShortcut={formatShortcut(platform, { mod: true, key: "P" })}
              />
            ) : (
              <Sidebar
                workspaces={workspaces}
                sessions={sessions}
                activeSessionId={activePane?.sessionId}
                pinnedSessionIds={slottedSessionIds}
                foldOpenIds={sidebarPrefs.foldOpen}
                collapsedIds={sidebarPrefs.collapsed}
                onToggleGroup={handleToggleGroup}
                seenSessionIds={sidebarPrefs.seen}
                onToggleFold={handleToggleFold}
                status={data.status}
                workspaceTools={data.workspaceTools}
                onSelectSession={handleSelectSession}
                onNewSession={handleNewSession}
                onOpenMemory={handleOpenMemory}
              />
            )
          }
        >
          <SlotGrid
            state={viewState}
            sessions={sessions}
            shortcuts={shortcuts}
            dispatch={dispatch}
            onNewWindow={handleNewWindow}
            onNewSession={() => handleNewSession()}
          />
        </AppShell>
        <UnsavedDialog ask={unsavedAsk} onDone={() => setUnsavedAsk(null)} />
        {/* Mounted while open, so a frame with no host behind it (a preview) never reads one. */}
        {quickOpenOpen ? (
          <FILES_RAIL.QuickOpen
            open
            onOpenChange={setQuickOpenOpen}
            selection={filesSelection}
            onOpenFile={handleOpenFile}
            modLabel={platform === "darwin" ? "⌘" : "Ctrl"}
          />
        ) : null}
      </TooltipProvider>
    </PlatformContext>
  );
}
