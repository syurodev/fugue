import type { ComponentType } from "react";

export type SlotKind =
  | "session"
  | "inbox"
  | "tasks"
  | "workitems"
  | "accounts"
  | "vault"
  | "ssh"
  | "database"
  | "api"
  | "settings"
  | "memory"
  | "subagents"
  | "file"
  | "empty";

/** What a draft session starts with when it is opened from another session: its vendor, model, effort and root. Never persisted. */
export interface DraftSeed {
  readonly vendor: string;
  readonly model: string;
  readonly effort: string;
  readonly rootName: string;
  /** The first message, as when a work item opens a session with its key prefilled. */
  readonly prompt?: string;
}

/** One open file of a File slot. The path as the transcript wrote it is its identity: opening it again focuses its tab. */
export interface FileTab {
  readonly path: string;
  /** The line to scroll to, and the end of the range when the reference names one. */
  readonly line?: number;
  readonly lineEnd?: number;
  /** The 1-based column of a definition that was opened here (FUG-268); not kept in the layout. */
  readonly column?: number;
  /** Counts the definitions opened in this tab, so opening the same place again still moves the editor's caret; not kept in the layout. */
  readonly jump?: number;
  /** The unified diff of the tool call that edited the file: a Diff view is offered beside the file when present. */
  readonly diff?: string;
  /** The caret (a character offset) and the scroll position the editor had in this tab: restored with the layout, never the text itself (FE-07). */
  readonly caret?: number;
  readonly scrollTop?: number;
  /**
   * What a `.sql` file runs against (FUG-293): the connection and the schema or database the user chose in the bar. It is the tab's own
   * app state, kept in the layout: never written into the file.
   */
  readonly sql?: SqlFileChoice;
}

export interface SqlFileChoice {
  readonly connectionId: string;
  /** The schema or database the session defaults to; "" is the connection's own. */
  readonly schema: string;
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
  /** On a File pane: the open files, in tab order, and the path of the active one. */
  readonly files?: readonly FileTab[];
  readonly activeFile?: string;
  /** On a File pane opened with no session (a new `.sql` file from the Database tree): the workspace root its files are in. */
  readonly rootName?: string;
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
  /** The kind's name: the slot header icon's accessible name and tooltip. */
  readonly label: string;
  readonly icon: ComponentType<SlotIconProps>;
  readonly Slot: ComponentType<SlotProps>;
  /**
   * The pane's title already names the kind and what it is about ("Memory · fugue"), so the frame draws the title
   * alone: no subtitle repeating it.
   */
  readonly titleNamesKind?: boolean;
  /** The sidebar the frame shows while this section is active (absent: the frame keeps the sessions sidebar). */
  readonly Sidebar?: ComponentType;
}
