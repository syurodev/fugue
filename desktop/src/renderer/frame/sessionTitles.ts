import type { SessionItem, SlotGridState, WorkspaceItem } from "./types";

function pendingRequestsLabel(count: number): string {
  return count === 1 ? "1 pending request" : `${count} pending requests`;
}

export { pendingRequestsLabel };

/**
 * The grid as the slots show it: a session slot takes its title and subtitle
 * from the session list, so a restored slot, a draft that just started and a
 * session that changed all read the current record.
 */
export function withSessionTitles(state: SlotGridState, sessions: readonly SessionItem[], workspaces: readonly WorkspaceItem[]): SlotGridState {
  const pendingLabel = pendingRequestsLabel(sessions.reduce((sum, s) => sum + (s.pendingCount ?? 0), 0));
  const byId = new Map(sessions.map((s) => [s.id, s]));
  const workspaceName = new Map(workspaces.map((w) => [w.id, w.name]));
  let changed = false;
  const columns = state.columns.map((col) => ({
    ...col,
    slots: col.slots.map((pane) => {
      if (pane.kind === "inbox") {
        // The subtitle saved with the pane is the count at open time; it follows the live count.
        if (pane.subtitle === pendingLabel) return pane;
        changed = true;
        return { ...pane, subtitle: pendingLabel };
      }
      if (pane.kind !== "session") return pane;
      if (pane.sessionId === undefined) {
        const lockedName = pane.workspaceId ? workspaceName.get(pane.workspaceId) : undefined;
        if (lockedName === undefined || pane.subtitle === lockedName) return pane;
        changed = true;
        return { ...pane, subtitle: lockedName };
      }
      const session = byId.get(pane.sessionId);
      if (!session) return pane;
      const subtitle = workspaceName.get(session.workspaceId) ?? session.vendor;
      if (pane.title === session.title && pane.subtitle === subtitle && pane.workspaceId === session.workspaceId) return pane;
      changed = true;
      return { ...pane, title: session.title, subtitle, workspaceId: session.workspaceId };
    }),
  }));
  return changed ? { ...state, columns } : state;
}
