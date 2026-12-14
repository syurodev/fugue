import type { NewPaneInput } from "../slot";
import { listSlots } from "./slotGridHelpers";
import type { SlotGridState } from "./types";

/**
 * The slot an "open in a new slot" request should reuse instead of splitting off a duplicate (FUG-324), or null when
 * the request is a genuinely new screen.
 *
 * - `same`: the slot already shows exactly this screen; it is only focused.
 * - `retarget`: a slot of the same kind shows another subject (another session's Subagents); it is updated in place.
 *
 * Singleton by kind: `inbox`, `tasks`. Per session: `subagents`. Per item: `workitems` (the list, with no `itemId`, is
 * one screen). Every other kind keeps its own routing (`open_in_slot`, `open_beside`, `memoryOpenAction`) and is never deduped here.
 */
export function findReusableSlot(state: SlotGridState, pane: NewPaneInput): { readonly slotId: string; readonly mode: "same" | "retarget" } | null {
  const slots = listSlots(state).map((p) => p.pane);
  switch (pane.kind) {
    case "inbox":
    case "tasks": {
      const hit = slots.find((p) => p.kind === pane.kind);
      return hit ? { slotId: hit.id, mode: "same" } : null;
    }
    case "workitems": {
      const hit = slots.find((p) => p.kind === "workitems" && p.itemId === pane.itemId);
      return hit ? { slotId: hit.id, mode: "same" } : null;
    }
    case "subagents": {
      const same = slots.find((p) => p.kind === "subagents" && p.sessionId === pane.sessionId);
      if (same) return { slotId: same.id, mode: "same" };
      const other = slots.find((p) => p.kind === "subagents");
      return other ? { slotId: other.id, mode: "retarget" } : null;
    }
    default:
      return null;
  }
}
