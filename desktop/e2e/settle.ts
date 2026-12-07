import type { Page } from "@playwright/test";

// The e2e tsconfig has no DOM lib, and the page's CSP forbids evaluating a string, so these shapes are declared here.
type Anim = { playState: string; timeline: { currentTime: unknown } | null; effect: { getComputedTiming(): { iterations: number } } | null };
type Doc = {
  getAnimations(): Anim[];
  defaultView: { requestAnimationFrame(cb: () => void): number };
};

/**
 * Waits until no finite CSS animation or transition is running (a delayed one counts as running), then until
 * two animation frames have painted so a list that measures rows when a transition ends has re-laid out, then
 * checks again. Use it instead of a fixed sleep before a screenshot: it takes as long as the motion does on
 * this machine, so a slow runner cannot catch a row half-way. Animations that never end (shimmer, spinners) and
 * scroll-driven ones are ignored, or the wait would never return.
 */
export async function settle(page: Page): Promise<void> {
  const idle = () =>
    page.waitForFunction(() => {
      const doc = (globalThis as unknown as { document: Doc }).document;
      // A scroll-driven animation has no clock of its own and reads "running" for as long as its scroller exists.
      const timed = (a: Anim) => a.timeline !== null && typeof a.timeline.currentTime === "number";
      const endless = (a: Anim) => a.effect?.getComputedTiming().iterations === Number.POSITIVE_INFINITY;
      return doc.getAnimations().every((a) => a.playState !== "running" || endless(a) || !timed(a));
    });
  await idle();
  await page.evaluate(
    () =>
      new Promise<void>((resolve) => {
        const doc = (globalThis as unknown as { document: Doc }).document;
        doc.defaultView.requestAnimationFrame(() => doc.defaultView.requestAnimationFrame(() => resolve()));
      }),
  );
  await idle();
}
