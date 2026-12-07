// View-models and the failure type of the workspace memory client
// (fugue.memory.v1). Views see these, never a proto message: enums become
// words, bigint revisions and Timestamps become numbers.

import { Code, ConnectError } from "@connectrpc/connect";
import { publicCodeOf } from "../rpc/errorDetails";

export type MemoryKindVM = "pinned" | "fact" | "decision" | "convention" | "howto" | "note";
export type MemoryAuthorVM = "user" | "agent";
export type MemoryValidityVM = "valid" | "superseded" | "invalid";
export type MemoryFreshnessVM = "fresh" | "stale" | "unknown";
export type MemoryOperationVM = "add" | "update" | "invalidate" | "restore" | "verify";
export type MemoryImportClassVM = "add" | "skip" | "conflict" | "label_conflict" | "rejected";
export type MemoryImportChoiceVM = "keep_local" | "take_imported" | "keep_both" | "skip" | "rename";

export const MEMORY_KINDS: readonly MemoryKindVM[] = ["pinned", "fact", "decision", "convention", "howto", "note"];

export interface MemoryProvenanceVM {
  readonly principal: string;
  readonly sessionId: string;
  readonly role: string;
  readonly runId: string;
  readonly importFile: string;
}

export interface MemoryAnchorVM {
  readonly rootName: string;
  readonly relPath: string;
  /** Freshness of this anchor; `unknown` for a history snapshot, which carries no live status. */
  readonly freshness: MemoryFreshnessVM;
}

export interface MemoryEntryVM {
  readonly id: string;
  readonly workspaceId: string;
  readonly kind: MemoryKindVM;
  readonly label: string;
  readonly summary: string;
  readonly body: string;
  readonly keywords: readonly string[];
  readonly anchors: readonly MemoryAnchorVM[];
  readonly author: MemoryAuthorVM;
  readonly verified: boolean;
  readonly validity: MemoryValidityVM;
  readonly invalidReason: string;
  readonly supersededBy: string;
  readonly provenance: MemoryProvenanceVM;
  readonly revision: number;
  readonly updatedAtMs: number;
  readonly freshness: MemoryFreshnessVM;
}

/** One immutable revision of an entry. */
export interface MemoryRevisionVM {
  readonly revision: number;
  readonly op: MemoryOperationVM;
  readonly kind: MemoryKindVM;
  readonly label: string;
  readonly summary: string;
  readonly body: string;
  readonly keywords: readonly string[];
  readonly author: MemoryAuthorVM;
  readonly verified: boolean;
  readonly validity: MemoryValidityVM;
  readonly invalidReason: string;
  readonly provenance: MemoryProvenanceVM;
  readonly writtenAtMs: number;
}

export interface MemorySearchHitVM {
  readonly id: string;
  readonly snippet: string;
  readonly approximate: boolean;
}

export interface MemorySearchResultVM {
  readonly hits: readonly MemorySearchHitVM[];
  readonly approximate: boolean;
}

/** The user's edit of an entry; anchors stay as they are (the editor does not change them). */
export interface MemoryDraftVM {
  readonly kind: MemoryKindVM;
  readonly label: string;
  readonly summary: string;
  readonly body: string;
  readonly keywords: readonly string[];
}

export interface MemoryImportItemVM {
  readonly itemId: string;
  readonly entryId: string;
  readonly label: string;
  readonly itemClass: MemoryImportClassVM;
  readonly defaultChoice: MemoryImportChoiceVM;
  readonly rejectReason: string;
  readonly local: MemoryEntryVM | null;
  readonly imported: MemoryEntryVM | null;
}

export interface MemoryImportPreviewVM {
  readonly previewId: string;
  readonly workspaceName: string;
  readonly exportedAtMs: number;
  readonly items: readonly MemoryImportItemVM[];
}

/** What the user chose for one item; `newLabel` only with `rename`. */
export interface MemoryImportChoiceInput {
  readonly itemId: string;
  readonly choice: MemoryImportChoiceVM;
  readonly newLabel?: string;
}

export interface MemoryImportResultVM {
  readonly added: number;
  readonly updated: number;
  readonly skipped: number;
}

export type MemoryFailureKind =
  | "revision_conflict"
  | "contains_secret"
  | "label_taken"
  | "too_large"
  | "language"
  | "rate_limited"
  | "limit_reached"
  | "import_invalid"
  | "import_stale"
  | "not_found"
  | "vault_locked"
  | "unavailable"
  | "failed";

/** A memory call refused, classified by the host's public code only. */
export class MemoryFailure extends Error {
  readonly kind: MemoryFailureKind;
  readonly publicCode: string | undefined;

  constructor(kind: MemoryFailureKind, publicCode?: string) {
    super(publicCode ? `memory call failed: ${publicCode}` : "memory call failed");
    this.name = "MemoryFailure";
    this.kind = kind;
    this.publicCode = publicCode;
  }
}

const PUBLIC_CODES: Readonly<Record<string, MemoryFailureKind>> = {
  "memory.revision_conflict": "revision_conflict",
  "memory.contains_secret": "contains_secret",
  "memory.label_taken": "label_taken",
  "memory.too_large": "too_large",
  "memory.language": "language",
  "memory.rate_limited": "rate_limited",
  "memory.limit_reached": "limit_reached",
  "memory.import_invalid": "import_invalid",
  "memory.import_stale": "import_stale",
  "memory.not_found": "not_found",
  "vault.locked": "vault_locked",
};

export function classifyMemoryError(error: unknown): MemoryFailure {
  if (error instanceof MemoryFailure) return error;
  const failure = ConnectError.from(error);
  const code = publicCodeOf(failure);
  const kind = code === undefined ? undefined : PUBLIC_CODES[code];
  if (kind) return new MemoryFailure(kind, code);
  if (failure.code === Code.NotFound) return new MemoryFailure("not_found", code);
  if (failure.code === Code.Unavailable || failure.code === Code.DeadlineExceeded) return new MemoryFailure("unavailable", code);
  return new MemoryFailure("failed", code);
}

/** The text a view shows for a failure; the host's own message is never used. */
export function memoryFailureText(failure: MemoryFailure): string {
  const TEXT: Readonly<Record<MemoryFailureKind, string>> = {
    revision_conflict: "This entry changed while you were editing it.",
    contains_secret: "The entry looks like it contains a secret, so it was not saved. Remove it and try again.",
    label_taken: "Another entry in this workspace already uses that label.",
    too_large: "A field is over its size limit.",
    language: "Entries are written in English. Most of this text is not.",
    rate_limited: "Too many memory writes in a short time. Try again later.",
    limit_reached: "This workspace reached its limit of memory entries.",
    import_invalid: "That file is not a valid Fugue memory export.",
    import_stale: "Memory changed after the preview was made.",
    not_found: "This entry no longer exists.",
    vault_locked: "The vault is locked, so memory is unavailable.",
    unavailable: "The host is unreachable.",
    failed: "The memory call failed.",
  };
  return TEXT[failure.kind];
}
