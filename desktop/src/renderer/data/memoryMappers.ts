// Proto to view-model mappers for fugue.memory.v1. Pure functions only.

import {
  type MemoryAnchorStatus,
  MemoryAuthor,
  type MemoryEntry,
  MemoryFreshness,
  type MemoryHistoryEntry,
  MemoryImportChoice,
  MemoryImportClass,
  type MemoryImportPreviewItem,
  MemoryKind,
  MemoryOperation,
  type MemoryProvenance,
  type MemorySearchResult,
  MemoryValidity,
} from "../../gen/fugue/memory/v1/memory_pb";
import type {
  MemoryAnchorVM,
  MemoryAuthorVM,
  MemoryEntryVM,
  MemoryFreshnessVM,
  MemoryImportChoiceVM,
  MemoryImportClassVM,
  MemoryImportItemVM,
  MemoryKindVM,
  MemoryOperationVM,
  MemoryProvenanceVM,
  MemoryRevisionVM,
  MemorySearchHitVM,
  MemoryValidityVM,
} from "./memoryTypes";

export const timestampMs = (t: { readonly seconds: bigint; readonly nanos: number } | undefined): number =>
  t ? Number(t.seconds) * 1000 + Math.floor(t.nanos / 1e6) : 0;

const KIND_TO_VM: Readonly<Partial<Record<MemoryKind, MemoryKindVM>>> = {
  [MemoryKind.PINNED]: "pinned",
  [MemoryKind.FACT]: "fact",
  [MemoryKind.DECISION]: "decision",
  [MemoryKind.CONVENTION]: "convention",
  [MemoryKind.HOWTO]: "howto",
  [MemoryKind.NOTE]: "note",
};

export const kindFromProto = (kind: MemoryKind): MemoryKindVM => KIND_TO_VM[kind] ?? "note";

export const kindToProto = (kind: MemoryKindVM): MemoryKind =>
  ({
    pinned: MemoryKind.PINNED,
    fact: MemoryKind.FACT,
    decision: MemoryKind.DECISION,
    convention: MemoryKind.CONVENTION,
    howto: MemoryKind.HOWTO,
    note: MemoryKind.NOTE,
  })[kind];

// An unspecified author means a host older than the field; it is shown as an agent, the case that asks for review.
export const authorFromProto = (author: MemoryAuthor): MemoryAuthorVM => (author === MemoryAuthor.USER ? "user" : "agent");

export const authorToProto = (author: MemoryAuthorVM): MemoryAuthor => (author === "user" ? MemoryAuthor.USER : MemoryAuthor.AGENT);

export function validityFromProto(validity: MemoryValidity): MemoryValidityVM {
  if (validity === MemoryValidity.SUPERSEDED) return "superseded";
  if (validity === MemoryValidity.INVALID) return "invalid";
  return "valid";
}

export const validityToProto = (validity: MemoryValidityVM): MemoryValidity =>
  ({ valid: MemoryValidity.VALID, superseded: MemoryValidity.SUPERSEDED, invalid: MemoryValidity.INVALID })[validity];

export function freshnessFromProto(freshness: MemoryFreshness): MemoryFreshnessVM {
  if (freshness === MemoryFreshness.FRESH) return "fresh";
  if (freshness === MemoryFreshness.STALE) return "stale";
  return "unknown";
}

function operationFromProto(op: MemoryOperation): MemoryOperationVM {
  if (op === MemoryOperation.UPDATE) return "update";
  if (op === MemoryOperation.INVALIDATE) return "invalidate";
  if (op === MemoryOperation.RESTORE) return "restore";
  if (op === MemoryOperation.VERIFY) return "verify";
  return "add";
}

function provenanceFromProto(p: MemoryProvenance | undefined): MemoryProvenanceVM {
  return { principal: p?.principal ?? "", sessionId: p?.sessionId ?? "", role: p?.role ?? "", runId: p?.runId ?? "", importFile: p?.importFile ?? "" };
}

const anchorFromStatus = (a: MemoryAnchorStatus): MemoryAnchorVM => ({ rootName: a.rootName, relPath: a.relPath, freshness: freshnessFromProto(a.freshness) });

export function entryFromProto(entry: MemoryEntry): MemoryEntryVM {
  // The status list is the live one; a host that sent only the stored anchors still shows them, as unknown.
  const anchors =
    entry.anchorStatuses.length > 0
      ? entry.anchorStatuses.map(anchorFromStatus)
      : entry.anchors.map((a): MemoryAnchorVM => ({ rootName: a.rootName, relPath: a.relPath, freshness: "unknown" }));
  return {
    id: entry.id,
    workspaceId: entry.workspaceId,
    kind: kindFromProto(entry.kind),
    label: entry.label,
    summary: entry.summary,
    body: entry.body,
    keywords: [...entry.keywords],
    anchors,
    author: authorFromProto(entry.author),
    verified: entry.verified,
    validity: validityFromProto(entry.validity),
    invalidReason: entry.invalidReason,
    supersededBy: entry.supersededBy,
    provenance: provenanceFromProto(entry.provenance),
    revision: Number(entry.revision),
    updatedAtMs: timestampMs(entry.updatedAt),
    freshness: freshnessFromProto(entry.freshness),
  };
}

export function revisionFromProto(h: MemoryHistoryEntry): MemoryRevisionVM {
  return {
    revision: Number(h.revision),
    op: operationFromProto(h.op),
    kind: kindFromProto(h.kind),
    label: h.label,
    summary: h.summary,
    body: h.body,
    keywords: [...h.keywords],
    author: authorFromProto(h.author),
    verified: h.verified,
    validity: validityFromProto(h.validity),
    invalidReason: h.invalidReason,
    provenance: provenanceFromProto(h.provenance),
    writtenAtMs: timestampMs(h.writtenAt),
  };
}

export const searchHitFromProto = (r: MemorySearchResult): MemorySearchHitVM => ({ id: r.id, snippet: r.snippet, approximate: r.approximate });

const IMPORT_CLASS: Readonly<Partial<Record<MemoryImportClass, MemoryImportClassVM>>> = {
  [MemoryImportClass.ADD]: "add",
  [MemoryImportClass.SKIP]: "skip",
  [MemoryImportClass.CONFLICT]: "conflict",
  [MemoryImportClass.LABEL_CONFLICT]: "label_conflict",
  [MemoryImportClass.REJECTED]: "rejected",
};

const CHOICE_TO_VM: Readonly<Partial<Record<MemoryImportChoice, MemoryImportChoiceVM>>> = {
  [MemoryImportChoice.KEEP_LOCAL]: "keep_local",
  [MemoryImportChoice.TAKE_IMPORTED]: "take_imported",
  [MemoryImportChoice.KEEP_BOTH]: "keep_both",
  [MemoryImportChoice.SKIP]: "skip",
  [MemoryImportChoice.RENAME]: "rename",
};

export const importChoiceToProto = (choice: MemoryImportChoiceVM): MemoryImportChoice =>
  ({
    keep_local: MemoryImportChoice.KEEP_LOCAL,
    take_imported: MemoryImportChoice.TAKE_IMPORTED,
    keep_both: MemoryImportChoice.KEEP_BOTH,
    skip: MemoryImportChoice.SKIP,
    rename: MemoryImportChoice.RENAME,
  })[choice];

export function importItemFromProto(item: MemoryImportPreviewItem): MemoryImportItemVM {
  return {
    itemId: item.itemId,
    entryId: item.entryId,
    label: item.label,
    itemClass: IMPORT_CLASS[item.itemClass] ?? "rejected",
    defaultChoice: CHOICE_TO_VM[item.defaultChoice] ?? "skip",
    rejectReason: item.rejectReason,
    local: item.local ? entryFromProto(item.local) : null,
    imported: item.imported ? entryFromProto(item.imported) : null,
  };
}
