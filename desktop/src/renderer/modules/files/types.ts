/** Where a file opens: the File slot of this session, as a tab (or focused when it is already one). */
export interface OpenFileRequest {
  readonly sessionId: string;
  readonly workspaceId: string;
  /** The path the tab carries (see `tabPathFor`). */
  readonly path: string;
  /** Open beside the current slot instead of beside the session. */
  readonly side: boolean;
}

/** What the frame tells the Files rail about the window: the session whose File slot receives files. */
export interface FilesSelection {
  readonly sessionId?: string;
  readonly workspaceId?: string;
}
