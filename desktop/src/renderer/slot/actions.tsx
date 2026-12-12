import { createContext, type ReactNode, useContext } from "react";
import type { NewPaneInput } from "./types";

export interface SlotActions {
  /** Replace this slot's content. */
  openInThisSlot(pane: NewPaneInput): void;
  /** Split this slot and open the pane in the new one. */
  openInNewSlot(pane: NewPaneInput): void;
  /**
   * Open a companion of this slot beside it. A File pane joins the File slot already open for its session
   * (its files merge into that slot's tabs and it takes focus); any other pane opens in a new slot. Absent where the host of
   * the slot has no grid (a preview); callers fall back to `openInNewSlot`.
   */
  openBeside?(pane: NewPaneInput): void;
  /** Close this slot (clears it when it is the last one). */
  close(): void;
  /** True when closing removes the slot instead of clearing it. */
  readonly canClose: boolean;
  /** Opens the most recent session here, or null when there is none. */
  readonly openLatestSession: (() => void) | null;
  /** Creates a session and opens it. */
  newSession(): void;
}

const SlotActionsContext = createContext<SlotActions | null>(null);

export function SlotActionsProvider({ actions, children }: { readonly actions: SlotActions; readonly children?: ReactNode }) {
  return <SlotActionsContext.Provider value={actions}>{children}</SlotActionsContext.Provider>;
}

/** The actions of the slot this component sits in, or null outside a slot (a shared component used in a dialog or a preview). */
export function useOptionalSlotActions(): SlotActions | null {
  return useContext(SlotActionsContext);
}

export function useSlotActions(): SlotActions {
  const actions = useContext(SlotActionsContext);
  if (!actions) throw new Error("useSlotActions must be used inside a slot rendered by the frame");
  return actions;
}
