// The state of one tab of the File slot while it can be edited (FUG-265, file editor §4.2, §4.3). It is plain TypeScript:
// the buffer itself lives in the CodeMirror editor and is reached through a small handle, everything else (the version the
// next save is based on, what the disk did since, the banners) is decided here so it can be tested without a DOM.
//
// The rule behind it all (FE-05): the user's buffer is never replaced and the disk is never overwritten without the user
// having seen the change. A clean tab follows the disk; a dirty one asks; a save is conditional on the version the buffer
// came from, and after "Keep mine" it is an explicit Overwrite of the version the user has been shown.

import type { CodeEditorSnapshot } from "../../../kit";
import type { EditableFile, FileChange, LineEnding, SavedFile, TurnBaseline, WorkspaceFileFailure } from "../../data";
import { NO_TURN_BASELINE, WorkspaceFileError } from "../../data";

/** The part of the editor the controller drives. */
export interface BufferHandle {
  text(): string;
  /** `text` is what was written. Returns true when the buffer still differs from it (typed during the save). */
  markSaved(text: string): boolean;
  replaceText(text: string, asSaved: boolean): void;
  applyText(text: string): void;
  snapshot(): CodeEditorSnapshot;
  goTo(line: number, column?: number): void;
}

export interface ControllerDeps {
  /** Reads the file again for editing (the host's extended read). */
  read(): Promise<EditableFile>;
  /** Saves the buffer if the disk still holds `baseVersion`. */
  write(baseVersion: string, content: string): Promise<SavedFile>;
  /** A view-only tab learned its file changed: read it again. */
  refreshView(): void;
  /** The host's copy of the file from the start of the agent turn that last changed it (FUG-266). Absent: the host keeps none. */
  readBaseline?(): Promise<TurnBaseline>;
}

/**
 * What File | Diff compares the buffer with (file editor §4.4, FE-14). `turn` is the file as it was when the agent turn that
 * last changed it started, from the host's turn-start snapshot. Without one, `seen` is the last version this tab showed before
 * the change it learned of. `too_large` means the host kept no copy because the file was over its limit; `none` means there is
 * nothing to compare with. `revision` changes when the baseline is replaced, so the editor starts its diff again from it.
 */
export type DiffBase =
  | { readonly kind: "none" }
  | { readonly kind: "too_large" }
  | { readonly kind: "turn"; readonly text: string; readonly turnId: string; readonly existed: boolean; readonly revision: string }
  | { readonly kind: "seen"; readonly text: string; readonly revision: string };

export type EditPhase = "view" | "loading" | "edit";
export type DiskState = "synced" | "changed" | "deleted";
export type SaveOutcome = "saved" | "blocked" | "failed" | "idle";

export interface EditSnapshot {
  readonly phase: EditPhase;
  /** Why the file cannot be edited, when the host said so after Edit was pressed. */
  readonly readOnlyReason: string;
  /** Edit was pressed and the read failed. */
  readonly loadFailure: WorkspaceFileFailure | "";
  readonly lineEnding: LineEnding;
  readonly modified: boolean;
  readonly saving: boolean;
  readonly disk: DiskState;
  /** "Keep mine" was chosen: the next save is an explicit Overwrite. */
  readonly keptMine: boolean;
  readonly compare: boolean;
  readonly updatedByAgent: boolean;
  /** The last save did not happen, and why. */
  readonly saveError: "" | "too_large" | "read_only" | "failed";
  /** What the editor starts from when it mounts: the text, or the state it kept while the tab was in the background. */
  readonly start: { readonly text: string; readonly snapshot: CodeEditorSnapshot | undefined; readonly caret: number; readonly scrollTop: number };
  /** The disk's version while the tab is in conflict with it: the text Compare shows. */
  readonly diskText: string;
  /** What File | Diff compares the buffer with. */
  readonly diffBase: DiffBase;
}

export class FileTabController {
  private baseVersion = "";
  private lastSaveVersion = "";
  private diskVersion = "";
  private diskText = "";
  private lineEnding: LineEnding = "lf";
  private text = "";
  private kept: CodeEditorSnapshot | undefined;
  /** The buffer of a tab that is in the background and has unsaved changes: what saving it writes. */
  private keptText: string | undefined;
  private caret = 0;
  private scrollTop = 0;
  private handle: BufferHandle | null = null;
  private pending: FileChange[] = [];
  private readGeneration = 0;
  /** The host's baseline and how many times it was replaced; the last version the tab saw before a change, and the same count. */
  private hostBaseline: TurnBaseline = NO_TURN_BASELINE;
  private hostRevision = 0;
  private baselineGeneration = 0;
  private seen: string | undefined;
  private seenRevision = 0;
  private current: EditSnapshot;
  private readonly listeners = new Set<() => void>();
  private state = {
    phase: "view" as EditPhase,
    readOnlyReason: "",
    loadFailure: "" as WorkspaceFileFailure | "",
    modified: false,
    saving: false,
    disk: "synced" as DiskState,
    keptMine: false,
    compare: false,
    updatedByAgent: false,
    saveError: "" as EditSnapshot["saveError"],
  };

  constructor(
    private readonly deps: ControllerDeps,
    /** Where the caret and scroll were when the layout was saved. */
    start: { readonly caret: number; readonly scrollTop: number } = { caret: 0, scrollTop: 0 },
  ) {
    this.caret = start.caret;
    this.scrollTop = start.scrollTop;
    this.current = this.build();
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };

  getSnapshot = (): EditSnapshot => this.current;

  private build(): EditSnapshot {
    return {
      ...this.state,
      lineEnding: this.lineEnding,
      start: { text: this.text, snapshot: this.kept, caret: this.caret, scrollTop: this.scrollTop },
      diskText: this.diskText,
      diffBase: this.diffBase(),
    };
  }

  private diffBase(): DiffBase {
    const host = this.hostBaseline;
    if (host.status === "available") {
      return { kind: "turn", text: host.content, turnId: host.turnId, existed: host.existed, revision: `turn:${host.turnId}:${this.hostRevision}` };
    }
    if (host.status === "too_large") return { kind: "too_large" };
    if (this.seen !== undefined) return { kind: "seen", text: this.seen, revision: `seen:${this.seenRevision}` };
    return { kind: "none" };
  }

  /** Reads the host's baseline for this file again (the tab opened, the agent changed the file, a turn ended). */
  async refreshBaseline(): Promise<void> {
    if (!this.deps.readBaseline) return;
    const generation = ++this.baselineGeneration;
    let next = NO_TURN_BASELINE;
    try {
      next = await this.deps.readBaseline();
    } catch {
      // No baseline: the diff falls back to the last version the tab saw.
    }
    if (generation !== this.baselineGeneration || sameBaseline(this.hostBaseline, next)) return;
    this.hostBaseline = next;
    this.hostRevision++;
    this.commit();
  }

  /** The tab showed `text`, in the buffer's form, and now learns the file changed: it is the fallback baseline. */
  noteSeen(text: string): void {
    if (this.seen === text) return;
    this.seen = text;
    this.seenRevision++;
    this.commit();
  }

  private commit(patch: Partial<typeof this.state> = {}): void {
    this.state = { ...this.state, ...patch };
    this.current = this.build();
    for (const l of [...this.listeners]) l();
  }

  /** True when closing the tab would lose typing. */
  get dirty(): boolean {
    return this.state.phase === "edit" && this.state.modified;
  }

  /** Edit was pressed: reads the file for editing; the tab turns to the editor unless the host says it is read-only. */
  async startEdit(): Promise<void> {
    if (this.state.phase !== "view") return;
    this.commit({ phase: "loading", loadFailure: "", readOnlyReason: "" });
    try {
      const file = await this.deps.read();
      if (file.readOnly) {
        this.commit({ phase: "view", readOnlyReason: file.readOnlyReason || "read_only" });
        return;
      }
      this.adopt(file);
      this.kept = undefined;
      this.commit({ phase: "edit", modified: false, disk: "synced", keptMine: false, compare: false, updatedByAgent: false, saveError: "" });
    } catch (error) {
      const reason = error instanceof WorkspaceFileError ? error.reason : "failed";
      this.commit({ phase: "view", loadFailure: reason, ...(reason === "outside_root" ? { readOnlyReason: "outside_root" } : {}) });
    }
  }

  private adopt(file: EditableFile): void {
    this.text = file.content;
    this.baseVersion = file.version;
    this.lineEnding = file.lineEnding;
    this.diskVersion = file.version;
    this.diskText = file.content;
  }

  /** The editor mounted. */
  attach(handle: BufferHandle): void {
    this.handle = handle;
    this.keptText = undefined;
  }

  /** The editor is going away (another tab was chosen): keep its state for later and remember where the caret and scroll were. */
  detach(): void {
    const handle = this.handle;
    this.handle = null;
    if (!handle || this.state.phase !== "edit") return;
    const snap = handle.snapshot();
    this.kept = snap;
    this.caret = snap.caret;
    this.scrollTop = snap.scrollTop;
    this.text = "";
    this.keptText = this.state.modified ? handle.text() : undefined;
    this.commit();
  }

  /** The buffer as it is now, for the language server; undefined while the editor is not mounted. */
  bufferText(): string | undefined {
    return this.handle?.text();
  }

  /** Moves the editor's caret to a 1-based line and column (a definition was opened in this tab). */
  goTo(line: number, column: number): void {
    this.handle?.goTo(line, column);
  }

  /** The caret and scroll of the tab right now, for the layout. */
  viewState(): { readonly caret: number; readonly scrollTop: number } {
    if (this.handle) {
      const snap = this.handle.snapshot();
      return { caret: snap.caret, scrollTop: snap.scrollTop };
    }
    return { caret: this.caret, scrollTop: this.scrollTop };
  }

  modifiedChanged(modified: boolean): void {
    if (this.state.modified !== modified) this.commit({ modified, ...(modified ? { saveError: "" as const } : {}) });
  }

  /** The user typed: the "Updated by agent" chip goes. */
  userEdited(): void {
    if (this.state.updatedByAgent) this.commit({ updatedByAgent: false });
  }

  dismissChip(): void {
    if (this.state.updatedByAgent) this.commit({ updatedByAgent: false });
  }

  /** A view-only tab shows what the agent changed: the chip, once the new text is in. `previous` is what it showed before, in the buffer's form. */
  markViewUpdated(previous: string): void {
    if (this.state.phase !== "view") return;
    this.seen = previous;
    this.seenRevision++;
    if (!this.state.updatedByAgent) this.commit({ updatedByAgent: true });
    else this.commit();
  }

  // --- saving ---------------------------------------------------------------------------------------------

  /** Ctrl/Cmd+S and the Save button. Never writes over a change on disk that the user has not dealt with. */
  async save(): Promise<SaveOutcome> {
    const { phase, saving, disk, keptMine } = this.state;
    if (phase !== "edit" || saving || (!this.handle && this.keptText === undefined)) return "idle";
    if (disk === "deleted" || disk === "changed" || keptMine) return "blocked";
    return this.write(this.baseVersion);
  }

  /** The explicit Overwrite after "Keep mine": saves on top of the disk version the user was shown. */
  async overwrite(): Promise<SaveOutcome> {
    const { phase, saving, disk, keptMine } = this.state;
    if (phase !== "edit" || saving || (!this.handle && this.keptText === undefined) || disk !== "changed" || !keptMine) return "idle";
    return this.write(this.diskVersion);
  }

  private async write(base: string): Promise<SaveOutcome> {
    const content = this.handle ? this.handle.text() : this.keptText;
    if (content === undefined) return "idle";
    this.commit({ saving: true, saveError: "" });
    try {
      const saved = await this.deps.write(base, content);
      this.lastSaveVersion = saved.version;
      this.baseVersion = saved.version;
      this.diskVersion = saved.version;
      this.diskText = content;
      // What was written is `content`, not whatever the buffer holds now: keys typed while the save was in flight stay unsaved.
      let modified = false;
      if (this.handle) modified = this.handle.markSaved(content);
      else if (this.keptText !== undefined && this.keptText !== content) modified = true;
      else {
        // Saved from the background: the editor state it kept no longer matches what is saved, so it starts again from the text.
        this.text = content;
        this.kept = undefined;
        this.keptText = undefined;
      }
      this.commit({ saving: false, modified, disk: "synced", keptMine: false, compare: false });
      this.drain();
      return "saved";
    } catch (error) {
      this.commit({ saving: false });
      const reason = error instanceof WorkspaceFileError ? error.reason : "failed";
      if (reason === "changed") {
        const current = error instanceof WorkspaceFileError ? (error.currentVersion ?? "") : "";
        if (current === "") this.commit({ disk: "deleted", keptMine: false });
        else void this.reconcile();
        this.drain();
        return "blocked";
      }
      if (reason === "not_found") this.commit({ disk: "deleted", keptMine: false });
      else this.commit({ saveError: reason === "too_large" ? "too_large" : reason === "read_only" ? "read_only" : "failed" });
      this.drain();
      return "failed";
    }
  }

  /** Events that came in while a save was in flight: the echo of that save is among them and is dropped by version. */
  private drain(): void {
    const queued = this.pending;
    this.pending = [];
    for (const change of queued) this.onDiskChange(change);
  }

  // --- changes on disk ------------------------------------------------------------------------------------

  /** `SetOpenFiles` named this tab's file and the host reported a change. */
  onDiskChange(change: FileChange): void {
    if (this.state.phase === "view") {
      this.deps.refreshView();
      return;
    }
    if (this.state.phase !== "edit") return;
    if (this.state.saving) {
      this.pending.push(change);
      return;
    }
    // Our own write: the version it returned. Nothing to do, however many times the host says it.
    if (change.version !== "" && change.version === this.lastSaveVersion && this.state.disk === "synced") return;
    if (change.deleted) {
      this.readGeneration++;
      if (this.state.disk !== "deleted") this.commit({ disk: "deleted", keptMine: false, compare: false });
      return;
    }
    if (change.version !== "" && change.version === this.baseVersion) {
      // The stamp moved but the bytes are what we hold (touch, or the disk went back to them): nothing else to do.
      if (this.state.disk !== "synced") this.commit({ disk: "synced", keptMine: false, compare: false });
      return;
    }
    if (change.version !== "" && change.version === this.diskVersion && this.state.disk === "changed") return;
    void this.reconcile();
  }

  /** Every file this window holds may have changed (the event stream was lost). */
  recheck(): void {
    if (this.state.phase === "view") this.deps.refreshView();
    else if (this.state.phase === "edit" && !this.state.saving) void this.reconcile();
  }

  /** Reads the file and decides what the change means for this buffer. */
  private async reconcile(): Promise<void> {
    const generation = ++this.readGeneration;
    let file: EditableFile;
    try {
      file = await this.deps.read();
    } catch (error) {
      if (generation !== this.readGeneration) return;
      if (error instanceof WorkspaceFileError && error.reason === "not_found") this.commit({ disk: "deleted", keptMine: false, compare: false });
      return;
    }
    if (generation !== this.readGeneration || this.state.phase !== "edit") return;
    if (file.version === this.baseVersion && file.version !== "") {
      if (this.state.disk !== "synced") this.commit({ disk: "synced", keptMine: false, compare: false });
      return;
    }
    this.lineEnding = file.lineEnding;
    if (!this.state.modified) {
      // Clean: follow the disk, silently, with the smallest change so the caret and scroll stay. What the tab showed until now
      // is the last version it saw: the fallback baseline of the diff.
      if (this.diskText !== file.content) {
        this.seen = this.diskText;
        this.seenRevision++;
      }
      this.baseVersion = file.version;
      this.lastSaveVersion = "";
      this.diskVersion = file.version;
      this.diskText = file.content;
      if (this.handle) this.handle.replaceText(file.content, true);
      else {
        this.text = file.content;
        this.kept = undefined;
      }
      this.commit({ disk: "synced", keptMine: false, compare: false, updatedByAgent: true });
      return;
    }
    if (file.version === this.diskVersion && this.state.disk === "changed") return;
    this.diskVersion = file.version;
    this.diskText = file.content;
    this.commit({ disk: "changed", keptMine: false });
  }

  // --- the choices of the Changed-on-disk banner ----------------------------------------------------------

  /** Reload: the user's changes are dropped and the buffer becomes what is on disk. */
  reload(): void {
    if (this.state.phase !== "edit" || this.state.disk !== "changed") return;
    this.baseVersion = this.diskVersion;
    this.lastSaveVersion = "";
    if (this.handle) this.handle.replaceText(this.diskText, true);
    else {
      this.text = this.diskText;
      this.kept = undefined;
    }
    this.commit({ disk: "synced", keptMine: false, compare: false, modified: false, updatedByAgent: false });
  }

  /** Keep mine: the buffer stays; the next save is an explicit Overwrite. */
  keepMine(): void {
    if (this.state.disk === "changed") this.commit({ keptMine: true, compare: false });
  }

  openCompare(): void {
    if (this.state.disk === "changed") this.commit({ compare: true });
  }

  closeCompare(): void {
    if (this.state.compare) this.commit({ compare: false });
  }

  /** The result of a Compare goes into the buffer as one undoable edit; saving it is still an explicit Overwrite of what was compared. */
  applyCompare(merged: string): void {
    if (!this.state.compare) return;
    this.handle?.applyText(merged);
    this.commit({ compare: false, keptMine: true });
  }
}

function sameBaseline(a: TurnBaseline, b: TurnBaseline): boolean {
  if (a.status !== b.status || a.turnId !== b.turnId) return false;
  return a.status !== "available" || (b.status === "available" && a.content === b.content && a.existed === b.existed);
}
