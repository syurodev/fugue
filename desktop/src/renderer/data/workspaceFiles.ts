// The editor's side of the Host API (FUG-264, file editor §5): the extended read, the conditional save and the set of
// files this window has open, plus the change events of those files. File content and paths never go into an error
// message; a failure is a typed reason.

import { ConnectError } from "@connectrpc/connect";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { publicCodeOf } from "../rpc/errorDetails";
import type { WorkspaceClient } from "./workspaceMappers";

export type LineEnding = "lf" | "crlf" | "mixed";

/** A file read for editing: the text as the buffer holds it, and what the host needs back to restore the rest on save. */
export interface EditableFile {
  readonly content: string;
  /** The stamp the next save is based on: the SHA-256 of the bytes on disk, empty when the file is too large to hash. */
  readonly version: string;
  readonly size: number;
  readonly mtimeNs: number;
  readonly lineEnding: LineEnding;
  readonly bom: boolean;
  readonly finalNewline: boolean;
  /** Set when the file can be shown but not edited; `readOnlyReason` says why (`root_read_only`, `protected_path`, `too_large`). */
  readonly readOnly: boolean;
  readonly readOnlyReason: string;
  readonly language: string;
}

export interface SavedFile {
  readonly version: string;
  readonly size: number;
  readonly mtimeNs: number;
}

export type WorkspaceFileFailure = "invalid" | "exists" | "not_found" | "outside_root" | "not_text" | "read_only" | "too_large" | "changed" | "failed";

export class WorkspaceFileError extends Error {
  constructor(
    readonly reason: WorkspaceFileFailure,
    /** For `changed`: the version on disk now; empty when the file is gone. */
    readonly currentVersion?: string,
  ) {
    super(`workspace file not handled: ${reason}`);
    this.name = "WorkspaceFileError";
  }
}

const FAILURES: Readonly<Record<string, WorkspaceFileFailure>> = {
  "workspace.file_exists": "exists",
  "workspace.create_invalid": "invalid",
  "workspace.file_not_found": "not_found",
  "workspace.path_outside_root": "outside_root",
  "workspace.path_denied": "outside_root",
  "workspace.not_text": "not_text",
  "workspace.file_read_only": "read_only",
  "workspace.file_too_large": "too_large",
  "workspace.file_changed": "changed",
};

const LINE_ENDINGS: ReadonlySet<string> = new Set<LineEnding>(["lf", "crlf", "mixed"]);

function failureOf(error: unknown): WorkspaceFileError {
  if (error instanceof WorkspaceFileError) return error;
  const code = publicCodeOf(error);
  const reason = (code && FAILURES[code]) || "failed";
  if (reason === "changed" && error instanceof ConnectError) {
    return new WorkspaceFileError(reason, error.findDetails(ErrorDetailSchema)[0]?.currentVersion ?? "");
  }
  return new WorkspaceFileError(reason);
}

export interface WriteRequest {
  readonly workspaceId: string;
  readonly rootName: string;
  readonly path: string;
  readonly baseVersion: string;
  /** The buffer exactly as the editor holds it; the host restores the line endings, the BOM and the final newline. */
  readonly content: string;
}

/**
 * A new query file: its place in a writable root. The host creates only an empty `.sql` file with a plain name outside hidden folders and
 * node_modules, and never replaces a file that exists, so `content` is "" (the host refuses any text).
 */
export interface CreateRequest {
  readonly workspaceId: string;
  readonly rootName: string;
  /** Relative to the root; the host makes the folders above it. */
  readonly path: string;
  readonly content: string;
}

/** One file the window has open, as `SetOpenFiles` names it. */
export interface OpenFileRef {
  readonly workspaceId: string;
  readonly rootName: string;
  readonly path: string;
}

/**
 * What the host kept of a file from the start of the agent turn that last changed it (file editor §4.4, FE-14): the baseline of
 * File | Diff. `none` is "no turn of this session changed it, or the host no longer holds it"; `too_large` is "it was over the
 * host's limit, so no baseline is kept".
 */
export type TurnBaseline =
  | { readonly status: "none" | "too_large"; readonly turnId: string }
  | { readonly status: "available"; readonly turnId: string; readonly content: string; readonly existed: boolean };

export const NO_TURN_BASELINE: TurnBaseline = { status: "none", turnId: "" };

export interface WorkspaceFileEditor {
  read(workspaceId: string, rootName: string, path: string): Promise<EditableFile>;
  /** The file's baseline for the diff. A failure of any kind is "none": the diff then falls back to the last version the tab saw. */
  readTurnBaseline(sessionId: string, workspaceId: string, rootName: string, path: string): Promise<TurnBaseline>;
  write(request: WriteRequest): Promise<SavedFile>;
  /** Creates a file that does not exist yet (FUG-293). Fails with `exists` when anything is at the path. */
  create(request: CreateRequest): Promise<SavedFile>;
  setOpenFiles(windowId: string, files: readonly OpenFileRef[]): Promise<void>;
}

export function createWorkspaceFileEditor(client: WorkspaceClient, newCommandId: () => string = () => crypto.randomUUID()): WorkspaceFileEditor {
  return {
    async read(workspaceId, rootName, path) {
      try {
        const res = await client.readWorkspaceFile({ workspaceId, rootName, path, startLine: 0n, endLine: 0n });
        if (!LINE_ENDINGS.has(res.lineEnding)) throw new WorkspaceFileError("failed");
        return {
          content: res.content,
          version: res.version,
          size: Number(res.size),
          mtimeNs: Number(res.mtimeNs),
          lineEnding: res.lineEnding as LineEnding,
          bom: res.bom,
          finalNewline: res.finalNewline,
          readOnly: res.readOnly || res.truncated,
          readOnlyReason: res.readOnlyReason || (res.truncated ? "too_large" : ""),
          language: res.language,
        };
      } catch (error) {
        throw failureOf(error);
      }
    },
    async write({ workspaceId, rootName, path, baseVersion, content }) {
      try {
        const res = await client.writeWorkspaceFile({ commandId: newCommandId(), workspaceId, rootName, path, baseVersion, content });
        return { version: res.version, size: Number(res.size), mtimeNs: Number(res.mtimeNs) };
      } catch (error) {
        throw failureOf(error);
      }
    },
    async create({ workspaceId, rootName, path, content }) {
      try {
        const res = await client.createWorkspaceFile({ workspaceId, rootName, path, content });
        return { version: res.version, size: Number(res.size), mtimeNs: Number(res.mtimeNs) };
      } catch (error) {
        throw failureOf(error);
      }
    },
    async readTurnBaseline(sessionId, workspaceId, rootName, path) {
      try {
        const res = await client.readTurnBaseline({ sessionId, workspaceId, rootName, path });
        if (res.status === "available") return { status: "available", turnId: res.turnId, content: res.content, existed: res.fileExisted };
        return { status: res.status === "too_large" ? "too_large" : "none", turnId: res.turnId };
      } catch {
        return NO_TURN_BASELINE;
      }
    },
    async setOpenFiles(windowId, files) {
      await client.setOpenFiles({ windowId, files: files.map((f) => ({ workspaceId: f.workspaceId, rootName: f.rootName, path: f.path })) });
    },
  };
}

/** One `file_changed` event of the `workspace_files` topic: identity and stamp, never content. */
export interface FileChange {
  readonly workspaceId: string;
  readonly rootName: string;
  readonly path: string;
  /** Empty for a deletion, and for a file too large to hash. */
  readonly version: string;
  readonly size: number;
  readonly mtimeNs: number;
  readonly deleted: boolean;
}

/** What a listener hears: a change, or "events were lost, check everything you hold". */
export type FileWatchEvent = { readonly kind: "changed"; readonly change: FileChange } | { readonly kind: "resync" };

const text = new TextDecoder();

/** The change a `file_changed` payload carries, or null when it is not one. */
export function parseFileChange(payload: Uint8Array): FileChange | null {
  let wire: Record<string, unknown>;
  try {
    wire = JSON.parse(text.decode(payload)) as Record<string, unknown>;
  } catch {
    return null;
  }
  if (typeof wire.workspace_id !== "string" || typeof wire.root_name !== "string" || typeof wire.path !== "string" || wire.path === "") return null;
  return {
    workspaceId: wire.workspace_id,
    rootName: wire.root_name,
    path: wire.path,
    version: typeof wire.version === "string" ? wire.version : "",
    size: typeof wire.size === "number" ? wire.size : 0,
    mtimeNs: typeof wire.mtime_ns === "number" ? wire.mtime_ns : 0,
    deleted: wire.deleted === true,
  };
}

export interface FileWatch {
  emit(event: FileWatchEvent): void;
  subscribe(listener: (event: FileWatchEvent) => void): () => void;
}

export function createFileWatch(): FileWatch {
  const listeners = new Set<(event: FileWatchEvent) => void>();
  return {
    emit: (event) => {
      for (const l of [...listeners]) l(event);
    },
    subscribe: (listener) => {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
  };
}

/**
 * The files this window has open, as the host wants them: one list for the whole window, replaced on every call. Each File slot
 * reports its own files; the registry sends their union, once per burst of changes, and again when asked (the host drops a
 * window's list when its connection closes).
 */
export interface OpenFilesRegistry {
  set(owner: string, files: readonly OpenFileRef[]): void;
  remove(owner: string): void;
  /** Sends the list again (a new connection). */
  resend(): void;
}

export function createOpenFilesRegistry(
  send: (files: readonly OpenFileRef[]) => Promise<void>,
  schedule: (run: () => void) => void = queueMicrotask,
  onError: (error: unknown) => void = () => undefined,
): OpenFilesRegistry {
  const owners = new Map<string, readonly OpenFileRef[]>();
  let sent = "";
  let queued = false;
  const key = (f: OpenFileRef) => `${f.workspaceId}\u0000${f.rootName}\u0000${f.path}`;
  const flush = (force: boolean) => {
    queued = false;
    const union = new Map<string, OpenFileRef>();
    for (const files of owners.values()) for (const f of files) union.set(key(f), f);
    const list = [...union.values()];
    const signature = [...union.keys()].sort().join("\u0001");
    if (!force && signature === sent) return;
    sent = signature;
    send(list).catch((error: unknown) => {
      sent = "";
      onError(error);
    });
  };
  const queue = () => {
    if (queued) return;
    queued = true;
    schedule(() => flush(false));
  };
  return {
    set(owner, files) {
      owners.set(owner, files);
      queue();
    },
    remove(owner) {
      if (owners.delete(owner)) queue();
    },
    resend: () => flush(true),
  };
}
