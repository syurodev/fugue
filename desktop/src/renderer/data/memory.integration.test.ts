import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { Code } from "@connectrpc/connect";
import { describe, expect, it } from "vitest";
import {
  type ApplyImportRequest,
  ApplyImportResponseSchema,
  ExportMemoryResponseSchema,
  GetEntryHistoryResponseSchema,
  GetEntryResponseSchema,
  ListEntriesResponseSchema,
  MemoryAuthor,
  type MemoryEntry,
  MemoryEntrySchema,
  MemoryFreshness,
  MemoryImportChoice,
  MemoryImportClass,
  MemoryKind,
  MemoryOperation,
  MemoryValidity,
  PreviewImportResponseSchema,
  type RestoreEntryRequest,
  RestoreEntryResponseSchema,
  SearchEntriesResponseSchema,
  type VerifyEntryRequest,
  VerifyEntryResponseSchema,
  WriteEntryOp,
  type WriteEntryRequest,
  WriteEntryResponseSchema,
} from "../../gen/fugue/memory/v1/memory_pb";
import { hostError } from "../../testing/fakeHost";
import { queryKeys } from "./queryKeys";
import { startDataLayer } from "./testing/dataHarness";

function wireEntry(over: MessageInitShape<typeof MemoryEntrySchema> = {}): MemoryEntry {
  return create(MemoryEntrySchema, {
    id: "e1",
    workspaceId: "ws-1",
    kind: MemoryKind.FACT,
    label: "build",
    summary: "How to build",
    body: "run `task build`",
    keywords: ["make"],
    anchors: [{ rootName: "core", relPath: "Taskfile.yml", contentHash: "abc" }],
    anchorStatuses: [{ rootName: "core", relPath: "Taskfile.yml", contentHash: "abc", freshness: MemoryFreshness.STALE }],
    author: MemoryAuthor.AGENT,
    verified: false,
    validity: MemoryValidity.VALID,
    provenance: { principal: "session", sessionId: "01JSESSIONXYZ", role: "worker" },
    revision: 3n,
    updatedAt: { seconds: 1_800_000_000n, nanos: 0 },
    freshness: MemoryFreshness.STALE,
    ...over,
  } as MessageInitShape<typeof MemoryEntrySchema>);
}

describe("workspace memory over the fake host (FUG-210)", () => {
  it("maps an entry: enums to words, the live anchor status, provenance and time", async () => {
    const layer = await startDataLayer({ memory: { listEntries: () => create(ListEntriesResponseSchema, { entries: [wireEntry()] }) } });
    await layer.connected();
    const [e] = await layer.data.memory.list("ws-1");
    expect(e).toMatchObject({
      id: "e1",
      kind: "fact",
      author: "agent",
      verified: false,
      validity: "valid",
      freshness: "stale",
      revision: 3,
      updatedAtMs: 1_800_000_000_000,
      anchors: [{ rootName: "core", relPath: "Taskfile.yml", freshness: "stale" }],
      provenance: { sessionId: "01JSESSIONXYZ", role: "worker" },
    });
  });

  it("reads the unverified count from valid, unverified entries only", async () => {
    const asked: unknown[] = [];
    const layer = await startDataLayer({
      memory: {
        listEntries: (req) => {
          asked.push([req.workspaceId, req.verified, req.validity]);
          return create(ListEntriesResponseSchema, { entries: [wireEntry(), wireEntry({ id: "e2" })] });
        },
      },
    });
    await layer.connected();
    expect(await layer.data.memory.listUnverified("ws-1")).toHaveLength(2);
    expect(asked).toEqual([["ws-1", false, MemoryValidity.VALID]]);
  });

  it("searches with the filters the host understands and keeps the approximate flag", async () => {
    let seen: unknown;
    const layer = await startDataLayer({
      memory: {
        searchEntries: (req) => {
          seen = [req.query, req.kind, req.verified, req.includeInvalid, req.limit];
          return create(SearchEntriesResponseSchema, { results: [{ id: "e1", snippet: "…build…", approximate: true }], approximate: true });
        },
      },
    });
    await layer.connected();
    const res = await layer.data.memory.search("ws-1", "bild", { kind: "fact", verified: false, includeInvalid: true });
    expect(seen).toEqual(["bild", MemoryKind.FACT, false, true, 30]);
    expect(res).toEqual({ hits: [{ id: "e1", snippet: "…build…", approximate: true }], approximate: true });
  });

  it("edits with the revision the user saw and sends the anchors back so the edit does not drop them", async () => {
    const writes: WriteEntryRequest[] = [];
    const layer = await startDataLayer({
      memory: {
        listEntries: () => create(ListEntriesResponseSchema, { entries: [wireEntry()] }),
        writeEntry: (req) => {
          writes.push(req);
          return create(WriteEntryResponseSchema, { entry: wireEntry({ revision: 4n, verified: true, author: MemoryAuthor.USER }) });
        },
      },
    });
    await layer.connected();
    const [current] = await layer.data.memory.list("ws-1");
    if (!current) throw new Error("no entry");
    const saved = await layer.data.memory.update("ws-1", current, { kind: "decision", label: "build", summary: "s", body: "b", keywords: ["k"] });
    expect(writes).toHaveLength(1);
    expect(writes[0]).toMatchObject({ op: WriteEntryOp.UPDATE, id: "e1", expectedRevision: 3n, kind: MemoryKind.DECISION, body: "b", keywords: ["k"] });
    expect(writes[0]?.anchors.map((a) => [a.rootName, a.relPath])).toEqual([["core", "Taskfile.yml"]]);
    expect(saved).toMatchObject({ revision: 4, verified: true, author: "user" });
  });

  it("answers a stale revision with a revision_conflict failure, and the current entry can be read to re-apply", async () => {
    const layer = await startDataLayer({
      memory: {
        listEntries: () => create(ListEntriesResponseSchema, { entries: [wireEntry()] }),
        writeEntry: () => {
          throw hostError("memory.revision_conflict", Code.Aborted, "memory.revision_conflict");
        },
        getEntry: () => create(GetEntryResponseSchema, { entry: wireEntry({ revision: 5n, body: "someone else's text" }) }),
      },
    });
    await layer.connected();
    const [current] = await layer.data.memory.list("ws-1");
    if (!current) throw new Error("no entry");
    const draft = { kind: "fact", label: "build", summary: "s", body: "mine", keywords: [] } as const;
    await expect(layer.data.memory.update("ws-1", current, draft)).rejects.toMatchObject({ kind: "revision_conflict", publicCode: "memory.revision_conflict" });
    const newer = await layer.data.memory.get("ws-1", "e1");
    expect(newer).toMatchObject({ revision: 5, body: "someone else's text" });
    // Re-applying: the same draft on the newer revision.
    await expect(layer.data.memory.update("ws-1", newer, draft)).rejects.toMatchObject({ kind: "revision_conflict" });
  });

  it("verifies, invalidates and restores with the right call and revisions, and marks the workspace reads stale after each", async () => {
    const verifies: VerifyEntryRequest[] = [];
    const writes: WriteEntryRequest[] = [];
    const restores: RestoreEntryRequest[] = [];
    const layer = await startDataLayer({
      memory: {
        listEntries: () => create(ListEntriesResponseSchema, { entries: [wireEntry()] }),
        verifyEntry: (req) => {
          verifies.push(req);
          return create(VerifyEntryResponseSchema, { entry: wireEntry({ verified: true, revision: 4n }) });
        },
        writeEntry: (req) => {
          writes.push(req);
          return create(WriteEntryResponseSchema, { entry: wireEntry({ validity: MemoryValidity.INVALID, invalidReason: req.reason, revision: 4n }) });
        },
        restoreEntry: (req) => {
          restores.push(req);
          return create(RestoreEntryResponseSchema, { entry: wireEntry({ verified: true, revision: 5n }) });
        },
      },
    });
    await layer.connected();
    const [current] = await layer.data.memory.list("ws-1");
    if (!current) throw new Error("no entry");
    const qc = layer.data.queryClient;
    const stale = (key: readonly unknown[]) => qc.getQueryState(key)?.isInvalidated === true;
    const seed = () => {
      qc.setQueryData(queryKeys.memoryEntries("ws-1"), []);
      qc.setQueryData(queryKeys.memoryUnverified("ws-1"), 1);
      qc.setQueryData(queryKeys.memoryHistory("ws-1", "e1"), []);
    };

    seed();
    expect(await layer.data.memory.verify("ws-1", current)).toMatchObject({ verified: true, revision: 4 });
    expect(verifies).toMatchObject([{ workspaceId: "ws-1", id: "e1", expectedRevision: 3n }]);
    expect([queryKeys.memoryEntries("ws-1"), queryKeys.memoryUnverified("ws-1"), queryKeys.memoryHistory("ws-1", "e1")].map(stale)).toEqual([true, true, true]);

    seed();
    expect(await layer.data.memory.invalidate("ws-1", current, "outdated")).toMatchObject({ validity: "invalid", invalidReason: "outdated" });
    expect(writes).toMatchObject([{ op: WriteEntryOp.INVALIDATE, id: "e1", expectedRevision: 3n, reason: "outdated" }]);
    expect(stale(queryKeys.memoryEntries("ws-1"))).toBe(true);

    seed();
    expect(await layer.data.memory.restore("ws-1", current, 2)).toMatchObject({ revision: 5 });
    expect(restores).toMatchObject([{ id: "e1", restoreRevision: 2n, expectedRevision: 3n }]);
    expect(stale(queryKeys.memoryUnverified("ws-1"))).toBe(true);

    // Another workspace's reads stay as they were.
    qc.setQueryData(queryKeys.memoryEntries("ws-2"), []);
    await layer.data.memory.verify("ws-1", current);
    expect(stale(queryKeys.memoryEntries("ws-2"))).toBe(false);
  });

  it("marks the reads stale even when the host refuses the write", async () => {
    const layer = await startDataLayer({
      memory: {
        listEntries: () => create(ListEntriesResponseSchema, { entries: [wireEntry()] }),
        verifyEntry: () => {
          throw hostError("memory.revision_conflict", Code.Aborted, "memory.revision_conflict");
        },
      },
    });
    await layer.connected();
    const [current] = await layer.data.memory.list("ws-1");
    if (!current) throw new Error("no entry");
    layer.data.queryClient.setQueryData(queryKeys.memoryEntries("ws-1"), []);
    await expect(layer.data.memory.verify("ws-1", current)).rejects.toMatchObject({ kind: "revision_conflict" });
    expect(layer.data.queryClient.getQueryState(queryKeys.memoryEntries("ws-1"))?.isInvalidated).toBe(true);
  });

  it("maps the history, with the operation of each revision", async () => {
    const layer = await startDataLayer({
      memory: {
        getEntryHistory: () =>
          create(GetEntryHistoryResponseSchema, {
            history: [
              {
                entryId: "e1",
                revision: 1n,
                op: MemoryOperation.ADD,
                label: "build",
                body: "v1",
                author: MemoryAuthor.AGENT,
                writtenAt: { seconds: 1_800_000_000n, nanos: 0 },
              },
              { entryId: "e1", revision: 2n, op: MemoryOperation.RESTORE, label: "build", body: "v1", author: MemoryAuthor.USER, verified: true },
            ],
          }),
      },
    });
    await layer.connected();
    const history = await layer.data.memory.history("ws-1", "e1");
    expect(history.map((h) => [h.revision, h.op, h.author, h.verified])).toEqual([
      [1, "add", "agent", false],
      [2, "restore", "user", true],
    ]);
  });

  it("exports the file bytes and previews an import: classes, default choices and both versions", async () => {
    const bytes = new TextEncoder().encode("---\nformat: fugue-memory/1\n---\n");
    const layer = await startDataLayer({
      memory: {
        exportMemory: () => create(ExportMemoryResponseSchema, { content: bytes }),
        previewImport: (req) => {
          expect(req.content).toEqual(bytes);
          return create(PreviewImportResponseSchema, {
            previewId: "pv1",
            workspaceName: "fugue",
            exportedAt: { seconds: 1_800_000_000n, nanos: 0 },
            items: [
              {
                itemId: "i1",
                entryId: "e1",
                label: "build",
                itemClass: MemoryImportClass.CONFLICT,
                defaultChoice: MemoryImportChoice.TAKE_IMPORTED,
                local: wireEntry(),
                imported: wireEntry({ body: "other" }),
              },
              {
                itemId: "i2",
                entryId: "e2",
                label: "x",
                itemClass: MemoryImportClass.REJECTED,
                defaultChoice: MemoryImportChoice.SKIP,
                rejectReason: "contains a secret",
              },
            ],
          });
        },
      },
    });
    await layer.connected();
    expect(await layer.data.memory.exportMarkdown("ws-1")).toEqual(bytes);
    const preview = await layer.data.memory.previewImport("ws-1", bytes);
    expect(preview).toMatchObject({ previewId: "pv1", workspaceName: "fugue", exportedAtMs: 1_800_000_000_000 });
    expect(preview.items.map((i) => [i.itemId, i.itemClass, i.defaultChoice])).toEqual([
      ["i1", "conflict", "take_imported"],
      ["i2", "rejected", "skip"],
    ]);
    expect(preview.items[0]?.local?.body).toBe("run `task build`");
    expect(preview.items[0]?.imported?.body).toBe("other");
    expect(preview.items[1]?.rejectReason).toBe("contains a secret");
  });

  it("sends the per-item choices as MemoryImportItemChoice and marks reads stale; a stale preview is classified", async () => {
    const applies: ApplyImportRequest[] = [];
    const layer = await startDataLayer({
      memory: {
        applyImport: (req) => {
          applies.push(req);
          if (req.previewId === "old") throw hostError("memory.import_stale", Code.FailedPrecondition, "memory.import_stale");
          return create(ApplyImportResponseSchema, { added: 1, updated: 2, skipped: 3 });
        },
      },
    });
    await layer.connected();
    layer.data.queryClient.setQueryData(queryKeys.memoryEntries("ws-1"), []);
    const result = await layer.data.memory.applyImport(
      "ws-1",
      "pv1",
      [
        { itemId: "i1", choice: "keep_both" },
        { itemId: "i2", choice: "rename", newLabel: "build (imported)" },
        { itemId: "i3", choice: "skip" },
      ],
      "mem.md",
    );
    expect(result).toEqual({ added: 1, updated: 2, skipped: 3 });
    expect(applies[0]).toMatchObject({ workspaceId: "ws-1", previewId: "pv1", importFile: "mem.md" });
    expect(applies[0]?.choices.map((c) => [c.itemId, c.choice, c.newLabel])).toEqual([
      ["i1", MemoryImportChoice.KEEP_BOTH, ""],
      ["i2", MemoryImportChoice.RENAME, "build (imported)"],
      ["i3", MemoryImportChoice.SKIP, ""],
    ]);
    expect(layer.data.queryClient.getQueryState(queryKeys.memoryEntries("ws-1"))?.isInvalidated).toBe(true);
    await expect(layer.data.memory.applyImport("ws-1", "old", [], "mem.md")).rejects.toMatchObject({ kind: "import_stale", publicCode: "memory.import_stale" });
  });

  it("classifies the host's refusals by public code, and an unreachable host", async () => {
    const layer = await startDataLayer({
      memory: {
        writeEntry: (req) => {
          if (req.label === "secret") throw hostError("raw", Code.InvalidArgument, "memory.contains_secret");
          if (req.label === "taken") throw hostError("raw", Code.AlreadyExists, "memory.label_taken");
          if (req.label === "locked") throw hostError("raw", Code.FailedPrecondition, "vault.locked");
          throw hostError("raw", Code.Unavailable, "host.unavailable");
        },
      },
    });
    await layer.connected();
    const add = (label: string) => layer.data.memory.add("ws-1", { kind: "note", label, summary: "s", body: "", keywords: [] });
    await expect(add("secret")).rejects.toMatchObject({ kind: "contains_secret" });
    await expect(add("taken")).rejects.toMatchObject({ kind: "label_taken" });
    await expect(add("locked")).rejects.toMatchObject({ kind: "vault_locked" });
    await expect(add("other")).rejects.toMatchObject({ kind: "unavailable" });
  });
});
