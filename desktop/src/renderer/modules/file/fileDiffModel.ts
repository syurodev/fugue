// What File | Diff shows and what it says about it (FUG-266, file editor §4.4). Pure, so the rules are testable without a DOM.

import type { DiffBase } from "./fileEditController";

/** The most characters of either side the unified or side-by-side diff is built for. Past it the plain diff is shown, read-only. */
export const DIFF_MAX_CHARS = 256 * 1024;

/** How long `@codemirror/merge` may spend finding the hunks before it settles for a coarser diff. */
export const DIFF_TIMEOUT_MS = 1000;

export type DiffGate = { readonly kind: "none" } | { readonly kind: "ok" } | { readonly kind: "too_large"; readonly reason: string };

/** Whether the diff can be built: there is a baseline, and neither side is over the cap. `current` is the buffer's length. */
export function diffGate(base: DiffBase, current: number): DiffGate {
  if (base.kind === "none") return { kind: "none" };
  if (base.kind === "too_large") return { kind: "too_large", reason: "The host keeps no start-of-turn copy of a file over 1 MiB." };
  if (base.text.length > DIFF_MAX_CHARS || current > DIFF_MAX_CHARS) {
    return { kind: "too_large", reason: `Too large to diff: a side is over ${DIFF_MAX_CHARS / 1024} KiB.` };
  }
  return { kind: "ok" };
}

const RUNNING_NOTE =
  "The agent is still working. The start-of-turn copy of the file arrives when the turn ends, so until then this diff can mix the edits of two turns. ";

/**
 * Whether the session is inside an agent turn: running, or paused in it for an approval. The host takes its copy of a file
 * when the turn ends (FUG-266), so until then the baseline is the one of the turn before (FUG-272).
 */
export function turnInProgress(sessionState: string | undefined): boolean {
  return sessionState === "running" || sessionState === "awaiting_approval";
}

/**
 * The label above the diff: which baseline it is against. The fallback says it is not a turn snapshot. While a turn runs it says
 * so first, because the baseline is still from the turn before and the diff can mix the edits of two turns.
 */
export function baselineLabel(base: DiffBase, turnRunning = false): { readonly short: string; readonly long: string } {
  const running = turnRunning ? RUNNING_NOTE : "";
  if (base.kind === "turn") {
    if (turnRunning) {
      return base.existed
        ? {
            short: "Turn running, since previous turn started",
            long: `${running}Compared with the file as it was when the previous agent turn that changed it started.`,
          }
        : {
            short: "Turn running, new in the previous turn",
            long: `${running}The previous agent turn created this file, so everything in it is new to that turn.`,
          };
    }
    return base.existed
      ? { short: "Since the agent's turn started", long: "Compared with the file as it was when the agent turn that last changed it started." }
      : { short: "New in the agent's turn", long: "The agent's turn created this file, so everything in it is new." };
  }
  if (base.kind === "seen") {
    const long = "No start-of-turn snapshot is held for this file. Compared with the last version this tab showed before it changed.";
    return turnRunning
      ? { short: "Turn running, since the tab's last version", long: `${running}${long}` }
      : { short: "Since the last version this tab saw", long };
  }
  return { short: "", long: "" };
}

/**
 * Text as the editor's buffer holds it, from text that kept the file's own form (what the viewer's read returns): no BOM, LF
 * endings (a file that mixes them keeps them), no final newline. The viewer's last text becomes the fallback baseline this way.
 */
export function bufferForm(text: string): string {
  const raw = text.startsWith("﻿") ? text.slice(1) : text;
  const crlf = raw.split("\r\n").length - 1;
  const bare = raw.split("\n").length - 1 - crlf;
  if (crlf > 0 && bare > 0) return raw;
  const lf = crlf > 0 ? raw.replaceAll("\r\n", "\n") : raw;
  return lf.endsWith("\n") ? lf.slice(0, -1) : lf;
}
