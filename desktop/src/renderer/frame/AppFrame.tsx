import "./frame.css";
import { type ReactNode, useCallback, useEffect, useMemo, useReducer, useState } from "react";
import { AppShell, applyThemeMode, type ThemeMode, TooltipProvider } from "../../kit";
import type { WindowControlsBridge, WindowPlatform } from "../../shared/windowControls";
import { createSlotShortcutRegistry, type NewPaneInput } from "../slot";
import type { FrameData } from "./frameData";
import { LeftRail } from "./LeftRail";
import { Sidebar } from "./Sidebar";
import { SlotGrid } from "./SlotGrid";
import { createInitialSlotGrid, detectPreset, findSlotPosition, slotGridReducer } from "./slotGridModel";
import { TitleBar } from "./TitleBar";
import type { RailSection, SessionItem, SlotPreset } from "./types";

export interface AppFrameProps {
  readonly initialTheme?: ThemeMode;
  readonly platformOverride?: WindowPlatform;
  readonly initialPreset?: Exclude<SlotPreset, "custom">;
  /** What the frame shows: workspaces, sessions and the first panes. */
  readonly data: FrameData;
  readonly connectionLabel?: string;
  readonly connectionStatus?: "info" | "success" | "warning" | "danger";
  readonly statusBanner?: ReactNode;
  readonly windowControlsOverride?: WindowControlsBridge;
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

function companionPaneForSection(section: Exclude<RailSection, "sessions">): NewPaneInput {
  switch (section) {
    case "inbox":
      return { kind: "inbox", title: "Approvals Inbox", subtitle: "2 pending requests" };
    case "tasks":
      return { kind: "tasks", title: "Workitems & Tasks", subtitle: "Gate E1 queue" };
    case "accounts":
      return { kind: "accounts", title: "Accounts & Quota", subtitle: "3 providers" };
    case "vault":
      return { kind: "vault", title: "Vault & Secrets", subtitle: "Host vault" };
    case "settings":
      return { kind: "settings", title: "Settings", subtitle: "Desktop preferences" };
  }
}

export function AppFrame({
  initialTheme = "light",
  platformOverride,
  initialPreset = "2-up",
  data,
  connectionLabel,
  connectionStatus,
  statusBanner,
  windowControlsOverride,
}: AppFrameProps) {
  const bridge = windowControlsOverride ?? (typeof window !== "undefined" ? (window.fugue?.windowControls ?? window.windowControls) : undefined);
  const platform = resolvePlatform(platformOverride, bridge);
  const { workspaces, initialPanes, fillPanes } = data;

  const [theme, setTheme] = useState<ThemeMode>(initialTheme);
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false);
  const [activeSection, setActiveSection] = useState<RailSection>("sessions");
  const [isMaximized, setIsMaximized] = useState(false);
  const [sessions, setSessions] = useState<readonly SessionItem[]>(data.sessions);
  const [sessionSeq, setSessionSeq] = useState(data.sessions.length + 1);
  const shortcuts = useMemo(() => createSlotShortcutRegistry(), []);
  const [gridState, dispatch] = useReducer(slotGridReducer, { initialPreset, initialPanes }, (arg) =>
    createInitialSlotGrid(arg.initialPreset, arg.initialPanes),
  );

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

  const toggleTheme = useCallback(() => {
    setTheme((prev) => (prev === "dark" ? "light" : "dark"));
  }, []);

  const toggleSidebar = useCallback(() => {
    setSidebarCollapsed((prev) => !prev);
  }, []);

  const handleNewWindow = useCallback(() => {
    void bridge?.newWindow();
  }, [bridge]);

  const handleSelectSection = useCallback((section: RailSection) => {
    if (section === "sessions") {
      setActiveSection((prev) => {
        if (prev === "sessions") {
          setSidebarCollapsed((collapsed) => !collapsed);
        } else {
          setSidebarCollapsed(false);
        }
        return "sessions";
      });
      return;
    }
    setActiveSection(section);
    dispatch({ type: "open_companion", pane: companionPaneForSection(section) });
  }, []);

  const handleSelectSession = useCallback(
    (session: SessionItem) => {
      const ws = workspaces.find((w) => w.id === session.workspaceId);
      setActiveSection("sessions");
      dispatch({
        type: "open_in_slot",
        pane: {
          kind: "session",
          title: session.title,
          subtitle: ws?.name ?? session.vendor,
          sessionId: session.id,
          workspaceId: session.workspaceId,
        },
      });
    },
    [workspaces],
  );

  const handleNewSession = useCallback(
    (workspaceId?: string) => {
      const targetWs = workspaces.find((w) => w.id === workspaceId) ?? workspaces[0];
      if (!targetWs) return;
      const nextId = `sess-new-${sessionSeq}`;
      const newSession: SessionItem = {
        id: nextId,
        workspaceId: targetWs.id,
        title: `New Session #${sessionSeq}`,
        vendor: "claude",
        model: "Claude Sonnet 4",
        status: "ready",
        updatedAt: "Just now",
      };
      setSessionSeq((n) => n + 1);
      setSessions((prev) => [newSession, ...prev]);
      setActiveSection("sessions");
      dispatch({
        type: "open_in_slot",
        pane: {
          kind: "session",
          title: newSession.title,
          subtitle: targetWs.name,
          sessionId: newSession.id,
          workspaceId: targetWs.id,
        },
      });
    },
    [workspaces, sessionSeq],
  );

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing) return;
      const mod = event.metaKey || event.ctrlKey;
      const lower = event.key.toLowerCase();
      const overlayOpen = isOverlayOpen();

      // Global keys win over slot shortcuts. While an overlay is open only the theme toggle (mod+d) still works.
      if (mod && (!overlayOpen || (lower === "d" && !event.shiftKey && !event.altKey))) {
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
        if (lower === "d" && !event.shiftKey && !event.altKey) {
          event.preventDefault();
          toggleTheme();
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
  }, [gridState.activeSlotId, handleNewWindow, shortcuts, toggleSidebar, toggleTheme]);

  const activePane = useMemo(() => findSlotPosition(gridState, gridState.activeSlotId)?.pane, [gridState]);
  const contextTitle = activePane?.subtitle ? `${activePane.subtitle} / ${activePane.title}` : (activePane?.title ?? "Fugue");
  const activePreset = detectPreset(gridState);
  const pendingInboxCount = useMemo(() => sessions.reduce((sum, s) => sum + (s.pendingCount ?? 0), 0), [sessions]);

  return (
    <TooltipProvider>
      <AppShell
        titleBar={
          <TitleBar
            platform={platform}
            contextTitle={contextTitle}
            theme={theme}
            sidebarCollapsed={sidebarCollapsed}
            activePreset={activePreset}
            isMaximized={isMaximized}
            connectionLabel={connectionLabel}
            connectionStatus={connectionStatus}
            onToggleTheme={toggleTheme}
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
            theme={theme}
            onSelectSection={handleSelectSection}
            onToggleTheme={toggleTheme}
            onNewWindow={handleNewWindow}
          />
        }
        sidebar={
          sidebarCollapsed ? null : (
            <Sidebar
              collapsed={sidebarCollapsed}
              workspaces={workspaces}
              sessions={sessions}
              activeSessionId={activePane?.sessionId}
              onCollapse={() => setSidebarCollapsed(true)}
              onSelectSession={handleSelectSession}
              onNewSession={handleNewSession}
            />
          )
        }
      >
        <SlotGrid
          state={gridState}
          sessions={sessions}
          shortcuts={shortcuts}
          dispatch={dispatch}
          onNewWindow={handleNewWindow}
          onNewSession={() => handleNewSession()}
        />
      </AppShell>
    </TooltipProvider>
  );
}
