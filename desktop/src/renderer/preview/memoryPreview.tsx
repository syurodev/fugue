// The wired app frame (HostFrame) over a memory host that keeps state, for the
// Memory slot's Playwright spec (FUG-210, WM-E08). Entries, their history and
// revisions change as the page's calls arrive; a spec can make the next call
// to a method fail, change an entry as an agent would, or let the host's
// memory move after an import preview. Query: `memory-preview=1`, `theme`, and
// `seed=empty` for a host with no entries at all.

import { create } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { useMemo } from "react";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import {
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
  RestoreEntryResponseSchema,
  SearchEntriesResponseSchema,
  VerifyEntryResponseSchema,
  WriteEntryOp,
  WriteEntryResponseSchema,
} from "../../gen/fugue/memory/v1/memory_pb";
import { HostDataProvider } from "../data";
import { HostFrame } from "../HostFrame";
import { type SeedEntry, type SeedKind, type SeedRevision, seedEntries, T0 } from "./memorySeed";
import { createPreviewHost, type PreviewHost } from "./previewHost";
import { transcriptScenario } from "./scenarios";

export interface MemoryPreviewControl {
  /** What the page asked the host to do, in order: `method:detail`. */
  readonly calls: string[];
  /** Makes the next call to `method` fail with the host's public code. */
  failNext(method: string, publicCode: string, code?: Code): void;
  /** An agent edits the entry: its revision and body move without the page asking. */
  changeElsewhere(id: string, body: string): void;
  /** Memory moves after an import preview was made, so the next ApplyImport is stale. */
  touchMemory(): void;
}

declare global {
  interface Window {
    __memoryPreview?: MemoryPreviewControl;
  }
}

const KIND: Readonly<Record<SeedKind, MemoryKind>> = {
  pinned: MemoryKind.PINNED,
  fact: MemoryKind.FACT,
  decision: MemoryKind.DECISION,
  convention: MemoryKind.CONVENTION,
  howto: MemoryKind.HOWTO,
  note: MemoryKind.NOTE,
};
const KIND_BACK = new Map(Object.entries(KIND).map(([name, value]) => [value, name as SeedKind]));
const OP: Readonly<Record<SeedRevision["op"], MemoryOperation>> = {
  add: MemoryOperation.ADD,
  update: MemoryOperation.UPDATE,
  invalidate: MemoryOperation.INVALIDATE,
  restore: MemoryOperation.RESTORE,
  verify: MemoryOperation.VERIFY,
};
const VALIDITY = { valid: MemoryValidity.VALID, invalid: MemoryValidity.INVALID, superseded: MemoryValidity.SUPERSEDED } as const;

const ts = (ms: number) => ({ seconds: BigInt(Math.floor(ms / 1000)), nanos: 0 });
const author = (a: "user" | "agent") => (a === "user" ? MemoryAuthor.USER : MemoryAuthor.AGENT);

function hostError(code: Code, publicCode: string): ConnectError {
  return new ConnectError(publicCode, code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);
}

function wire(e: SeedEntry): MemoryEntry {
  const stale = e.anchors.some((a) => a.freshness === "stale");
  return create(MemoryEntrySchema, {
    id: e.id,
    workspaceId: e.workspaceId,
    kind: KIND[e.kind],
    label: e.label,
    summary: e.summary,
    body: e.body,
    keywords: e.keywords,
    anchors: e.anchors.map((a) => ({ rootName: a.rootName, relPath: a.relPath, contentHash: "h" })),
    anchorStatuses: e.anchors.map((a) => ({
      rootName: a.rootName,
      relPath: a.relPath,
      contentHash: "h",
      freshness: a.freshness === "stale" ? MemoryFreshness.STALE : MemoryFreshness.FRESH,
    })),
    author: author(e.author),
    verified: e.verified,
    validity: VALIDITY[e.validity],
    invalidReason: e.invalidReason,
    provenance: e.sessionId ? { principal: "session", sessionId: e.sessionId, role: "lead" } : { principal: "local" },
    revision: BigInt(e.revision),
    updatedAt: ts(e.updatedAtMs),
    freshness: e.anchors.length === 0 ? MemoryFreshness.UNKNOWN : stale ? MemoryFreshness.STALE : MemoryFreshness.FRESH,
  });
}

const SEARCH_LIMIT_APPROX = 3;

function createHost(empty: boolean): PreviewHost {
  const entries: SeedEntry[] = empty ? [] : seedEntries();
  const calls: string[] = [];
  const failures = new Map<string, { publicCode: string; code: Code }>();
  // The import preview of a state is only good for that state (workspace-memory §9).
  let version = 1;
  let clock = T0 + 60_000;
  let counter = 100;
  const tick = () => (clock += 60_000);

  const guard = (method: string, detail: string) => {
    calls.push(`${method}:${detail}`);
    const planned = failures.get(method);
    if (planned) {
      failures.delete(method);
      throw hostError(planned.code, planned.publicCode);
    }
  };
  const find = (id: string): SeedEntry => {
    const found = entries.find((e) => e.id === id);
    if (!found) throw hostError(Code.NotFound, "memory.not_found");
    return found;
  };
  const checkRevision = (e: SeedEntry, expected: bigint) => {
    if (BigInt(e.revision) !== expected) throw hostError(Code.Aborted, "memory.revision_conflict");
  };
  const record = (e: SeedEntry, op: SeedRevision["op"], as: "user" | "agent") => {
    e.revision += 1;
    e.updatedAtMs = tick();
    e.author = as;
    e.history.push({ revision: e.revision, op, author: as, verified: e.verified, label: e.label, summary: e.summary, body: e.body, atMs: e.updatedAtMs });
    version += 1;
  };
  const requireFreeLabel = (label: string, except?: string) => {
    if (entries.some((x) => x.id !== except && x.validity === "valid" && x.label === label)) throw hostError(Code.AlreadyExists, "memory.label_taken");
  };

  const importItems = () => {
    const local = (label: string) => entries.find((e) => e.label === label);
    const conflictLocal = local("Commit messages");
    const skipLocal = local("Electron over Gio");
    const labelLocal = local("Run the desktop e2e");
    const imported = (e: SeedEntry, over: Partial<SeedEntry>) => wire({ ...e, ...over });
    const fresh = (id: string, label: string, summary: string, body: string): SeedEntry => ({
      ...(conflictLocal as SeedEntry),
      id,
      label,
      summary,
      body,
      anchors: [],
      keywords: [],
      author: "agent",
      verified: false,
      sessionId: "",
    });
    return [
      {
        itemId: "i1",
        entry: fresh("01JIMPORT000000000000000A1", "Release checklist", "Steps before tagging a release", "1. `task check`\n2. Update `docs/verification.md`"),
        cls: MemoryImportClass.ADD,
        def: MemoryImportChoice.TAKE_IMPORTED,
        local: undefined,
        reject: "",
      },
      conflictLocal && {
        itemId: "i2",
        entry: {
          ...conflictLocal,
          summary: "Conventional Commits, issue id last",
          body: "Use `feat(scope): title (FUG-123)`. Squash merges use the PR title.",
          updatedAtMs: conflictLocal.updatedAtMs + 2 * 86_400_000,
        },
        cls: MemoryImportClass.CONFLICT,
        def: MemoryImportChoice.TAKE_IMPORTED,
        local: conflictLocal,
        reject: "",
      },
      labelLocal && {
        itemId: "i3",
        entry: fresh("01JIMPORT000000000000000A3", "Run the desktop e2e", "Alternative e2e steps", "Run `bun run test:e2e`."),
        cls: MemoryImportClass.LABEL_CONFLICT,
        def: MemoryImportChoice.SKIP,
        local: labelLocal,
        reject: "",
      },
      skipLocal && { itemId: "i4", entry: skipLocal, cls: MemoryImportClass.SKIP, def: MemoryImportChoice.SKIP, local: skipLocal, reject: "" },
      {
        itemId: "i5",
        entry: fresh("01JIMPORT000000000000000A5", "Deploy notes", "Credentials for the staging host", "token: not-a-real-token"),
        cls: MemoryImportClass.REJECTED,
        def: MemoryImportChoice.SKIP,
        local: undefined,
        reject: "The entry contains a secret.",
      },
    ]
      .filter((x): x is NonNullable<typeof x> => Boolean(x))
      .map((x) => ({
        itemId: x.itemId,
        entryId: x.entry.id,
        label: x.entry.label,
        itemClass: x.cls,
        defaultChoice: x.def,
        rejectReason: x.reject,
        local: x.local ? wire(x.local) : undefined,
        imported: imported(x.entry, {}),
      }));
  };

  const host = createPreviewHost({
    ...transcriptScenario(false),
    tagSessions: true,
    sessions: [],
    memory: {
      listEntries: (req) => {
        guard("list", `${req.workspaceId}:${req.verified ?? "any"}`);
        const rows = entries.filter(
          (e) =>
            e.workspaceId === req.workspaceId &&
            (req.verified === undefined || e.verified === req.verified) &&
            (req.validity === MemoryValidity.UNSPECIFIED || VALIDITY[e.validity] === req.validity) &&
            (req.kind === MemoryKind.UNSPECIFIED || KIND[e.kind] === req.kind),
        );
        return create(ListEntriesResponseSchema, { entries: rows.map(wire) });
      },
      searchEntries: (req) => {
        guard("search", req.query);
        const q = req.query.toLowerCase();
        const pool = entries.filter((e) => e.workspaceId === req.workspaceId && (req.includeInvalid || e.validity === "valid"));
        const exact = pool.filter((e) => [e.label, e.summary, e.body, ...e.keywords].some((t) => t.toLowerCase().includes(q)));
        const approximate = exact.length === 0;
        const rows = approximate ? pool.filter((e) => e.label.toLowerCase().includes(q.slice(0, 3))).slice(0, SEARCH_LIMIT_APPROX) : exact;
        return create(SearchEntriesResponseSchema, {
          approximate,
          results: rows.map((e) => ({ id: e.id, label: e.label, kind: KIND[e.kind], summary: e.summary, snippet: e.summary, approximate })),
        });
      },
      getEntry: (req) => {
        guard("get", req.id);
        return create(GetEntryResponseSchema, { entry: wire(find(req.id)) });
      },
      getEntryHistory: (req) => {
        guard("history", req.entryId);
        const e = find(req.entryId);
        return create(GetEntryHistoryResponseSchema, {
          history: e.history.map((h) => ({
            entryId: e.id,
            workspaceId: e.workspaceId,
            revision: BigInt(h.revision),
            op: OP[h.op],
            kind: KIND[e.kind],
            label: h.label,
            summary: h.summary,
            body: h.body,
            author: author(h.author),
            verified: h.verified,
            validity: MemoryValidity.VALID,
            provenance: h.author === "agent" && e.sessionId ? { principal: "session", sessionId: e.sessionId, role: "lead" } : { principal: "local" },
            writtenAt: ts(h.atMs),
          })),
        });
      },
      writeEntry: (req) => {
        guard("write", `${WriteEntryOp[req.op]}:${req.id || req.label}`);
        if (req.op === WriteEntryOp.ADD) {
          requireFreeLabel(req.label);
          counter += 1;
          const e: SeedEntry = {
            id: `01JNEW0000000000000000${counter}`,
            workspaceId: req.workspaceId,
            kind: KIND_BACK.get(req.kind) ?? "note",
            label: req.label,
            summary: req.summary,
            body: req.body,
            keywords: [...req.keywords],
            anchors: [],
            author: "user",
            verified: true,
            validity: "valid",
            invalidReason: "",
            sessionId: "",
            revision: 0,
            updatedAtMs: tick(),
            history: [],
          };
          entries.push(e);
          record(e, "add", "user");
          return create(WriteEntryResponseSchema, { entry: wire(e) });
        }
        const e = find(req.id);
        checkRevision(e, req.expectedRevision);
        if (req.op === WriteEntryOp.INVALIDATE) {
          e.validity = "invalid";
          e.invalidReason = req.reason;
          record(e, "invalidate", "user");
          return create(WriteEntryResponseSchema, { entry: wire(e) });
        }
        requireFreeLabel(req.label, e.id);
        Object.assign(e, {
          kind: KIND_BACK.get(req.kind) ?? e.kind,
          label: req.label,
          summary: req.summary,
          body: req.body,
          keywords: [...req.keywords],
          verified: true,
        });
        record(e, "update", "user");
        return create(WriteEntryResponseSchema, { entry: wire(e) });
      },
      verifyEntry: (req) => {
        guard("verify", req.id);
        const e = find(req.id);
        checkRevision(e, req.expectedRevision);
        e.verified = true;
        record(e, "verify", "user");
        return create(VerifyEntryResponseSchema, { entry: wire(e) });
      },
      restoreEntry: (req) => {
        guard("restore", `${req.id}@${req.restoreRevision}`);
        const e = find(req.id);
        checkRevision(e, req.expectedRevision);
        const old = e.history.find((h) => BigInt(h.revision) === req.restoreRevision);
        if (!old) throw hostError(Code.NotFound, "memory.not_found");
        Object.assign(e, { label: old.label, summary: old.summary, body: old.body, verified: true, validity: "valid", invalidReason: "" });
        record(e, "restore", "user");
        return create(RestoreEntryResponseSchema, { entry: wire(e) });
      },
      exportMemory: (req) => {
        guard("export", req.workspaceId);
        const text = [
          "---",
          "format: fugue-memory/1",
          "workspace: fugue",
          "---",
          ...entries.filter((e) => e.workspaceId === req.workspaceId).map((e) => `\n## ${e.label}\n\n${e.body}`),
        ].join("\n");
        return create(ExportMemoryResponseSchema, { content: new TextEncoder().encode(text) });
      },
      previewImport: (req) => {
        guard("preview", `${req.content.byteLength}b`);
        if (!new TextDecoder().decode(req.content).includes("fugue-memory/1")) throw hostError(Code.InvalidArgument, "memory.import_invalid");
        return create(PreviewImportResponseSchema, {
          previewId: `pv-${version}`,
          workspaceName: "fugue (laptop)",
          exportedAt: ts(T0 - 4 * 86_400_000),
          items: importItems(),
        });
      },
      applyImport: (req) => {
        guard("apply", req.choices.map((c) => `${c.itemId}=${MemoryImportChoice[c.choice]}${c.newLabel ? `(${c.newLabel})` : ""}`).join(","));
        if (req.previewId !== `pv-${version}`) throw hostError(Code.FailedPrecondition, "memory.import_stale");
        const items = importItems();
        let added = 0;
        let updated = 0;
        for (const choice of req.choices) {
          const item = items.find((i) => i.itemId === choice.itemId);
          if (!item?.imported) continue;
          if (choice.choice === MemoryImportChoice.TAKE_IMPORTED && item.itemClass === MemoryImportClass.CONFLICT) {
            const local = find(item.entryId);
            Object.assign(local, { summary: item.imported.summary, body: item.imported.body });
            record(local, "update", "user");
            updated += 1;
          } else if (choice.choice !== MemoryImportChoice.SKIP && choice.choice !== MemoryImportChoice.KEEP_LOCAL) {
            counter += 1;
            const copy = seedEntries()[0] as SeedEntry;
            const label =
              choice.choice === MemoryImportChoice.RENAME
                ? choice.newLabel
                : choice.choice === MemoryImportChoice.KEEP_BOTH
                  ? `${item.label} (imported)`
                  : item.label;
            entries.push({
              ...copy,
              id: `01JNEW0000000000000000${counter}`,
              label,
              summary: item.imported.summary,
              body: item.imported.body,
              verified: true,
              updatedAtMs: tick(),
              history: [],
            });
            added += 1;
          }
        }
        version += 1;
        return create(ApplyImportResponseSchema, { added, updated, skipped: req.choices.length - added - updated });
      },
    },
  });

  window.__memoryPreview = {
    calls,
    failNext: (method, publicCode, code = Code.InvalidArgument) => void failures.set(method, { publicCode, code }),
    changeElsewhere: (id, body) => {
      const e = find(id);
      e.body = body;
      e.verified = false;
      record(e, "update", "agent");
    },
    touchMemory: () => {
      version += 1;
    },
  };
  return host;
}

export function MemoryPreview() {
  const params = new URLSearchParams(window.location.search);
  const theme = params.get("theme") === "dark" ? "dark" : "light";
  const empty = params.get("seed") === "empty";
  const host = useMemo(() => createHost(empty), [empty]);
  return (
    <HostDataProvider data={host.data}>
      <HostFrame connected connecting={false} initialTheme={theme} platformOverride="linux" />
    </HostDataProvider>
  );
}
