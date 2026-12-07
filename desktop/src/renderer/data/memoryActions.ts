// Reads and writes for workspace memory (fugue.memory.v1). Every call is
// classified into a MemoryFailure; the views never see a proto message. The
// host owns every rule (CAS, secret scan, verified flag): this layer only
// shapes requests and answers.

import { create } from "@bufbuild/protobuf";
import type { Client } from "@connectrpc/connect";
import { MemoryAnchorInputSchema, type MemoryService, WriteEntryOp } from "../../gen/fugue/memory/v1/memory_pb";
import {
  authorToProto,
  entryFromProto,
  importChoiceToProto,
  importItemFromProto,
  kindToProto,
  revisionFromProto,
  searchHitFromProto,
  timestampMs,
  validityToProto,
} from "./memoryMappers";
import {
  classifyMemoryError,
  type MemoryAuthorVM,
  type MemoryDraftVM,
  type MemoryEntryVM,
  type MemoryImportChoiceInput,
  type MemoryImportPreviewVM,
  type MemoryImportResultVM,
  type MemoryKindVM,
  type MemoryRevisionVM,
  type MemorySearchResultVM,
  type MemoryValidityVM,
} from "./memoryTypes";

/** Filters the host applies to a search (the list filters itself, from one full read). */
export interface MemorySearchFilter {
  readonly kind?: MemoryKindVM;
  readonly verified?: boolean;
  readonly author?: MemoryAuthorVM;
  readonly validity?: MemoryValidityVM;
  /** Also search invalid and superseded entries. */
  readonly includeInvalid?: boolean;
}

/** The most hits one search asks for (the host's own ceiling, workspace-memory §5). */
export const MEMORY_SEARCH_LIMIT = 30;

export interface MemoryActions {
  /** Every entry of the workspace, invalid and superseded ones included. */
  list(workspaceId: string): Promise<readonly MemoryEntryVM[]>;
  /** The valid entries that are not verified yet: the number the sidebar shows. */
  listUnverified(workspaceId: string): Promise<readonly MemoryEntryVM[]>;
  search(workspaceId: string, query: string, filter: MemorySearchFilter): Promise<MemorySearchResultVM>;
  get(workspaceId: string, id: string): Promise<MemoryEntryVM>;
  history(workspaceId: string, id: string): Promise<readonly MemoryRevisionVM[]>;
  /** A user write: the host marks the entry verified. */
  add(workspaceId: string, draft: MemoryDraftVM): Promise<MemoryEntryVM>;
  /** Anchors are sent back as they are, so an edit of the text never drops them. */
  update(workspaceId: string, entry: MemoryEntryVM, draft: MemoryDraftVM): Promise<MemoryEntryVM>;
  invalidate(workspaceId: string, entry: MemoryEntryVM, reason: string): Promise<MemoryEntryVM>;
  verify(workspaceId: string, entry: MemoryEntryVM): Promise<MemoryEntryVM>;
  /** Restores a stored revision as a new write; `current` supplies the revision the host checks. */
  restore(workspaceId: string, current: MemoryEntryVM, revision: number): Promise<MemoryEntryVM>;
  exportMarkdown(workspaceId: string): Promise<Uint8Array>;
  previewImport(workspaceId: string, content: Uint8Array): Promise<MemoryImportPreviewVM>;
  applyImport(workspaceId: string, previewId: string, choices: readonly MemoryImportChoiceInput[], importFile: string): Promise<MemoryImportResultVM>;
}

async function classified<T>(call: Promise<T>): Promise<T> {
  try {
    return await call;
  } catch (error) {
    throw classifyMemoryError(error);
  }
}

export function createMemoryActions(client: Client<typeof MemoryService>): MemoryActions {
  const entryOf = async (call: Promise<{ readonly entry?: Parameters<typeof entryFromProto>[0] }>): Promise<MemoryEntryVM> => {
    const res = await classified(call);
    if (!res.entry) throw classifyMemoryError(new Error("the host answered without an entry"));
    return entryFromProto(res.entry);
  };
  const anchorInputs = (entry: MemoryEntryVM) => entry.anchors.map((a) => create(MemoryAnchorInputSchema, { rootName: a.rootName, relPath: a.relPath }));

  return {
    async list(workspaceId) {
      const res = await classified(client.listEntries({ workspaceId }));
      return res.entries.map(entryFromProto);
    },
    async listUnverified(workspaceId) {
      const res = await classified(client.listEntries({ workspaceId, verified: false, validity: validityToProto("valid") }));
      return res.entries.map(entryFromProto);
    },
    async search(workspaceId, query, filter) {
      const res = await classified(
        client.searchEntries({
          workspaceId,
          query,
          limit: MEMORY_SEARCH_LIMIT,
          includeInvalid: filter.includeInvalid ?? false,
          ...(filter.kind ? { kind: kindToProto(filter.kind) } : {}),
          ...(filter.verified === undefined ? {} : { verified: filter.verified }),
          ...(filter.author ? { author: authorToProto(filter.author) } : {}),
          ...(filter.validity ? { validity: validityToProto(filter.validity) } : {}),
        }),
      );
      return { hits: res.results.map(searchHitFromProto), approximate: res.approximate };
    },
    get: (workspaceId, id) => entryOf(client.getEntry({ workspaceId, id })),
    async history(workspaceId, id) {
      const res = await classified(client.getEntryHistory({ workspaceId, entryId: id }));
      return res.history.map(revisionFromProto);
    },
    add: (workspaceId, draft) =>
      entryOf(
        client.writeEntry({
          workspaceId,
          op: WriteEntryOp.ADD,
          kind: kindToProto(draft.kind),
          label: draft.label,
          summary: draft.summary,
          body: draft.body,
          keywords: [...draft.keywords],
        }),
      ),
    update: (workspaceId, entry, draft) =>
      entryOf(
        client.writeEntry({
          workspaceId,
          op: WriteEntryOp.UPDATE,
          id: entry.id,
          expectedRevision: BigInt(entry.revision),
          kind: kindToProto(draft.kind),
          label: draft.label,
          summary: draft.summary,
          body: draft.body,
          keywords: [...draft.keywords],
          anchors: anchorInputs(entry),
        }),
      ),
    invalidate: (workspaceId, entry, reason) =>
      entryOf(client.writeEntry({ workspaceId, op: WriteEntryOp.INVALIDATE, id: entry.id, expectedRevision: BigInt(entry.revision), reason })),
    verify: (workspaceId, entry) => entryOf(client.verifyEntry({ workspaceId, id: entry.id, expectedRevision: BigInt(entry.revision) })),
    restore: (workspaceId, current, revision) =>
      entryOf(client.restoreEntry({ workspaceId, id: current.id, restoreRevision: BigInt(revision), expectedRevision: BigInt(current.revision) })),
    async exportMarkdown(workspaceId) {
      const res = await classified(client.exportMemory({ workspaceId }));
      return res.content;
    },
    async previewImport(workspaceId, content) {
      const res = await classified(client.previewImport({ workspaceId, content }));
      return {
        previewId: res.previewId,
        workspaceName: res.workspaceName,
        exportedAtMs: timestampMs(res.exportedAt),
        items: res.items.map(importItemFromProto),
      };
    },
    async applyImport(workspaceId, previewId, choices, importFile) {
      const res = await classified(
        client.applyImport({
          workspaceId,
          previewId,
          importFile,
          choices: choices.map((c) => ({ itemId: c.itemId, choice: importChoiceToProto(c.choice), newLabel: c.newLabel ?? "" })),
        }),
      );
      return { added: res.added, updated: res.updated, skipped: res.skipped };
    },
  };
}
