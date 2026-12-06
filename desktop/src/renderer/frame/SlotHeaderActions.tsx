import { AppWindow, ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Columns2, Ellipsis, Grid2x2, Maximize2, Minimize2, Rows2, Square, Star, X } from "lucide-react";
import { IconButton, Menu, MenuGroup, MenuGroupLabel, MenuItem, MenuSeparator, Tooltip } from "../../kit";
import type { SlotPane } from "../slot";
import { useShortcutLabel } from "./platformShortcut";
import { canMoveSlot, type SlotGridAction } from "./slotGridModel";
import type { SlotGridState, SlotPreset } from "./types";

export interface SlotHeaderActionsProps {
  readonly pane: SlotPane;
  readonly isMain: boolean;
  readonly isMaximized: boolean;
  readonly slotCount: number;
  readonly state: SlotGridState;
  readonly preset: SlotPreset;
  readonly dispatch: (action: SlotGridAction) => void;
  readonly onNewWindow: () => void;
}

/** The frame-owned buttons on every slot header: split, maximize, arrange menu, close. */
export function SlotHeaderActions({ pane, isMain, isMaximized, slotCount, state, preset, dispatch, onNewWindow }: SlotHeaderActionsProps) {
  const shortcut = useShortcutLabel();
  const canMoveLeft = canMoveSlot(state, pane.id, "left");
  const canMoveRight = canMoveSlot(state, pane.id, "right");
  const canMoveUp = canMoveSlot(state, pane.id, "up");
  const canMoveDown = canMoveSlot(state, pane.id, "down");
  return (
    <>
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

      <Tooltip content={isMaximized ? "Restore grid" : "Maximize slot"} shortcut={shortcut({ mod: true, shift: true, key: "Enter" })} side="bottom">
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
          shortcut={shortcut({ mod: true, shift: true, key: "Enter" })}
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
    </>
  );
}
