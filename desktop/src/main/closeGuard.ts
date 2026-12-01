// Close-last-window guard (DA-07, DA-E08): asks before closing the last
// window while sessions or teams are still running; closes cleanly when idle
// or when closing a secondary window.

import type { ActiveWorkCount } from "../hostlink/activity";

export interface ClosePromptText {
  readonly title: string;
  readonly detail: string;
}

export type CloseOutcome =
  | { readonly action: "secondary_window" }
  | { readonly action: "already_armed" }
  | { readonly action: "pending" }
  | { readonly action: "closed_idle" }
  | { readonly action: "closed_confirmed" }
  | { readonly action: "cancelled" };

export interface CloseGuardRequest {
  readonly windowId: number;
  readonly windowCount: number;
  preventDefault(): void;
  closeWindow(): void;
  queryActiveWork(): Promise<ActiveWorkCount>;
  confirmDialog(prompt: ClosePromptText): Promise<boolean>;
  onCancelled?(): void;
}

export function formatClosePrompt(counts: ActiveWorkCount): ClosePromptText {
  const parts: string[] = [];
  if (counts.activeSessions > 0) {
    parts.push(`${counts.activeSessions} ${counts.activeSessions === 1 ? "session" : "sessions"}`);
  }
  if (counts.activeTeams > 0) {
    parts.push(`${counts.activeTeams} ${counts.activeTeams === 1 ? "team" : "teams"}`);
  }
  const subject = parts.length > 0 ? parts.join(" and ") : "work";
  return {
    title: `${subject} still running`,
    detail: "Closing the last window leaves running work without a client. The host keeps it running until it stops.",
  };
}

export class CloseGuard {
  private readonly armedWindows = new Set<number>();
  private readonly pendingWindows = new Set<number>();

  isArmed(windowId: number): boolean {
    return this.armedWindows.has(windowId);
  }

  clearWindow(windowId: number): void {
    this.armedWindows.delete(windowId);
    this.pendingWindows.delete(windowId);
  }

  async handleWindowClose(req: CloseGuardRequest): Promise<CloseOutcome> {
    if (req.windowCount > 1) {
      return { action: "secondary_window" };
    }
    if (this.armedWindows.delete(req.windowId)) {
      return { action: "already_armed" };
    }

    req.preventDefault();

    if (this.pendingWindows.has(req.windowId)) {
      return { action: "pending" };
    }
    this.pendingWindows.add(req.windowId);
    try {
      let counts: ActiveWorkCount;
      try {
        counts = await req.queryActiveWork();
      } catch {
        counts = { activeSessions: 0, activeTeams: 0 };
      }
      if (counts.activeSessions <= 0 && counts.activeTeams <= 0) {
        this.armedWindows.add(req.windowId);
        req.closeWindow();
        return { action: "closed_idle" };
      }

      const confirmed = await req.confirmDialog(formatClosePrompt(counts));
      if (confirmed) {
        this.armedWindows.add(req.windowId);
        req.closeWindow();
        return { action: "closed_confirmed" };
      }
      req.onCancelled?.();
      return { action: "cancelled" };
    } finally {
      this.pendingWindows.delete(req.windowId);
    }
  }
}
