export type RailSection = "sessions" | "inbox" | "tasks" | "accounts" | "vault" | "settings";

export type SessionStatus = "ready" | "running" | "needs_approval" | "waiting" | "failed";

export interface SessionItem {
  readonly id: string;
  readonly workspaceId: string;
  readonly title: string;
  readonly vendor: string;
  readonly model: string;
  readonly status: SessionStatus;
  readonly statusDetail?: string;
  readonly pendingCount?: number;
  readonly updatedAt: string;
}

export interface WorkspaceItem {
  readonly id: string;
  readonly name: string;
  readonly branch: string;
  readonly path: string;
  readonly env: "dev" | "stg" | "prod";
}

export type SlotKind = "session" | "inbox" | "tasks" | "accounts" | "vault" | "settings" | "empty";

export type SlotPreset = "1-up" | "2-up" | "2x2" | "custom";

export type SlotDirection = "left" | "right" | "up" | "down";

export interface SlotPane {
  readonly id: string;
  readonly kind: SlotKind;
  readonly title: string;
  readonly subtitle?: string;
  readonly sessionId?: string;
  readonly workspaceId?: string;
}

export interface SlotColumn {
  readonly id: string;
  readonly widthWeight: number;
  readonly slots: readonly SlotPane[];
}

export interface SlotGridState {
  readonly columns: readonly SlotColumn[];
  readonly activeSlotId: string;
  readonly maximizedSlotId: string | null;
  readonly nextIdSeq: number;
}

export interface SlotPosition {
  readonly colIndex: number;
  readonly rowIndex: number;
  readonly flatIndex: number;
  readonly pane: SlotPane;
}
