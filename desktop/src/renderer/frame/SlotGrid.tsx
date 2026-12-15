import { type CSSProperties, Fragment, type PointerEvent as ReactPointerEvent, useMemo, useRef } from "react";
import { cn, type SlotChrome, Tooltip } from "../../kit";
import { SLOT_MODULES } from "../modules/registry";
import {
  type NewPaneInput,
  type SlotActions,
  SlotActionsProvider,
  SlotChromeProvider,
  type SlotPane,
  type SlotShortcutRegistry,
  SlotShortcutScope,
} from "../slot";
import { SlotHeaderActions } from "./SlotHeaderActions";
import { SlotResizeHandle } from "./SlotResizeHandle";
import { canDragSlot, detectPreset, listSlots, type SlotGridAction } from "./slotGridModel";
import { slotViewTransitionName } from "./slotMotion";
import { COLUMN_FLEX_CLASS, ROW_FLEX_CLASS, rowWeights, sanitizeWeight } from "./slotResizeModel";
import type { SessionItem, SlotGridState, SlotPreset } from "./types";
import { useSlotDrag } from "./useSlotDrag";

export interface SlotGridProps {
  readonly state: SlotGridState;
  readonly sessions: readonly SessionItem[];
  readonly shortcuts: SlotShortcutRegistry;
  readonly dispatch: (action: SlotGridAction) => void;
  readonly onNewWindow: () => void;
  readonly onNewSession: () => void;
}

export function SlotGrid({ state, sessions, shortcuts, dispatch, onNewWindow, onNewSession }: SlotGridProps) {
  const gridRef = useRef<HTMLDivElement | null>(null);

  const { draggingSlotId, dropTarget, indicatorRef, startSlotDrag } = useSlotDrag(gridRef, state, dispatch);

  const allPositions = listSlots(state);
  const preset = detectPreset(state);
  // A stale maximized id (the slot is gone) falls back to the normal grid.
  const maximizedId = allPositions.some((p) => p.pane.id === state.maximizedSlotId) ? state.maximizedSlotId : null;

  return (
    <div
      ref={gridRef}
      data-part="slot-grid"
      data-testid="slot-grid"
      data-preset={maximizedId ? "maximized" : preset}
      data-dragging={draggingSlotId ? "true" : undefined}
      className={cn("relative flex min-h-0 min-w-0 flex-1", draggingSlotId && "select-none", "data-[resizing]:select-none")}
    >
      {state.columns.map((col, colIndex) => {
        const columnHidden = maximizedId !== null && !col.slots.some((pane) => pane.id === maximizedId);
        const prev = state.columns[colIndex - 1];
        const heights = rowWeights(col);
        return (
          <Fragment key={col.id}>
            {/* The 4px gutter between two columns is the resize handle; none while a slot is maximized. */}
            {prev && !maximizedId ? (
              <SlotResizeHandle
                kind="column"
                index={colIndex}
                weights={[sanitizeWeight(prev.widthWeight), sanitizeWeight(col.widthWeight)]}
                dispatch={dispatch}
              />
            ) : null}
            <div
              data-part="slot-grid-column"
              hidden={columnHidden}
              inert={columnHidden}
              style={{ "--col-weight": sanitizeWeight(col.widthWeight) } as CSSProperties}
              className={cn("flex min-h-0 min-w-0 flex-col", COLUMN_FLEX_CLASS)}
            >
              {col.slots.map((pane, rowIndex) => {
                const hidden = maximizedId !== null && pane.id !== maximizedId;
                return (
                  <Fragment key={`${pane.id}:${pane.kind}`}>
                    {rowIndex > 0 && !maximizedId ? (
                      <SlotResizeHandle
                        key={`after:${col.slots[rowIndex - 1]?.id}:${col.slots[rowIndex - 1]?.kind}`}
                        kind="row"
                        index={colIndex}
                        weights={[heights[0] ?? 1, heights[1] ?? 1]}
                        dispatch={dispatch}
                      />
                    ) : null}
                    {/* A real box (not `contents`) so the row can carry its own weight; `hidden` and `inert` keep a slot mounted but out of sight and out of focus. */}
                    <div
                      data-part="slot-host"
                      hidden={hidden}
                      inert={hidden}
                      style={{ "--row-weight": heights[rowIndex] ?? 1 } as CSSProperties}
                      className={cn("flex min-h-0 min-w-0 flex-col", ROW_FLEX_CLASS)}
                    >
                      <SlotCard
                        pane={pane}
                        isActive={maximizedId ? pane.id === maximizedId : pane.id === state.activeSlotId}
                        isMain={colIndex === 0 && rowIndex === 0}
                        isMaximized={pane.id === maximizedId}
                        isDraggable={canDragSlot(state, pane.id)}
                        isDragging={draggingSlotId !== null}
                        slotCount={allPositions.length}
                        state={state}
                        preset={preset}
                        sessions={sessions}
                        shortcuts={shortcuts}
                        dispatch={dispatch}
                        onHeaderPointerDown={(event) => startSlotDrag(pane.id, event)}
                        onNewWindow={onNewWindow}
                        onNewSession={onNewSession}
                      />
                    </div>
                  </Fragment>
                );
              })}
            </div>
          </Fragment>
        );
      })}
      {dropTarget ? (
        <div
          ref={indicatorRef}
          aria-hidden
          data-part="slot-drop-indicator"
          data-testid="slot-drop-indicator"
          data-drop-kind={dropTarget.kind}
          data-drop-target={dropTarget.targetSlotId}
          className="pointer-events-none absolute top-0 left-0 z-sticky rounded-xl border-2 border-focus-border bg-selected-wash transition-[transform,width,height,opacity] duration-[var(--duration-snappy)] ease-[var(--ease-snappy)]"
        />
      ) : null}
    </div>
  );
}

interface SlotCardProps {
  readonly pane: SlotPane;
  readonly isActive: boolean;
  readonly isMain: boolean;
  readonly isMaximized: boolean;
  readonly isDraggable: boolean;
  /** Some slot is being dragged: the header icon's tooltip stays closed (it would reopen under the moving pointer). */
  readonly isDragging: boolean;
  readonly slotCount: number;
  readonly state: SlotGridState;
  readonly preset: SlotPreset;
  readonly sessions: readonly SessionItem[];
  readonly shortcuts: SlotShortcutRegistry;
  readonly dispatch: (action: SlotGridAction) => void;
  readonly onHeaderPointerDown: (event: ReactPointerEvent<HTMLElement>) => void;
  readonly onNewWindow: () => void;
  readonly onNewSession: () => void;
}

function SlotCard({
  pane,
  isActive,
  isMain,
  isMaximized,
  isDraggable,
  isDragging,
  slotCount,
  state,
  preset,
  sessions,
  shortcuts,
  dispatch,
  onHeaderPointerDown,
  onNewWindow,
  onNewSession,
}: SlotCardProps) {
  const module = SLOT_MODULES[pane.kind];
  const latestSession = sessions[0];
  const Icon = module.icon;

  const actions = useMemo<SlotActions>(
    () => ({
      openInThisSlot: (next: NewPaneInput) => dispatch({ type: "open_in_slot", pane: next, targetSlotId: pane.id }),
      openInNewSlot: (next: NewPaneInput) => dispatch({ type: "open_new_slot", slotId: pane.id, pane: next }),
      openBeside: (next: NewPaneInput) => dispatch({ type: "open_beside", slotId: pane.id, pane: next }),
      close: () => dispatch({ type: "close_slot", slotId: pane.id }),
      canClose: slotCount > 1,
      openLatestSession: latestSession
        ? () =>
            dispatch({
              type: "open_in_slot",
              targetSlotId: pane.id,
              pane: {
                kind: "session",
                title: latestSession.title,
                subtitle: latestSession.vendor,
                sessionId: latestSession.id,
                workspaceId: latestSession.workspaceId,
              },
            })
        : null,
      newSession: onNewSession,
    }),
    [dispatch, pane.id, slotCount, latestSession, onNewSession],
  );

  const shortcutScope = useMemo(() => ({ registry: shortcuts, slotId: pane.id }), [shortcuts, pane.id]);

  const chrome: SlotChrome = {
    ariaLabel: `${pane.title} slot`,
    testId: `slot-${pane.id}`,
    viewTransitionName: slotViewTransitionName(pane.id),
    active: isActive,
    onActivate: () => {
      if (!isActive) dispatch({ type: "focus_slot", slotId: pane.id });
    },
    // The kind is not a badge any more: the icon names it (accessible name and hover tooltip). A module whose title already
    // names the kind keeps a decorative icon, so a screen reader does not hear it twice.
    icon: module.titleNamesKind ? (
      <span data-part="slot-kind-icon" data-kind={pane.kind} aria-hidden className="inline-flex shrink-0">
        <Icon className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
      </span>
    ) : (
      <Tooltip content={module.label} side="bottom" disabled={isDragging}>
        <span role="img" aria-label={module.label} data-part="slot-kind-icon" data-kind={pane.kind} className="inline-flex shrink-0">
          <Icon className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
        </span>
      </Tooltip>
    ),
    title: pane.title,
    subtitle: module.titleNamesKind ? undefined : pane.subtitle,
    draggable: isDraggable,
    onHeaderPointerDown: isDraggable ? onHeaderPointerDown : undefined,
    actions: (
      <SlotHeaderActions
        pane={pane}
        isMain={isMain}
        isMaximized={isMaximized}
        slotCount={slotCount}
        state={state}
        preset={preset}
        dispatch={dispatch}
        onNewWindow={onNewWindow}
      />
    ),
  };

  return (
    <SlotShortcutScope.Provider value={shortcutScope}>
      <SlotActionsProvider actions={actions}>
        <SlotChromeProvider chrome={chrome}>
          <module.Slot pane={pane} />
        </SlotChromeProvider>
      </SlotActionsProvider>
    </SlotShortcutScope.Provider>
  );
}
