// The public shape of CodeEditor and CodeCompare (ui-kit §6.30). Nothing here imports CodeMirror, so the callers can
// hold these types without pulling the editor into their bundle; the editor itself is a lazy chunk.

/** What an editor keeps while it is not on screen: its document, undo history, selection and the saved text. Opaque to callers. */
export interface CodeEditorSnapshot {
  readonly state: unknown;
  readonly baseline: unknown;
  readonly caret: number;
  readonly scrollTop: number;
}

export interface CodeEditorHandle {
  /** The whole buffer, exactly as typed. */
  text(): string;
  /** True when the buffer differs from the text last marked saved. */
  isModified(): boolean;
  /** `text` was written to disk: it becomes the saved text. Returns true when the buffer still differs from it (something was typed meanwhile). */
  markSaved(text: string): boolean;
  /**
   * Replaces the buffer with `text` as the smallest change (one span), so the caret and the scroll position stay where they
   * were. It is not an edit of the user: it is not undoable and does not count as typing. `asSaved` also makes it the saved text.
   */
  replaceText(text: string, asSaved: boolean): void;
  /** Replaces the buffer as an edit the user can undo (the result of a Compare). */
  applyText(text: string): void;
  snapshot(): CodeEditorSnapshot;
  focus(): void;
  /** Moves the caret to a 1-based line and optional column and scrolls it into view. */
  goTo(line: number, column?: number): void;
}

export interface CodeEditorProps {
  /** The text to start from; ignored when `snapshot` is given. */
  readonly text: string;
  readonly snapshot?: CodeEditorSnapshot | undefined;
  /** The file's name; its extension picks the language pack, which loads on demand. */
  readonly fileName: string;
  readonly readOnly?: boolean;
  /** The buffer keeps every carriage return as a character instead of treating it as a line break (a file with mixed line endings). */
  readonly preserveCarriageReturns?: boolean;
  /** Caret offset and scroll position to start from when there is no snapshot. */
  readonly caret?: number;
  readonly scrollTop?: number;
  readonly onModifiedChange?: (modified: boolean) => void;
  /** The user typed, pasted, deleted or undid something. */
  readonly onUserEdit?: () => void;
  readonly onSave?: () => void;
  /** The caret or the scroll position moved. Fires often: the owner coalesces. */
  readonly onViewChange?: () => void;
  readonly ref?: React.Ref<CodeEditorHandle>;
  readonly className?: string;
  readonly "aria-label"?: string;
}

export interface CodeCompareHandle {
  /** The right-hand text as it is now, after the user copied hunks into it. */
  mergedText(): string;
}

export interface CodeCompareProps {
  readonly original: string;
  readonly modified: string;
  readonly fileName: string;
  readonly preserveCarriageReturns?: boolean;
  readonly ref?: React.Ref<CodeCompareHandle>;
  readonly className?: string;
}
