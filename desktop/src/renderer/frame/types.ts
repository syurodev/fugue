import type { SlotPane } from "../slot";

export type RailSection = "sessions" | "files" | "workitems" | "inbox" | "tasks" | "accounts" | "vault" | "ssh" | "database" | "api" | "settings";

/** The sections that open a companion slot: every rail item except the two that switch the sidebar. */
export type CompanionSection = Exclude<RailSection, "sessions" | "files">;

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
  readonly closed?: boolean;
  readonly closedByError?: boolean;
  readonly updatedAt: string;
  /** Where the session sits in the sidebar's tree (FUG-230). All absent for a lone session of older data. */
  readonly teamId?: string;
  /** The lead's session id; the lead itself carries its own id, so a member is a session whose lead is another one. */
  readonly leadSessionId?: string;
  readonly roleName?: string;
  readonly branch?: string;
  /** The worktree folder (a path) when the session runs in a linked worktree. */
  readonly worktree?: string;
}

export interface WorkspaceItem {
  readonly id: string;
  readonly name: string;
  /** The host does not report a branch, a path or an environment for a workspace; the sidebar shows what is set. */
  readonly branch?: string;
  readonly path?: string;
  readonly env?: "dev" | "stg" | "prod";
}

export type SlotPreset = "1-up" | "2-up" | "2x2" | "custom";

export type SlotDirection = "left" | "right" | "up" | "down";

export interface SlotColumn {
  readonly id: string;
  readonly widthWeight: number;
  /**
   * The flex weight of each row, set by dragging the gutter between two rows (FUG-320). It belongs to the row's place, not to the
   * slot in it, so opening or swapping a slot keeps the size. It applies only while there is one weight per slot; adding or
   * removing a row drops it (see `normalizeColumns`), and an absent one means equal rows.
   */
  readonly heightWeights?: readonly number[];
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
