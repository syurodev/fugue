// The data the app frame shows. The frame takes it as props, so it never
// reaches for sample data itself; the caller decides where the data comes from.

import type { NewPaneInput } from "./slotGridModel";
import type { SessionItem, WorkspaceItem } from "./types";

export interface ApprovalItem {
  readonly id: string;
  readonly sessionTitle: string;
  readonly command: string;
  readonly detail: string;
  readonly risk: "low" | "medium" | "high";
}

export interface TaskItem {
  readonly id: string;
  readonly key: string;
  readonly title: string;
  readonly done: boolean;
  readonly status: "info" | "success" | "warning";
  readonly badge: string;
}

/** What the slot bodies render. */
export interface SlotContentData {
  readonly approvals: readonly ApprovalItem[];
  readonly tasks: readonly TaskItem[];
  /** The code block in the session transcript. */
  readonly transcriptSnippet: string;
}

export interface FrameData extends SlotContentData {
  readonly workspaces: readonly WorkspaceItem[];
  readonly sessions: readonly SessionItem[];
  readonly initialPanes: readonly NewPaneInput[];
  /** The panes a preset change fills empty slots with. */
  readonly fillPanes: readonly NewPaneInput[];
}
