// The pure rules of "Follow up" on a done task (desktop-app §5.2, orchestration §5.5): who may be
// followed up, the message and write-scope input, and the words of the new card's label.

import { roleName } from "./teamChannelModel";
import type { TaskNodeVM } from "./teamTypes";

/** host-api: a follow-up message is at most 4 KiB of UTF-8. */
export const FOLLOW_UP_MAX_BYTES = 4096;

export const FINAL_REVIEW_NOTICE = "The team will go back to work; the lead receives this message";

const encoder = new TextEncoder();

/** The UTF-8 length of `text`, which is what the host limits (not the number of characters). */
export function utf8Bytes(text: string): number {
  return encoder.encode(text).length;
}

/** The button shows on a done task while the team is working or in final review. */
export function canFollowUp(node: Pick<TaskNodeVM, "state">, teamState: string): boolean {
  return node.state === "done" && (teamState === "active" || teamState === "final_review");
}

/** One path per line, the way the write scope is typed. */
export function scopeToText(scope: readonly string[]): string {
  return scope.join("\n");
}

/** The paths of the typed text: trimmed, blank lines dropped, a repeated path kept once. */
export function parseScope(text: string): readonly string[] {
  const seen = new Set<string>();
  for (const raw of text.split(/\r?\n/)) {
    const path = raw.trim();
    if (path !== "") seen.add(path);
  }
  return [...seen];
}

export type FollowUpProblem = "empty" | "too_large";

export interface FollowUpDraft {
  readonly bytes: number;
  readonly problem: FollowUpProblem | null;
  readonly scope: readonly string[];
  readonly submittable: boolean;
}

/** The state of the form: the byte count, why it cannot be sent yet, and the scope that would be sent. */
export function followUpDraft(message: string, scopeText: string): FollowUpDraft {
  const bytes = utf8Bytes(message);
  const problem: FollowUpProblem | null = message.trim() === "" ? "empty" : bytes > FOLLOW_UP_MAX_BYTES ? "too_large" : null;
  return { bytes, problem, scope: parseScope(scopeText), submittable: problem === null };
}

export function counterText(bytes: number): string {
  return `${bytes} / ${FOLLOW_UP_MAX_BYTES} bytes`;
}

const REASONS: Readonly<Record<string, string>> = {
  no_handle: "no session id kept",
  vendor_cannot: "this vendor cannot resume",
  stop_unproved: "old process not proven stopped",
  session_active: "old session still active",
  account_unavailable: "account unavailable",
  worktree_missing: "old worktree is gone",
  worktree_dirty: "old worktree has uncommitted changes",
};

/** A short label for a fixed fresh-start code; a code this client does not know is not shown. */
export function reasonLabel(code: string): string {
  return REASONS[code] ?? "";
}

export interface FollowUpLabel {
  /** "same agent", or "new agent" with the reason when there is one. */
  readonly text: string;
  readonly mode: "resumed" | "fresh";
}

export function followUpLabel(node: Pick<TaskNodeVM, "followUpMode" | "followUpReason">): FollowUpLabel | null {
  if (node.followUpMode === "resumed") return { text: "same agent", mode: "resumed" };
  if (node.followUpMode === "fresh") {
    const reason = reasonLabel(node.followUpReason);
    return { text: reason === "" ? "new agent" : `new agent · ${reason}`, mode: "fresh" };
  }
  return null;
}

export interface FollowUpOfLine {
  readonly text: string;
  /** The old task to select; empty when the old task is no longer listed. */
  readonly targetId: string;
}

/** The "follow-up of <old task>" line of a follow-up card; null for any other card. */
export function followUpOfLine(node: Pick<TaskNodeVM, "followUpOf">, tasks: readonly TaskNodeVM[]): FollowUpOfLine | null {
  if (node.followUpOf === "") return null;
  const old = tasks.find((t) => t.taskId === node.followUpOf);
  const name = old ? old.name || roleName(old) : node.followUpOf;
  return { text: `follow-up of ${name}`, targetId: old ? old.taskId : "" };
}
