import { useEffect, useRef, useState } from "react";

/** How long the pointer rests on a badge before its hover card opens. */
export const HOVER_DELAY_MS = 350;

/**
 * The hover card of a badge that was armed by the pointer entering it. Arming swaps the plain badge for the one
 * that carries the card, and a pointer that then stays still sends the new element no event, so the card would wait
 * for the next move. The card opens by itself after the hover delay when the pointer is still over the badge.
 */
export function useArmedHover<T extends HTMLElement>() {
  const [open, setOpen] = useState(false);
  const trigger = useRef<T>(null);
  useEffect(() => {
    // Arming happens on pointerenter, so the pointer starts inside; any move tells where it is now.
    let inside = true;
    const track = (event: PointerEvent) => {
      inside = event.target instanceof Node && (trigger.current?.contains(event.target) ?? false);
    };
    document.addEventListener("pointermove", track);
    const timer = setTimeout(() => {
      if (inside) setOpen(true);
    }, HOVER_DELAY_MS);
    return () => {
      clearTimeout(timer);
      document.removeEventListener("pointermove", track);
    };
  }, []);
  return { open, setOpen, trigger };
}
