import { useEffect } from "react";
import type { SlotShortcutRegistry } from "../slot";

/**
 * The frame's keydown listener for the slot shortcuts of one active slot, for a page that shows a slot without the whole
 * frame (the previews). The app's frame has its own listener with the global keys in front of it.
 */
export function useSlotKeyDispatch(registry: SlotShortcutRegistry, activeSlotId: string): void {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => void registry.dispatch(event, { activeSlotId, overlayOpen: false });
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [registry, activeSlotId]);
}
