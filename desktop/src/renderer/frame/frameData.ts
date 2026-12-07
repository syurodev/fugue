// The data the app frame shows. The frame takes it as props, so it never
// reaches for sample data itself; the caller decides where the data comes from.

import type { ReactNode } from "react";
import type { NewPaneInput } from "../slot";
import type { SessionItem, WorkspaceItem } from "./types";

/** How far the sidebar's data has come. Absent means ready. */
export interface FrameDataStatus {
  readonly loading?: boolean;
  /** The host's message when workspaces or sessions could not be read. */
  readonly error?: string;
  readonly onRetry?: () => void;
}

/** What the sidebar offers for managing workspaces; absent where the frame has no host to change (previews). */
export interface WorkspaceTools {
  readonly onNewWorkspace: () => void;
  /** The "…" menu of one workspace section; `onOpenMemory` opens that workspace's Memory slot. */
  readonly renderMenu: (workspace: WorkspaceItem, actions: { readonly onOpenMemory: () => void }) => ReactNode;
  /** A hook, called once per workspace row: how many memory entries wait for review, undefined while unknown. */
  readonly useUnverifiedMemoryCount: (workspaceId: string) => number | undefined;
  /**
   * A hook, called once per workspace row: why a session cannot start in this workspace, null when it can.
   * It is the frame's only way to read a workspace's roots, which the sidebar's own data does not carry.
   */
  readonly useNewSessionBlock: (workspaceId: string) => string | null;
}

export interface FrameData {
  readonly workspaceTools?: WorkspaceTools;
  readonly status?: FrameDataStatus;
  readonly workspaces: readonly WorkspaceItem[];
  readonly sessions: readonly SessionItem[];
  readonly initialPanes: readonly NewPaneInput[];
  /** The panes a preset change fills empty slots with. */
  readonly fillPanes: readonly NewPaneInput[];
}
