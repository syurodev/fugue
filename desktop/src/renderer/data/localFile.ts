// The local file read behind file references (FUG-261, host-api §5.4). The renderer never reads the disk: every
// preview comes from this one read-only call. Neither the path nor the content is ever put in an error message.

import { ConnectError } from "@connectrpc/connect";
import { publicCodeOf } from "../rpc/errorDetails";
import type { WorkspaceClient } from "./workspaceMappers";

export type LocalFileKind = "text" | "binary" | "too_large" | "directory";

export interface LocalFileVM {
  readonly kind: LocalFileKind;
  /** The text of a `text` file (the requested lines when a range was asked); empty otherwise. */
  readonly content: string;
  readonly totalLines: number;
  readonly language: string;
  /** The content is a range of the file, not the whole of it. */
  readonly truncated: boolean;
  readonly sizeBytes: number;
  /** The canonical absolute path: what the open, reveal and copy actions use. */
  readonly resolvedPath: string;
  /** The path relative to the workspace root that holds the file; empty outside every root. */
  readonly rootRelativePath: string;
}

/** Why the file is not shown: it does not exist (or is not a file or folder), the host refuses the path, or the host did not answer. */
export type LocalFileFailure = "not_found" | "denied" | "failed";

export class LocalFileError extends Error {
  constructor(readonly reason: LocalFileFailure) {
    super(`local file not read: ${reason}`);
    this.name = "LocalFileError";
  }
}

const FAILURES: Readonly<Record<string, LocalFileFailure>> = {
  "workspace.file_not_found": "not_found",
  "workspace.path_outside_root": "denied",
  "workspace.path_denied": "denied",
};

const KINDS: ReadonlySet<string> = new Set<LocalFileKind>(["text", "binary", "too_large", "directory"]);

export interface LocalFileRange {
  readonly start: number;
  readonly end: number;
}

/** Reads one file through the host. Rejects with a `LocalFileError`. */
export function createLocalFileReader(client: WorkspaceClient) {
  return async (workspaceId: string, rootName: string, path: string, range?: LocalFileRange): Promise<LocalFileVM> => {
    try {
      const res = await client.readLocalFile({ workspaceId, rootName, path, startLine: BigInt(range?.start ?? 0), endLine: BigInt(range?.end ?? 0) });
      if (!KINDS.has(res.kind)) throw new LocalFileError("failed");
      return {
        kind: res.kind as LocalFileKind,
        content: res.content,
        totalLines: Number(res.totalLines),
        language: res.language,
        truncated: res.truncated,
        sizeBytes: Number(res.sizeBytes),
        resolvedPath: res.resolvedPath,
        rootRelativePath: res.rootRelativePath,
      };
    } catch (error) {
      if (error instanceof LocalFileError) throw error;
      const code = error instanceof ConnectError ? publicCodeOf(error) : undefined;
      throw new LocalFileError((code && FAILURES[code]) || "failed");
    }
  };
}

/** The reasons a missing file shows as plain text: it was asked for and the host said it is not there. */
const MISSING_TTL_MS = 30_000;
const missing = new Map<string, number>();
const listeners = new Set<() => void>();

/** Remembers that the host said this reference does not exist, so its badge turns to plain text until the entry expires. */
export function markFileMissing(key: string, now: number = Date.now()): void {
  missing.set(key, now + MISSING_TTL_MS);
  for (const l of [...listeners]) l();
}

export function forgetFileMissing(key: string): void {
  if (missing.delete(key)) for (const l of [...listeners]) l();
}

/** True while the host's "not found" for this reference is fresh. Reading it subscribes to nothing, so an idle badge costs nothing. */
export function isFileMissing(key: string, now: number = Date.now()): boolean {
  const until = missing.get(key);
  if (until === undefined) return false;
  if (until <= now) {
    missing.delete(key);
    return false;
  }
  return true;
}

export function subscribeFileMissing(listener: () => void): () => void {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}
