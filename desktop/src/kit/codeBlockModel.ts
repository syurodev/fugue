// How much of a code or output block shows (FUG-201): a long block keeps its first lines until the
// reader expands it, and can be folded back. Pure so the rule is testable without a DOM.

/** Lines a block shows before it folds; the transcript's output and markdown fences share it. */
export const LONG_BLOCK_LINES = 40;

export interface ClipResult {
  /** How many lines draw. */
  readonly shown: number;
  /** How many lines the fold hides; 0 when expanded or when nothing is long. */
  readonly hidden: number;
  /** The block is long enough to offer the fold toggle at all. */
  readonly collapsible: boolean;
}

export function clipLines(total: number, maxLines: number | undefined, expanded: boolean): ClipResult {
  const collapsible = maxLines !== undefined && total > maxLines;
  if (!collapsible || expanded) return { shown: total, hidden: 0, collapsible };
  return { shown: maxLines, hidden: total - maxLines, collapsible };
}

/** The toggle's text: how much it reveals, or that it folds back. */
export function foldLabel(clip: ClipResult, expanded: boolean): string {
  if (expanded) return "Collapse output";
  return clip.hidden === 1 ? "Show full output (1 more line)" : `Show full output (${clip.hidden} more lines)`;
}

/** `Preview | Raw` of a block that can draw itself (FUG-202). */
export type BlockView = "preview" | "raw";

/**
 * The view a block shows: the reader's choice once made, else Preview when there is one to show. A preview that
 * failed (a diagram that does not parse) forces Raw, whatever was chosen, so the source is never hidden.
 */
export function effectiveView(choice: BlockView | null, hasPreview: boolean, failed: boolean): BlockView {
  if (!hasPreview || failed) return "raw";
  return choice ?? "preview";
}
