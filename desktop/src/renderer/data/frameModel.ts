// What the app frame's sidebar shows, derived from the host's records: pure
// functions over workspaces, vendor sessions and pending requests.
//
// The shapes match the frame's `WorkspaceItem` and `SessionItem` structurally;
// data/ cannot import frame/, so they are declared here.

import { VENDOR_LABELS, type VendorSessionVM, type WorkspaceSummaryVM, type WorkspaceVM } from "./composerTypes";
import type { PendingInteractionVM } from "./types";

export type FrameSessionStatus = "ready" | "running" | "needs_approval" | "waiting" | "failed";

export interface FrameWorkspaceVM {
  readonly id: string;
  readonly name: string;
}

export interface FrameSessionVM {
  readonly id: string;
  readonly workspaceId: string;
  readonly title: string;
  readonly vendor: string;
  readonly model: string;
  readonly status: FrameSessionStatus;
  readonly statusDetail?: string;
  readonly pendingCount?: number;
  /** The host closed the session; its status line reads `closed · <age>`. */
  readonly closed?: boolean;
  /** The close was a real error (see `closedByRealError`). Only set on a closed session. */
  readonly closedByError?: boolean;
  /** The host's `updated_at`, as it sent it. */
  readonly updatedAt: string;
  /** Where the session sits in the tree: its team, the lead's session id and its role name. Absent for a lone session. */
  readonly teamId?: string;
  readonly leadSessionId?: string;
  readonly roleName?: string;
  /** The branch it works on, and the worktree folder when that is a linked worktree. Absent when the host does not know. */
  readonly branch?: string;
  readonly worktree?: string;
}

const WAITING_DETAIL: Readonly<Record<string, string>> = {
  vault_locked: "vault locked",
  quota: "quota reached",
  capacity: "at capacity",
};

/**
 * The status the host reports, never a guess: a pending request of the session
 * wins (it needs the user), then the session's own state. The host has no
 * "failed" session state, so the sidebar never shows one.
 */
export function sessionStatus(session: VendorSessionVM, pending: number): { status: FrameSessionStatus; detail?: string } {
  if (pending > 0) return { status: "needs_approval", detail: pending === 1 ? "1 request" : `${pending} requests` };
  switch (session.state) {
    case "running":
      return { status: "running" };
    case "starting":
      return { status: "running", detail: "starting" };
    case "awaiting_approval":
      return { status: "needs_approval" };
    case "waiting":
      return { status: "waiting", detail: WAITING_DETAIL[session.waitingReason] ?? session.waitingReason ?? undefined };
    case "closed":
      return { status: "ready" };
    case "detached":
      return { status: "ready", detail: session.state };
    default:
      // A session between turns is still working while subagents run detached from it (FUG-238).
      return session.backgroundAgents > 0 ? { status: "running", detail: `${session.backgroundAgents} in background` } : { status: "ready" };
  }
}

/**
 * A close the user should look at: the vendor or the actor failed, or the session cannot resume and the host says why.
 * `host_stop`, `user_request` and an empty reason are quiet closes.
 */
export function closedByRealError(session: Pick<VendorSessionVM, "closeReason" | "resumable" | "resumeBlock">): boolean {
  if (session.closeReason === "vendor_exit" || session.closeReason === "actor_failure") return true;
  return !session.resumable && session.resumeBlock !== "";
}

const time = (iso: string): number => {
  const ms = Date.parse(iso);
  return Number.isNaN(ms) ? 0 : ms;
};

/** The session's title as the vendor gave it (plain text); with none yet, it names the vendor and the root the session runs in. */
export function sessionTitle(session: VendorSessionVM): string {
  if (session.title) return session.title;
  const vendor = session.vendor ? VENDOR_LABELS[session.vendor] : "Session";
  return session.rootName ? `${vendor} · ${session.rootName}` : vendor;
}

/** Sessions newest activity first; a session with no usable time sorts last. */
export function deriveFrameSessions(sessions: readonly VendorSessionVM[], pending: readonly PendingInteractionVM[]): readonly FrameSessionVM[] {
  const pendingBySession = new Map<string, number>();
  for (const request of pending) pendingBySession.set(request.sessionId, (pendingBySession.get(request.sessionId) ?? 0) + 1);
  return [...sessions]
    .sort((a, b) => time(b.updatedAt) - time(a.updatedAt))
    .map((session) => {
      const count = pendingBySession.get(session.sessionId) ?? 0;
      const { status, detail } = sessionStatus(session, count);
      return {
        id: session.sessionId,
        workspaceId: session.workspaceId,
        title: sessionTitle(session),
        vendor: session.vendor ?? "",
        model: session.model,
        status,
        ...(detail ? { statusDetail: detail } : {}),
        ...(count > 0 ? { pendingCount: count } : {}),
        ...(session.state === "closed" ? { closed: true, ...(closedByRealError(session) ? { closedByError: true } : {}) } : {}),
        updatedAt: session.updatedAt,
        ...(session.teamId ? { teamId: session.teamId } : {}),
        ...(session.leadSessionId ? { leadSessionId: session.leadSessionId } : {}),
        ...(session.roleName ? { roleName: session.roleName } : {}),
        ...(session.branch ? { branch: session.branch } : {}),
        ...(session.worktreePath ? { worktree: session.worktreePath } : {}),
      };
    });
}

export function deriveFrameWorkspaces(workspaces: readonly WorkspaceSummaryVM[]): readonly FrameWorkspaceVM[] {
  return workspaces.map((w) => ({ id: w.id, name: w.name }));
}

/**
 * Why a draft cannot start in this workspace, for the sidebar's quick "New session" button; null when it can.
 * Only the lack of any usable root counts: a draft opens fine otherwise, and which root it uses is picked in the composer.
 * A workspace still loading (undefined) blocks nothing, so the button does not flicker while the read is in flight.
 */
export function newSessionBlock(workspace: WorkspaceVM | undefined): string | null {
  if (!workspace || workspace.roots.some((r) => !r.missing)) return null;
  return `${workspace.name} has no source folder. Add one in Workspace settings.`;
}
