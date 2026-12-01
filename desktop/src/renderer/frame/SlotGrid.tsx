import {
  AppWindow,
  ArrowDown,
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  CircleUser,
  Columns2,
  Ellipsis,
  Grid2x2,
  Inbox,
  KeyRound,
  ListTodo,
  Maximize2,
  MessageSquare,
  Minimize2,
  Rows2,
  Settings,
  Square,
  SquareDashed,
  Star,
  X,
} from "lucide-react";
import type { ReactNode } from "react";
import { Badge, cn, IconButton, Menu, MenuGroup, MenuGroupLabel, MenuItem, MenuSeparator, Tooltip } from "../../kit";
import { SlotContent } from "./SlotContent";
import { canMoveSlot, detectPreset, listSlots, type NewPaneInput, type SlotGridAction, slotKindLabel } from "./slotGridModel";
import type { SessionItem, SlotGridState, SlotKind, SlotPane, SlotPreset } from "./types";

export interface SlotGridProps {
  readonly state: SlotGridState;
  readonly sessions: readonly SessionItem[];
  readonly dispatch: (action: SlotGridAction) => void;
  readonly onNewWindow: () => void;
  readonly onNewSession: () => void;
}

function slotIcon(kind: SlotKind): ReactNode {
  const cls = "size-[var(--icon-sm)] shrink-0 text-icon-muted";
  switch (kind) {
    case "session":
      return <MessageSquare className={cls} strokeWidth={1.5} aria-hidden />;
    case "inbox":
      return <Inbox className={cls} strokeWidth={1.5} aria-hidden />;
    case "tasks":
      return <ListTodo className={cls} strokeWidth={1.5} aria-hidden />;
    case "accounts":
      return <CircleUser className={cls} strokeWidth={1.5} aria-hidden />;
    case "vault":
      return <KeyRound className={cls} strokeWidth={1.5} aria-hidden />;
    case "settings":
      return <Settings className={cls} strokeWidth={1.5} aria-hidden />;
    case "empty":
      return <SquareDashed className={cls} strokeWidth={1.5} aria-hidden />;
  }
}

function kindBadgeStatus(kind: SlotKind): { variant: "neutral" | "status"; status?: "info" | "success" | "warning" } {
  switch (kind) {
    case "session":
      return { variant: "status", status: "info" };
    case "inbox":
      return { variant: "status", status: "warning" };
    case "tasks":
      return { variant: "status", status: "success" };
    default:
      return { variant: "neutral" };
  }
}

export function SlotGrid({ state, sessions, dispatch, onNewWindow, onNewSession }: SlotGridProps) {
  const allPositions = listSlots(state);
  const preset = detectPreset(state);

  if (state.maximizedSlotId) {
    const maximized = allPositions.find((p) => p.pane.id === state.maximizedSlotId);
    if (maximized) {
      return (
        <div data-testid="slot-grid" data-preset="maximized" className="flex min-h-0 min-w-0 flex-1">
          <SlotCard
            pane={maximized.pane}
            isActive
            isMain={maximized.colIndex === 0 && maximized.rowIndex === 0}
            isMaximized
            slotCount={allPositions.length}
            state={state}
            preset={preset}
            sessions={sessions}
            dispatch={dispatch}
            onNewWindow={onNewWindow}
            onNewSession={onNewSession}
          />
        </div>
      );
    }
  }

  return (
    <div data-testid="slot-grid" data-preset={preset} className="flex min-h-0 min-w-0 flex-1 gap-xs">
      {state.columns.map((col, colIndex) => (
        <div key={col.id} className={cn("flex min-h-0 min-w-0 flex-col gap-xs", preset === "2-up" && colIndex === 0 ? "flex-[1.25_1_0%]" : "flex-1")}>
          {col.slots.map((pane, rowIndex) => (
            <SlotCard
              key={pane.id}
              pane={pane}
              isActive={pane.id === state.activeSlotId}
              isMain={colIndex === 0 && rowIndex === 0}
              isMaximized={false}
              slotCount={allPositions.length}
              state={state}
              preset={preset}
              sessions={sessions}
              dispatch={dispatch}
              onNewWindow={onNewWindow}
              onNewSession={onNewSession}
            />
          ))}
        </div>
      ))}
    </div>
  );
}

interface SlotCardProps {
  readonly pane: SlotPane;
  readonly isActive: boolean;
  readonly isMain: boolean;
  readonly isMaximized: boolean;
  readonly slotCount: number;
  readonly state: SlotGridState;
  readonly preset: SlotPreset;
  readonly sessions: readonly SessionItem[];
  readonly dispatch: (action: SlotGridAction) => void;
  readonly onNewWindow: () => void;
  readonly onNewSession: () => void;
}

function SlotCard({ pane, isActive, isMain, isMaximized, slotCount, state, preset, sessions, dispatch, onNewWindow, onNewSession }: SlotCardProps) {
  const badgeTone = kindBadgeStatus(pane.kind);
  const canMoveLeft = canMoveSlot(state, pane.id, "left");
  const canMoveRight = canMoveSlot(state, pane.id, "right");
  const canMoveUp = canMoveSlot(state, pane.id, "up");
  const canMoveDown = canMoveSlot(state, pane.id, "down");

  return (
    <section
      aria-label={`${pane.title} slot`}
      data-testid={`slot-${pane.id}`}
      data-slot-active={isActive ? "true" : "false"}
      onMouseDown={() => dispatch({ type: "focus_slot", slotId: pane.id })}
      className={cn(
        "flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-island bg-canvas-bg transition-[box-shadow] duration-[var(--duration-snappy)]",
        isActive ? "ring-[var(--focus-stroke)] ring-inset ring-focus-border" : "ring-1 ring-inset ring-border-subtle",
      )}
    >
      <header className="flex h-[var(--tab-height)] shrink-0 items-center justify-between gap-sm border-b border-border-subtle px-md select-none">
        <div className="flex min-w-0 flex-1 items-center gap-sm">
          {slotIcon(pane.kind)}
          <span className="truncate text-small font-medium text-fg">{pane.title}</span>
          <Badge variant={badgeTone.variant} status={badgeTone.status} className="px-sm py-0 text-caption">
            {slotKindLabel(pane.kind)}
          </Badge>
          {pane.subtitle ? <span className="hidden truncate text-caption text-fg-subtle lg:inline">{pane.subtitle}</span> : null}
        </div>

        <div className="flex shrink-0 items-center gap-xxs">
          <Tooltip content="Split right" side="bottom">
            <IconButton
              size="xs"
              variant="ghost"
              label={`Split ${pane.title} right`}
              onClick={(e) => {
                e.stopPropagation();
                dispatch({ type: "split_slot", slotId: pane.id, direction: "right" });
              }}
              icon={<Columns2 className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
            />
          </Tooltip>

          <Tooltip content={isMaximized ? "Restore grid" : "Maximize slot"} shortcut="⌘⇧↵" side="bottom">
            <IconButton
              size="xs"
              variant="ghost"
              toggled={isMaximized}
              label={isMaximized ? `Restore ${pane.title}` : `Maximize ${pane.title}`}
              onClick={(e) => {
                e.stopPropagation();
                dispatch({ type: "toggle_maximize", slotId: pane.id });
              }}
              icon={
                isMaximized ? (
                  <Minimize2 className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />
                ) : (
                  <Maximize2 className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />
                )
              }
            />
          </Tooltip>

          <Menu
            align="end"
            side="bottom"
            trigger={
              <IconButton
                size="xs"
                variant="ghost"
                label={`Arrange ${pane.title}`}
                icon={<Ellipsis className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
              />
            }
          >
            <MenuGroup>
              <MenuGroupLabel>Move slot</MenuGroupLabel>
              <MenuItem
                disabled={!canMoveLeft}
                icon={<ArrowLeft className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                onClick={() => dispatch({ type: "move_slot", slotId: pane.id, direction: "left" })}
              >
                Move left
              </MenuItem>
              <MenuItem
                disabled={!canMoveRight}
                icon={<ArrowRight className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                onClick={() => dispatch({ type: "move_slot", slotId: pane.id, direction: "right" })}
              >
                Move right
              </MenuItem>
              <MenuItem
                disabled={!canMoveUp}
                icon={<ArrowUp className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                onClick={() => dispatch({ type: "move_slot", slotId: pane.id, direction: "up" })}
              >
                Move up
              </MenuItem>
              <MenuItem
                disabled={!canMoveDown}
                icon={<ArrowDown className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                onClick={() => dispatch({ type: "move_slot", slotId: pane.id, direction: "down" })}
              >
                Move down
              </MenuItem>
            </MenuGroup>

            <MenuSeparator />

            <MenuItem
              shortcut="⌘⇧↵"
              icon={
                isMaximized ? (
                  <Minimize2 className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
                ) : (
                  <Maximize2 className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />
                )
              }
              onClick={() => dispatch({ type: "toggle_maximize", slotId: pane.id })}
            >
              {isMaximized ? "Back to grid" : "Maximize slot"}
            </MenuItem>
            <MenuItem
              icon={<Columns2 className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
              onClick={() => dispatch({ type: "split_slot", slotId: pane.id, direction: "right" })}
            >
              Split right
            </MenuItem>
            <MenuItem
              icon={<Rows2 className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
              onClick={() => dispatch({ type: "split_slot", slotId: pane.id, direction: "down" })}
            >
              Split down
            </MenuItem>
            <MenuItem
              disabled={isMain}
              icon={<Star className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
              onClick={() => dispatch({ type: "make_main", slotId: pane.id })}
            >
              Make main
            </MenuItem>
            <MenuItem icon={<AppWindow className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />} onClick={onNewWindow}>
              Open in new window
            </MenuItem>

            <MenuSeparator />

            <MenuGroup>
              <MenuGroupLabel>Presets</MenuGroupLabel>
              <MenuItem
                icon={<Square className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                onClick={() => dispatch({ type: "apply_preset", preset: "1-up" })}
              >
                {preset === "1-up" ? "1-up (active)" : "1-up"}
              </MenuItem>
              <MenuItem
                icon={<Columns2 className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                onClick={() => dispatch({ type: "apply_preset", preset: "2-up" })}
              >
                {preset === "2-up" ? "2-up (active)" : "2-up"}
              </MenuItem>
              <MenuItem
                icon={<Grid2x2 className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                onClick={() => dispatch({ type: "apply_preset", preset: "2x2" })}
              >
                {preset === "2x2" ? "2×2 (active)" : "2×2"}
              </MenuItem>
            </MenuGroup>
          </Menu>

          <Tooltip content={slotCount > 1 ? "Close slot" : "Clear slot"} side="bottom">
            <IconButton
              size="xs"
              variant="ghost"
              label={slotCount > 1 ? `Close ${pane.title}` : `Clear ${pane.title}`}
              onClick={(e) => {
                e.stopPropagation();
                dispatch({ type: "close_slot", slotId: pane.id });
              }}
              icon={<X className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
            />
          </Tooltip>
        </div>
      </header>

      <div className="flex min-h-0 flex-1 flex-col">
        <SlotContent
          pane={pane}
          sessions={sessions}
          canClose={slotCount > 1}
          onBindPane={(nextPane: NewPaneInput) => dispatch({ type: "open_in_slot", pane: nextPane, targetSlotId: pane.id })}
          onCloseSlot={() => dispatch({ type: "close_slot", slotId: pane.id })}
          onNewSession={onNewSession}
        />
      </div>
    </section>
  );
}
