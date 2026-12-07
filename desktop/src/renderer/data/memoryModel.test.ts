import { describe, expect, it } from "vitest";
import {
  buildImportChoices,
  canApplyImport,
  changedFields,
  countEntries,
  countsText,
  DEFAULT_MEMORY_FILTERS,
  defaultDecisions,
  draftOf,
  entryTags,
  filterEntries,
  formatLocalTime,
  groupEntries,
  importChoicesFor,
  orderBySearch,
  parseKeywords,
  provenanceText,
  renameProblem,
  rowTitle,
  searchFilterOf,
  validateDraft,
} from "./memoryModel";
import type { MemoryEntryVM, MemoryImportItemVM, MemoryImportPreviewVM } from "./memoryTypes";

const NOBODY = { principal: "", sessionId: "", role: "", runId: "", importFile: "" };

function entry(over: Partial<MemoryEntryVM> = {}): MemoryEntryVM {
  return {
    id: "e1",
    workspaceId: "ws",
    kind: "fact",
    label: "build",
    summary: "How to build",
    body: "run task build",
    keywords: ["make"],
    anchors: [],
    author: "user",
    verified: true,
    validity: "valid",
    invalidReason: "",
    supersededBy: "",
    provenance: NOBODY,
    revision: 1,
    updatedAtMs: 1000,
    freshness: "unknown",
    ...over,
  };
}

function item(over: Partial<MemoryImportItemVM> = {}): MemoryImportItemVM {
  return {
    itemId: "i1",
    entryId: "e1",
    label: "build",
    itemClass: "add",
    defaultChoice: "take_imported",
    rejectReason: "",
    local: null,
    imported: entry(),
    ...over,
  };
}

const preview = (items: MemoryImportItemVM[]): MemoryImportPreviewVM => ({ previewId: "p1", workspaceName: "fugue", exportedAtMs: 0, items });

describe("memory list view-model (FUG-210)", () => {
  it("groups by kind with Pinned first and newest first inside a group, leaving empty groups out", () => {
    const groups = groupEntries([
      entry({ id: "a", kind: "note", updatedAtMs: 1 }),
      entry({ id: "b", kind: "pinned" }),
      entry({ id: "c", kind: "note", updatedAtMs: 9 }),
      entry({ id: "d", kind: "decision" }),
    ]);
    expect(groups.map((g) => [g.title, g.entries.map((e) => e.id)])).toEqual([
      ["Pinned", ["b"]],
      ["Decisions", ["d"]],
      ["Notes", ["c", "a"]],
    ]);
  });

  it("hides invalid and superseded entries by default and shows them when the validity filter asks", () => {
    const all = [entry({ id: "ok" }), entry({ id: "bad", validity: "invalid" }), entry({ id: "old", validity: "superseded" })];
    expect(filterEntries(all, DEFAULT_MEMORY_FILTERS).map((e) => e.id)).toEqual(["ok"]);
    expect(filterEntries(all, { ...DEFAULT_MEMORY_FILTERS, validity: "all" })).toHaveLength(3);
    expect(filterEntries(all, { ...DEFAULT_MEMORY_FILTERS, validity: "invalid" }).map((e) => e.id)).toEqual(["bad"]);
  });

  it("filters by kind, verified, author and freshness together", () => {
    const all = [
      entry({ id: "1", kind: "fact", verified: false, author: "agent", freshness: "stale" }),
      entry({ id: "2", kind: "fact", verified: true, author: "user", freshness: "fresh" }),
      entry({ id: "3", kind: "note", verified: false, author: "agent", freshness: "stale" }),
    ];
    const f = { ...DEFAULT_MEMORY_FILTERS, kind: "fact", verified: "unverified", author: "agent", freshness: "stale" } as const;
    expect(filterEntries(all, f).map((e) => e.id)).toEqual(["1"]);
  });

  it("tells the host search only the filters it understands", () => {
    expect(searchFilterOf(DEFAULT_MEMORY_FILTERS)).toEqual({ includeInvalid: false });
    expect(searchFilterOf({ ...DEFAULT_MEMORY_FILTERS, kind: "howto", verified: "verified", author: "user", validity: "invalid", freshness: "stale" })).toEqual(
      {
        kind: "howto",
        verified: true,
        author: "user",
        validity: "invalid",
        includeInvalid: true,
      },
    );
  });

  it("orders entries by the search hits and drops a hit whose entry is gone", () => {
    const entries = [entry({ id: "a" }), entry({ id: "b" })];
    const hits = [
      { id: "b", snippet: "", approximate: false },
      { id: "zz", snippet: "", approximate: false },
      { id: "a", snippet: "", approximate: false },
    ];
    expect(orderBySearch(entries, hits).map((e) => e.id)).toEqual(["b", "a"]);
  });

  it("shows the label on a row, the summary when there is no label", () => {
    expect(rowTitle(entry({ label: "build" }))).toBe("build");
    expect(rowTitle(entry({ label: " ", summary: "How to build" }))).toBe("How to build");
  });

  it("tags an unverified entry, a stale one and an invalid one", () => {
    expect(entryTags(entry()).map((t) => t.label)).toEqual([]);
    expect(entryTags(entry({ verified: false, freshness: "stale" })).map((t) => t.label)).toEqual(["Unverified", "May be outdated"]);
    expect(entryTags(entry({ validity: "invalid" })).map((t) => t.label)).toEqual(["Invalid"]);
    expect(entryTags(entry({ validity: "superseded", verified: false })).map((t) => t.key)).toEqual(["superseded", "unverified"]);
  });

  it("counts valid entries and the unverified ones among them, for the slot header", () => {
    const counts = countEntries([entry(), entry({ verified: false }), entry({ verified: false, validity: "invalid" })]);
    expect(counts).toEqual({ entries: 2, unverified: 1 });
    expect(countsText(counts)).toBe("2 entries · 1 unverified");
    expect(countsText({ entries: 1, unverified: 0 })).toBe("1 entry · 0 unverified");
  });
});

describe("memory detail view-model (FUG-210)", () => {
  it("words the provenance for a user, an agent with and without a session, and an import", () => {
    expect(provenanceText("user", NOBODY)).toBe("Added by you");
    expect(provenanceText("agent", { ...NOBODY, sessionId: "01JABCDEFGHIJ", role: "worker" })).toBe("Saved by an agent (worker) in session 01JABCDE");
    expect(provenanceText("agent", NOBODY)).toBe("Saved by an agent");
    expect(provenanceText("user", { ...NOBODY, importFile: "mem.md" })).toBe("Imported by you from mem.md");
  });

  it("formats time as YYYY-MM-DD HH:mm in the local zone and leaves an unknown time empty", () => {
    expect(formatLocalTime(new Date(2026, 11, 7, 9, 5, 30).getTime())).toBe("2026-12-07 09:05");
    expect(formatLocalTime(new Date(2027, 0, 31, 23, 59).getTime())).toBe("2027-01-31 23:59");
    expect(formatLocalTime(0)).toBe("");
  });

  it("parses keywords from commas and lines, dropping blanks and repeats", () => {
    expect(parseKeywords("build, make\nbuild ,, ci ")).toEqual(["build", "make", "ci"]);
  });

  it("checks a draft against the entry limits", () => {
    const ok = draftOf(entry());
    expect(validateDraft(ok)).toEqual({});
    expect(validateDraft({ ...ok, label: " ", summary: "" })).toEqual({ label: "A label is required.", summary: "A one-line summary is required." });
    expect(validateDraft({ ...ok, summary: "x".repeat(201) }).summary).toBeDefined();
    expect(validateDraft({ ...ok, kind: "pinned", body: "é".repeat(1100) }).body).toContain("2 KiB");
    expect(validateDraft({ ...ok, keywords: Array.from({ length: 21 }, (_, i) => `k${i}`) }).keywords).toBeDefined();
  });

  it("lists the fields a draft changes against the stored entry", () => {
    const stored = entry();
    expect(changedFields(draftOf(stored), stored)).toEqual([]);
    expect(changedFields({ ...draftOf(stored), body: "new", keywords: ["a"] }, stored)).toEqual(["body", "keywords"]);
  });
});

describe("memory import choices (FUG-210)", () => {
  it("offers each class only the choices the host accepts", () => {
    expect(importChoicesFor("conflict")).toEqual(["take_imported", "keep_local", "keep_both", "skip"]);
    expect(importChoicesFor("label_conflict")).toEqual(["rename", "skip"]);
    expect(importChoicesFor("add")).toEqual(["take_imported", "skip"]);
    expect(importChoicesFor("rejected")).toEqual([]);
    expect(importChoicesFor("skip")).toEqual([]);
  });

  it("builds one choice per item the host can act on, with the user's change and a rename's new label", () => {
    const p = preview([
      item({ itemId: "add", itemClass: "add", defaultChoice: "take_imported" }),
      item({ itemId: "con", itemClass: "conflict", defaultChoice: "take_imported" }),
      item({ itemId: "lab", itemClass: "label_conflict", defaultChoice: "skip" }),
      item({ itemId: "rej", itemClass: "rejected", defaultChoice: "skip" }),
    ]);
    const base = defaultDecisions(p);
    const decisions = { choices: { ...base.choices, con: "keep_both" as const, lab: "rename" as const }, renames: { lab: "  build (imported)  " } };
    expect(buildImportChoices(p, decisions)).toEqual([
      { itemId: "add", choice: "take_imported" },
      { itemId: "con", choice: "keep_both" },
      { itemId: "lab", choice: "rename", newLabel: "build (imported)" },
    ]);
  });

  it("holds Apply back while a rename has no usable new label, and when nothing can be applied", () => {
    const lab = item({ itemId: "lab", itemClass: "label_conflict", label: "build", defaultChoice: "skip" });
    const p = preview([lab]);
    const renaming = { choices: { lab: "rename" as const }, renames: {} };
    expect(renameProblem(lab, renaming)).toBe("Enter a new label.");
    expect(canApplyImport(p, renaming)).toBe(false);
    expect(renameProblem(lab, { ...renaming, renames: { lab: "build" } })).toContain("not already taken");
    expect(canApplyImport(p, { ...renaming, renames: { lab: "build 2" } })).toBe(true);
    expect(canApplyImport(preview([item({ itemClass: "rejected" })]), defaultDecisions(preview([])))).toBe(false);
  });
});
