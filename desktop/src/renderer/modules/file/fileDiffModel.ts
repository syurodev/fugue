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

/** The label above the diff: which baseline it is against. The fallback says it is not a turn snapshot. */
export function baselineLabel(base: DiffBase): { readonly short: string; readonly long: string } {
  if (base.kind === "turn") {
    return base.existed
      ? { short: "Since the agent's turn started", long: "Compared with the file as it was when the agent turn that last changed it started." }
      : { short: "New in the agent's turn", long: "The agent's turn created this file, so everything in it is new." };
  }
  if (base.kind === "seen") {
    return {
      short: "Since the last version this tab saw",
      long: "No start-of-turn snapshot is held for this file. Compared with the last version this tab showed before it changed.",
    };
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
