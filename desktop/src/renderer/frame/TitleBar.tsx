import { AppWindow, Check, Columns2, Copy, Grid2x2, LayoutGrid, Minus, Moon, PanelLeft, Square, Sun, X } from "lucide-react";
import type { ThemeMode } from "../../kit";
import { Badge, cn, IconButton, Menu, MenuGroup, MenuGroupLabel, MenuItem, MenuSeparator, Tooltip } from "../../kit";
import type { WindowPlatform } from "../../shared/windowControls";
import type { SlotPreset } from "./types";

export interface TitleBarProps {
  readonly platform: WindowPlatform;
  readonly contextTitle: string;
  readonly theme: ThemeMode;
  readonly sidebarCollapsed: boolean;
  readonly activePreset: SlotPreset;
  readonly isMaximized: boolean;
  readonly connectionLabel?: string;
  readonly connectionStatus?: "info" | "success" | "warning" | "danger";
  readonly onToggleTheme: () => void;
  readonly onToggleSidebar: () => void;
  readonly onSelectPreset: (preset: Exclude<SlotPreset, "custom">) => void;
  readonly onNewWindow: () => void;
  readonly onMinimize: () => void;
  readonly onToggleMaximize: () => void;
  readonly onClose: () => void;
}

export interface WindowControlsProps {
  readonly isMaximized: boolean;
  readonly onMinimize: () => void;
  readonly onToggleMaximize: () => void;
  readonly onClose: () => void;
}

/** Minimize, maximize and close for frameless Linux and Windows windows (macOS keeps its traffic lights). */
export function WindowControls({ isMaximized, onMinimize, onToggleMaximize, onClose }: WindowControlsProps) {
  return (
    <>
      <span className="mx-xxs h-[var(--icon-sm)] w-[var(--hairline)] bg-border-subtle" aria-hidden />
      <div data-testid="linux-window-controls" className="flex items-center gap-xxs">
        <IconButton
          size="xs"
          variant="ghost"
          focusWash
          label="Minimize window"
          onClick={onMinimize}
          icon={<Minus className="size-[var(--icon-sm)] text-fg" strokeWidth={1.5} aria-hidden />}
        />
        <IconButton
          size="xs"
          variant="ghost"
          focusWash
          label={isMaximized ? "Restore window" : "Maximize window"}
          onClick={onToggleMaximize}
          icon={
            isMaximized ? (
              <Copy className="size-[var(--icon-xs)] text-fg" strokeWidth={1.5} aria-hidden />
            ) : (
              <Square className="size-[var(--icon-xs)] text-fg" strokeWidth={1.5} aria-hidden />
            )
          }
        />
        <IconButton
          size="xs"
          variant="ghost"
          focusWash
          label="Close window"
          onClick={onClose}
          className="hover:bg-danger-soft-hover hover:text-danger-fg active:bg-danger-soft-pressed"
          icon={<X className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
        />
      </div>
    </>
  );
}

export function TitleBar({
  platform,
  contextTitle,
  theme,
  sidebarCollapsed,
  activePreset,
  isMaximized,
  connectionLabel,
  connectionStatus = "info",
  onToggleTheme,
  onToggleSidebar,
  onSelectPreset,
  onNewWindow,
  onMinimize,
  onToggleMaximize,
  onClose,
}: TitleBarProps) {
  const isMac = platform === "darwin";
  const isDark = theme === "dark";

  const sidebarToggleBtn = (
    <Tooltip content={sidebarCollapsed ? "Show sidebar" : "Hide sidebar"} shortcut="⌘B" side="bottom">
      <IconButton
        size="xs"
        variant="ghost"
        focusWash
        toggled={!sidebarCollapsed}
        label={sidebarCollapsed ? "Show sidebar" : "Hide sidebar"}
        onClick={onToggleSidebar}
        icon={<PanelLeft className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
      />
    </Tooltip>
  );

  return (
    <header
      data-testid="app-titlebar"
      data-platform={platform}
      className={cn("flex h-9 w-full shrink-0 items-center justify-between bg-app-bg select-none", isMac ? "pl-[var(--mac-traffic-inset)] pr-1" : "px-1")}
    >
      <div className="app-no-drag flex min-w-0 items-center gap-1">
        {isMac ? sidebarToggleBtn : <div className="flex w-9 shrink-0 items-center justify-center">{sidebarToggleBtn}</div>}

        <span className="max-w-[260px] truncate text-small font-medium text-fg-muted">{contextTitle}</span>

        {connectionLabel ? (
          <Badge variant="status" status={connectionStatus} className="hidden sm:inline-flex">
            {connectionLabel}
          </Badge>
        ) : null}
      </div>

      {/* Double-click maximizes/restores on frameless Linux/Windows windows; macOS handles native zoom via drag region. */}
      <div
        role="none"
        data-testid="titlebar-drag-region"
        className="app-drag h-full min-w-[48px] flex-1"
        onDoubleClick={!isMac ? onToggleMaximize : undefined}
      />

      <div className="app-no-drag flex shrink-0 items-center gap-xxs">
        <Menu
          align="end"
          side="bottom"
          trigger={
            <IconButton
              size="xs"
              variant="ghost"
              focusWash
              label="Arrange layout"
              icon={<LayoutGrid className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
            />
          }
        >
          <MenuGroup>
            <MenuGroupLabel>Slot grid layout</MenuGroupLabel>
            <MenuItem icon={<Square className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />} onClick={() => onSelectPreset("1-up")}>
              <span className="flex items-center gap-sm">
                <span>1-up (Single)</span>
                {activePreset === "1-up" ? <Check className="size-[var(--icon-xs)] text-fg-muted" aria-hidden /> : null}
              </span>
            </MenuItem>
            <MenuItem icon={<Columns2 className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />} onClick={() => onSelectPreset("2-up")}>
              <span className="flex items-center gap-sm">
                <span>2-up (Split)</span>
                {activePreset === "2-up" ? <Check className="size-[var(--icon-xs)] text-fg-muted" aria-hidden /> : null}
              </span>
            </MenuItem>
            <MenuItem icon={<Grid2x2 className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />} onClick={() => onSelectPreset("2x2")}>
              <span className="flex items-center gap-sm">
                <span>2×2 (Quad)</span>
                {activePreset === "2x2" ? <Check className="size-[var(--icon-xs)] text-fg-muted" aria-hidden /> : null}
              </span>
            </MenuItem>
          </MenuGroup>
          <MenuSeparator />
          <MenuItem shortcut="⌘B" icon={<PanelLeft className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />} onClick={onToggleSidebar}>
            {sidebarCollapsed ? "Show sidebar" : "Hide sidebar"}
          </MenuItem>
          <MenuItem shortcut="⌘⇧N" icon={<AppWindow className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />} onClick={onNewWindow}>
            New window
          </MenuItem>
        </Menu>

        <Tooltip content={isDark ? "Switch to light theme" : "Switch to dark theme"} shortcut="⌘D" side="bottom">
          <IconButton
            size="xs"
            variant="ghost"
            focusWash
            label={isDark ? "Switch to light theme" : "Switch to dark theme"}
            onClick={onToggleTheme}
            icon={
              isDark ? (
                <Sun className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />
              ) : (
                <Moon className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />
              )
            }
          />
        </Tooltip>

        <Tooltip content="New window" shortcut="⌘⇧N" side="bottom">
          <IconButton
            size="xs"
            variant="ghost"
            focusWash
            label="New window"
            onClick={onNewWindow}
            icon={<AppWindow className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
          />
        </Tooltip>

        {!isMac ? <WindowControls isMaximized={isMaximized} onMinimize={onMinimize} onToggleMaximize={onToggleMaximize} onClose={onClose} /> : null}
      </div>
    </header>
  );
}
