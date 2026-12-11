import { flushSync } from "react-dom";

/**
 * Layout animation for SlotGrid via the same-document View Transitions API (FUG-190).
 *
 * Every slot container carries a unique `view-transition-name` (`slotViewTransitionName`), so a
 * transition started around a grid dispatch captures each slot's old and new state and animates
 * position, width and height together with a snapshot cross-fade: text and scrollbars never
 * stretch because the animation runs on rasterized snapshots, not on live layout. Slots that
 * appear fade in, slots that disappear keep a frozen snapshot that fades out, and a transition
 * started while another one is running skips it, so rapid layout changes stay interruptible.
 *
 * Under `prefers-reduced-motion: reduce` (or where `startViewTransition` is missing, such as test
 * DOMs) the update runs synchronously with no transition.
 */

export function prefersReducedMotion(): boolean {
  return typeof window !== "undefined" && Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
}

/** Stable per-slot `view-transition-name`; pane ids (`slot-N`) keep it a valid CSS ident. */
export function slotViewTransitionName(paneId: string): string {
  return `fugue-slot-${paneId}`;
}

/**
 * Runs a slot-grid state update inside a view transition when motion is allowed. The update must
 * apply its DOM changes synchronously, so it is flushed through React inside the transition's
 * update callback; work that must land between the old capture and the new capture (such as
 * clearing drag styles) belongs in the same callback.
 *
 * While a transition runs, its captured elements are hidden from hit testing, so any pointer
 * press skips the running transition (the update callback still runs): input always wins over
 * the animation and the grid is immediately interactive again.
 */
export function runSlotGridTransition(update: () => void, doc: Document | undefined = typeof document === "undefined" ? undefined : document): void {
  if (!doc || typeof doc.startViewTransition !== "function" || prefersReducedMotion()) {
    update();
    return;
  }

  let transition: ViewTransition;
  try {
    transition = doc.startViewTransition(() => flushSync(update));
  } catch {
    // A transition that cannot start must not swallow the state update itself.
    update();
    return;
  }

  const view = doc.defaultView;
  const skip = () => transition.skipTransition();
  const done = () => view?.removeEventListener("pointerdown", skip, true);
  view?.addEventListener("pointerdown", skip, true);
  // `finished` fulfills on skip and rejects when the update callback or the transition fails; the
  // commit already happened, so the rejection is only noise on the console.
  transition.finished.then(done, done);
  // `ready` rejects the same way when a later transition skips this one before it starts animating.
  transition.ready.catch(() => undefined);
}
