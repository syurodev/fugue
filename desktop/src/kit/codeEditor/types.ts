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
  /** Keeps every hunk of the diff: the baseline becomes the buffer. The buffer's text does not change. */
  acceptAll(): void;
  /** Puts the baseline's text back in every hunk of the diff, as one edit the user can undo. */
  rejectAll(): void;
}

/** What the editor shows its text against: the diff of File | Diff (file editor §4.4). */
export interface CodeDiffProps {
  /** The text the buffer is compared with, in the buffer's form (LF line endings, no final newline). */
  readonly baseline: string;
  readonly layout: "unified" | "split";
  /** Each hunk gets Accept and Reject, and Accept all and Reject all work. Off for a file that cannot be edited. */
  readonly reviewable: boolean;
  /** Changes when `baseline` is replaced by another one; the editor then starts the diff again from it. */
  readonly revision: string;
  /** Milliseconds the diff may take; past it a coarser diff is shown. */
  readonly timeoutMs: number;
}

/** A position in the buffer for go to definition: a zero-based line and a character counted in UTF-16 code units. */
export interface DefinitionAt {
  readonly line: number;
  readonly character: number;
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
  /** F12 at the caret, or Ctrl or Cmd with a click, asks for the definition of the name there (file editor §6). */
  readonly onGoToDefinition?: (at: DefinitionAt) => void;
  /** Shows the text against a baseline (unified, or side by side in a pair of editors). Absent: a plain editor. */
  readonly diff?: CodeDiffProps | undefined;
  /** How many hunks the diff has now; called when it changes and when the diff turns on or off. */
  readonly onHunksChange?: (count: number) => void;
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

/** One suggestion of a CodeLine: `label` is what the list shows, `apply` what is inserted (a quoted name needs its quotes). */
export interface CodeLineSuggestion {
  readonly label: string;
  readonly apply: string;
  readonly detail?: string;
}

/** A one-line code input (the WHERE bar of the table workbench): SQL colours, name completion, Enter submits, a paste is one line. */
export interface CodeLineProps {
  readonly value: string;
  readonly onChange: (text: string) => void;
  /** Enter, when no suggestion is chosen. */
  readonly onSubmit: (text: string) => void;
  readonly suggestions: readonly CodeLineSuggestion[];
  readonly placeholder?: string;
  /** The file name that picks the language pack, such as `filter.sql`. */
  readonly languageFile?: string;
  readonly "aria-label": string;
  readonly invalid?: boolean;
  readonly className?: string;
}
