// What a module may add to the File slot's editor without the File module knowing it (FUG-293). A module cannot import another module, so the
// registry hands the File module its addons: the Database module's `.sql` support is one. An addon wraps the editing surface of the files it
// matches (a bar above, a panel below), gives the editor what it needs (the SQL dialect, completion, Run) and holds work that a closing tab
// must ask about (an open transaction). The File module stays one editor; an addon adds an extension and never forks it.

import type { ComponentType, ReactNode } from "react";
import type { CodeEditorHandle, SqlEditorProps } from "../../kit";
import type { FileTab } from "./types";

/** The buffer of the tab the addon is attached to. The addon reads and marks it; it never writes the file. */
export interface FileEditorAccess {
  /** The editor, or null while it is not mounted (the tab is in the viewer, or the editor is loading). */
  handle(): CodeEditorHandle | null;
  /** The text of the buffer, or "" while it is not mounted. */
  text(): string;
}

/** What the addon gives the editor. */
export interface FileEditorExtras {
  readonly sql?: SqlEditorProps;
}

export interface FileAddonFrameProps {
  /** The File slot's id, with `path` the identity of the tab. */
  readonly slotId: string;
  readonly tab: FileTab;
  readonly workspaceId: string;
  readonly rootName: string;
  readonly fileName: string;
  readonly editor: FileEditorAccess;
  /** The editor is on screen (the tab is in edit mode): Run needs it. */
  readonly editing: boolean;
  /** Keeps something about the tab in the layout. */
  readonly onTabChange: (patch: Partial<FileTab>) => void;
  /** The editing surface, given the extras to hand the editor. */
  readonly children: (extras: FileEditorExtras) => ReactNode;
}

export interface FileAddon {
  readonly id: string;
  matches(fileName: string): boolean;
  readonly Frame: ComponentType<FileAddonFrameProps>;
  /** The tab was closed, or the slot went: release what the tab held (a database session, which rolls back an open transaction). */
  release(slotId: string, path: string): void;
  /** Whether the tab holds work that closing would lose (an open transaction). */
  holds(slotId: string, path: string): boolean;
  /** Ends what the tab holds the way the user chose: true when it ended. A transaction is rolled back. */
  endHeld(slotId: string, path: string): Promise<boolean>;
}

/** The addon that takes a file, by its name. */
export function findFileAddon(addons: readonly FileAddon[], fileName: string): FileAddon | undefined {
  return addons.find((a) => a.matches(fileName));
}
