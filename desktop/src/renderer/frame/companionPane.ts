import type { NewPaneInput } from "../slot";
import { pendingRequestsLabel } from "./sessionTitles";
import { listSlots } from "./slotGridModel";
import type { CompanionSection, SlotGridState, WorkspaceItem } from "./types";

export function companionPaneForSection(section: CompanionSection, pendingCount: number, activeWorkspaceId?: string): NewPaneInput {
  switch (section) {
    case "workitems":
      return { kind: "workitems", title: "Tasks" };
    case "inbox":
      return { kind: "inbox", title: "Approvals Inbox", subtitle: pendingRequestsLabel(pendingCount) };
    case "tasks":
      return { kind: "tasks", title: "Teams" };
    case "accounts":
      return { kind: "accounts", title: "Accounts & Quota" };
    case "vault":
      return { kind: "vault", title: "Vault & Secrets", ...(activeWorkspaceId ? { workspaceId: activeWorkspaceId } : {}) };
    case "ssh":
      return { kind: "ssh", title: "SSH configurations", ...(activeWorkspaceId ? { workspaceId: activeWorkspaceId } : {}) };
    case "database":
      return { kind: "database", title: "Database", ...(activeWorkspaceId ? { workspaceId: activeWorkspaceId } : {}) };
    case "api":
      return { kind: "api", title: "API client", ...(activeWorkspaceId ? { workspaceId: activeWorkspaceId } : {}) };
    case "settings":
      return { kind: "settings", title: "Settings", subtitle: "Desktop preferences" };
  }
}

export function resolveActiveWorkspaceId(gridState: SlotGridState, workspaces: readonly WorkspaceItem[]): string | undefined {
  const slots = listSlots(gridState);
  const active = slots.find((slot) => slot.pane.id === gridState.activeSlotId);
  if (active?.pane.workspaceId) return active.pane.workspaceId;
  return slots.find((slot) => slot.pane.workspaceId)?.pane.workspaceId ?? workspaces[0]?.id;
}
