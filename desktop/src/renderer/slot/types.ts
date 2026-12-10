import type { ComponentType } from "react";

export type SlotKind = "session" | "inbox" | "tasks" | "workitems" | "accounts" | "vault" | "settings" | "memory" | "subagents" | "empty";

/** What a draft session starts with when it is opened from another session: its vendor, model, effort and root. Never persisted. */
export interface DraftSeed {
  readonly vendor: string;
  readonly model: string;
  readonly effort: string;
  readonly rootName: string;
  /** The first message, as when a work item opens a session with its key prefilled. */
  readonly prompt?: string;
}

export interface SlotPane {
  readonly id: string;
  readonly kind: SlotKind;
  readonly title: string;
  readonly subtitle?: string;
  readonly sessionId?: string;
  readonly workspaceId?: string;
  /** On a draft pane only. */
  readonly draft?: DraftSeed;
  /**
   * On a draft pane only: differs for every draft the user opens. A draft opened over another draft keeps the
   * slot's id and kind, so without it the old composer would stay mounted with its text and without focus.
   */
  readonly draftNonce?: number;
  /** On a work items pane: the item's id when the pane is a detail view, absent for the list. */
  readonly itemId?: string;
}

/** What a module asks the frame to put in a slot. The frame assigns the id. */
export type NewPaneInput = Omit<SlotPane, "id">;

export interface SlotIconProps {
  readonly className?: string;
  readonly strokeWidth?: number;
  readonly "aria-hidden"?: boolean;
}

export interface SlotProps {
  readonly pane: SlotPane;
}

/** One kind of slot. `Slot` renders exactly one `SlotContainer` at its root. */
export interface SlotModule {
  readonly kind: SlotKind;
  /** The kind badge on the slot header. */
  readonly label: string;
  readonly icon: ComponentType<SlotIconProps>;
  readonly Slot: ComponentType<SlotProps>;
  /**
   * The pane's title already names the kind and what it is about ("Memory · fugue"), so the frame draws the title
   * alone: no kind badge and no subtitle repeating it.
   */
  readonly titleNamesKind?: boolean;
  /** The sidebar the frame shows while this section is active (absent: the frame keeps the sessions sidebar). */
  readonly Sidebar?: ComponentType;
}
