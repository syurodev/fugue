// How a vendor hook run reads as a quiet row (transcript TR-06 v0.5, desktop-app §5.4). The host sends it as
// a notice with code `hook` and a typed hook view (name, event, outcome, exit code, answered); the output is the
// view's text. Pure, so the table is testable without a DOM.

import type { TranscriptItemVM } from "../../../data";
import { displayView } from "../../../data";

export type HookOutcome = "ok" | "failed" | "unknown";

export interface HookSummary {
  /** "SessionStart · startup": the hook's name with its separator spaced. */
  readonly name: string;
  readonly event: string;
  readonly outcome: HookOutcome;
  /** Empty when the hook reported no exit code. */
  readonly exitCode: string;
  /** The mark after the name: a check, a cross, or a question mark when the hook never answered. */
  readonly mark: string;
  /** Spoken form of the mark. */
  readonly markLabel: string;
  /** What a failed hook adds after its name: its non-zero exit code, else its outcome; empty otherwise. */
  readonly failure: string;
  /** "SessionStart · success · exit 0": what the opened row says before the output. */
  readonly detail: string;
  /** The output the hook printed (plain text). */
  readonly output: string;
}

export function isHookNotice(item: TranscriptItemVM): boolean {
  return item.kind === "notice" && item.metadata.code === "hook";
}

const MARKS: Readonly<Record<HookOutcome, { mark: string; label: string }>> = {
  ok: { mark: "✓", label: "succeeded" },
  failed: { mark: "✗", label: "failed" },
  unknown: { mark: "?", label: "no result" },
};

export function summarizeHook(item: TranscriptItemVM): HookSummary {
  const view = displayView(item);
  const hook = view.hook;
  const event = hook?.event ?? "";
  const outcomeText = hook?.outcome ?? "";
  const exitCode = hook?.answered ? String(hook.exitCode) : "";
  // The host's level is the verdict on failure; an unanswered hook is unknown, not a success.
  const outcome: HookOutcome = item.metadata.level === "error" ? "failed" : hook && !hook.answered ? "unknown" : "ok";
  const { mark, label } = MARKS[outcome];
  return {
    name: (hook?.name.trim() || event || "hook").replace(/\s*:\s*/g, " · "),
    event,
    outcome,
    exitCode,
    mark,
    markLabel: label,
    failure: outcome === "failed" ? failureText(exitCode, outcomeText) : "",
    detail: [event, outcomeText, exitCode === "" ? "" : `exit ${exitCode}`].filter(Boolean).join(" · "),
    output: view.text,
  };
}

function failureText(exitCode: string, outcomeText: string): string {
  if (exitCode !== "" && exitCode !== "0") return `exit ${exitCode}`;
  return outcomeText || "failed";
}
