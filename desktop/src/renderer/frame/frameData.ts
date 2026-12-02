// The data the app frame shows. The frame takes it as props, so it never
// reaches for sample data itself; the caller decides where the data comes from.

import type { NewPaneInput } from "../slot";
import type { SessionItem, WorkspaceItem } from "./types";

export interface FrameData {
  readonly workspaces: readonly WorkspaceItem[];
  readonly sessions: readonly SessionItem[];
  readonly initialPanes: readonly NewPaneInput[];
  /** The panes a preset change fills empty slots with. */
  readonly fillPanes: readonly NewPaneInput[];
}
