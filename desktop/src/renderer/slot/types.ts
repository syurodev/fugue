import type { ComponentType } from "react";

export type SlotKind = "session" | "inbox" | "tasks" | "accounts" | "vault" | "settings" | "empty";

export interface SlotPane {
  readonly id: string;
  readonly kind: SlotKind;
  readonly title: string;
  readonly subtitle?: string;
  readonly sessionId?: string;
  readonly workspaceId?: string;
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
}
