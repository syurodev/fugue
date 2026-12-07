import type { StatusKind } from "../../../kit";
import type { TeamFailure, ThreadTone } from "../../data";

/** The words of a failed team call, from the failure's kind; the host's own text is never shown. */
export function failureText(failure: TeamFailure): string {
  switch (failure.kind) {
    case "vault_locked":
      return "The vault is locked. Unlock it to continue.";
    case "team_not_found":
      return "The host no longer has this team.";
    case "task_not_found":
      return "The host no longer has this agent.";
    case "team_ended":
      return "This team has ended, so it takes no more messages.";
    case "post_too_large":
      return "The message is over 4 KiB.";
    case "send_rate_limited":
      return "Too many messages. Wait a moment and send again.";
    case "task_not_unknown":
      return "This agent is no longer waiting for a decision.";
    case "task_not_done":
      return "This agent is not done, so it cannot be followed up.";
    case "task_not_running":
      return "This agent is not running, so there is nothing to stop.";
    case "task_not_restartable":
      return "Only a stopped or failed agent can be restarted.";
    case "revision_conflict":
      return "This team moved on while the request was in flight. Reload and try again.";
    case "busy":
      return "Another request is still running.";
    case "unavailable":
      return "The host connection is unavailable.";
    case "failed":
      return "The host could not complete the request.";
  }
}

export function toneStatus(tone: ThreadTone): StatusKind | null {
  return tone === "neutral" ? null : tone;
}

const FAILURE_CODES: Readonly<Record<string, string>> = {
  stopped_by_user: "Stopped by user",
  cancelled_by_delegator: "Cancelled by delegator",
  tests_failed: "Tests failed",
  vendor_error: "Vendor error",
  worktree: "The task worktree could not be created",
  worktree_root_not_repo: "The workspace root is not a git repository",
  worktree_repo_invalid: "The task repo is not a git repository inside the workspace root",
  worktree_git_missing: "Git is not installed",
};

/** The words of a task's FAILURE field: known codes are plain English; anything else is humanized, never shown raw. */
export function failureCodeText(code: string): string {
  if (code === "") return "";
  const known = FAILURE_CODES[code];
  if (known) return known;
  const words = code.replaceAll("_", " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

const clock = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit", hour12: false });

export function formatClock(ms: number): string {
  return ms > 0 ? clock.format(new Date(ms)) : "";
}

export function initialsOf(name: string): string {
  const words = name
    .trim()
    .split(/[\s_-]+/)
    .filter(Boolean);
  const letters = words.length > 1 ? `${words[0]?.[0] ?? ""}${words[1]?.[0] ?? ""}` : (words[0] ?? "?").slice(0, 2);
  return letters.toUpperCase();
}

/** Strings of the board that are not host data. */
export const LOCKED_NOTICE = "The vault is locked: message text, goals and diffs stay sealed. Unlock the vault to read and send.";

export const POST_TOO_LARGE = "The message is over 4 KiB.";
