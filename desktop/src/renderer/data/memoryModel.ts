// View-model logic for the Memory slot (workspace-memory §10): filtering,
// grouping, tags, provenance text, local time, draft checks and the import
// choices. Pure functions, no React and no RPC, so each rule has a unit test.

import type {
  MemoryAuthorVM,
  MemoryDraftVM,
  MemoryEntryVM,
  MemoryFreshnessVM,
  MemoryImportChoiceInput,
  MemoryImportChoiceVM,
  MemoryImportClassVM,
  MemoryImportItemVM,
  MemoryImportPreviewVM,
  MemoryKindVM,
  MemoryProvenanceVM,
  MemorySearchHitVM,
  MemoryValidityVM,
} from "./memoryTypes";

/** Section captions of the list, in display order: Pinned first (workspace-memory §10). */
export const MEMORY_KIND_ORDER: readonly MemoryKindVM[] = ["pinned", "fact", "decision", "convention", "howto", "note"];

export const MEMORY_KIND_LABEL: Readonly<Record<MemoryKindVM, string>> = {
  pinned: "Pinned",
  fact: "Facts",
  decision: "Decisions",
  convention: "Conventions",
  howto: "How-tos",
  note: "Notes",
};

/** The singular used on the detail meta line and in the kind picker. */
export const MEMORY_KIND_NAME: Readonly<Record<MemoryKindVM, string>> = {
  pinned: "Pinned",
  fact: "Fact",
  decision: "Decision",
  convention: "Convention",
  howto: "How-to",
  note: "Note",
};

export interface MemoryFilters {
  readonly kind: MemoryKindVM | "all";
  readonly verified: "all" | "verified" | "unverified";
  readonly author: MemoryAuthorVM | "all";
  readonly freshness: MemoryFreshnessVM | "all";
  /** `valid` hides invalid and superseded entries, the default (workspace-memory §10). */
  readonly validity: MemoryValidityVM | "all";
}

export const DEFAULT_MEMORY_FILTERS: MemoryFilters = { kind: "all", verified: "all", author: "all", freshness: "all", validity: "valid" };

export const hasActiveFilters = (f: MemoryFilters): boolean =>
  f.kind !== "all" || f.verified !== "all" || f.author !== "all" || f.freshness !== "all" || f.validity !== "valid";

export function filterEntries(entries: readonly MemoryEntryVM[], f: MemoryFilters): readonly MemoryEntryVM[] {
  return entries.filter(
    (e) =>
      (f.kind === "all" || e.kind === f.kind) &&
      (f.verified === "all" || e.verified === (f.verified === "verified")) &&
      (f.author === "all" || e.author === f.author) &&
      (f.freshness === "all" || e.freshness === f.freshness) &&
      (f.validity === "all" || e.validity === f.validity),
  );
}

/** What the host's search must be told: the filters it understands. Freshness is applied to its hits afterwards. */
export function searchFilterOf(f: MemoryFilters) {
  return {
    ...(f.kind === "all" ? {} : { kind: f.kind }),
    ...(f.verified === "all" ? {} : { verified: f.verified === "verified" }),
    ...(f.author === "all" ? {} : { author: f.author }),
    ...(f.validity === "valid" || f.validity === "all" ? {} : { validity: f.validity }),
    includeInvalid: f.validity !== "valid",
  };
}

/** The text a row shows on its single line: the label, else the summary. */
export function rowTitle(entry: Pick<MemoryEntryVM, "label" | "summary">): string {
  return entry.label.trim() || entry.summary.trim() || "Untitled entry";
}

export interface MemoryGroup {
  readonly kind: MemoryKindVM;
  readonly title: string;
  readonly entries: readonly MemoryEntryVM[];
}

/** Entries grouped by kind in the fixed order, newest first inside a group; empty groups are left out. */
export function groupEntries(entries: readonly MemoryEntryVM[]): readonly MemoryGroup[] {
  return MEMORY_KIND_ORDER.map((kind) => ({
    kind,
    title: MEMORY_KIND_LABEL[kind],
    entries: entries.filter((e) => e.kind === kind).toSorted((a, b) => b.updatedAtMs - a.updatedAtMs),
  })).filter((g) => g.entries.length > 0);
}

/** The entries in the order the host ranked its search hits; a hit with no entry (changed since) is dropped. */
export function orderBySearch(entries: readonly MemoryEntryVM[], hits: readonly MemorySearchHitVM[]): readonly MemoryEntryVM[] {
  const byId = new Map(entries.map((e) => [e.id, e]));
  return hits.flatMap((h) => {
    const entry = byId.get(h.id);
    return entry ? [entry] : [];
  });
}

export type MemoryTagKey = "unverified" | "stale" | "invalid" | "superseded";

export interface MemoryTag {
  readonly key: MemoryTagKey;
  readonly label: string;
}

/** The tags of a row and of the detail header (workspace-memory §10). */
export function entryTags(entry: Pick<MemoryEntryVM, "verified" | "freshness" | "validity">): readonly MemoryTag[] {
  const tags: MemoryTag[] = [];
  if (entry.validity === "invalid") tags.push({ key: "invalid", label: "Invalid" });
  if (entry.validity === "superseded") tags.push({ key: "superseded", label: "Superseded" });
  if (!entry.verified) tags.push({ key: "unverified", label: "Unverified" });
  if (entry.freshness === "stale") tags.push({ key: "stale", label: "May be outdated" });
  return tags;
}

export interface MemoryCounts {
  readonly entries: number;
  readonly unverified: number;
}

/** Counts over the valid entries: the ones an agent can read. */
export function countEntries(entries: readonly MemoryEntryVM[]): MemoryCounts {
  const valid = entries.filter((e) => e.validity === "valid");
  return { entries: valid.length, unverified: valid.filter((e) => !e.verified).length };
}

/** "3 entries · 1 unverified", the slot header text. */
export function countsText({ entries, unverified }: MemoryCounts): string {
  return `${entries} ${entries === 1 ? "entry" : "entries"} · ${unverified} unverified`;
}

const SESSION_ID_CHARS = 8;

/** Where an entry came from, in words (workspace-memory §2 provenance). */
export function provenanceText(author: MemoryAuthorVM, p: MemoryProvenanceVM): string {
  if (p.importFile) return author === "user" ? `Imported by you from ${p.importFile}` : `Imported from ${p.importFile}`;
  if (author === "user") return "Added by you";
  const role = p.role ? ` (${p.role})` : "";
  return p.sessionId ? `Saved by an agent${role} in session ${p.sessionId.slice(0, SESSION_ID_CHARS)}` : `Saved by an agent${role}`;
}

const pad = (n: number) => String(n).padStart(2, "0");

/** `YYYY-MM-DD HH:mm` in the user's own time zone (workspace-memory §10); empty for an unknown time. */
export function formatLocalTime(ms: number): string {
  if (!ms) return "";
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** Limits of workspace-memory §2, checked here only to explain a refusal early; the host decides. */
export const MEMORY_LIMITS = { summaryChars: 200, bodyBytes: 8 * 1024, pinnedBodyBytes: 2 * 1024, keywords: 20, keywordChars: 40, labelChars: 128 } as const;

export const emptyDraft = (): MemoryDraftVM => ({ kind: "note", label: "", summary: "", body: "", keywords: [] });

export const draftOf = (e: MemoryEntryVM): MemoryDraftVM => ({ kind: e.kind, label: e.label, summary: e.summary, body: e.body, keywords: e.keywords });

/** Keywords typed as comma or line separated text; blanks and repeats are dropped. */
export function parseKeywords(text: string): readonly string[] {
  return [
    ...new Set(
      text
        .split(/[\n,]/)
        .map((k) => k.trim())
        .filter(Boolean),
    ),
  ];
}

export const keywordsText = (keywords: readonly string[]): string => keywords.join(", ");

const utf8Bytes = (text: string): number => new TextEncoder().encode(text).byteLength;

export interface DraftErrors {
  readonly label?: string;
  readonly summary?: string;
  readonly body?: string;
  readonly keywords?: string;
}

export function validateDraft(draft: MemoryDraftVM): DraftErrors {
  const errors: { -readonly [K in keyof DraftErrors]: string } = {};
  if (draft.label.trim() === "") errors.label = "A label is required.";
  else if (draft.label.length > MEMORY_LIMITS.labelChars) errors.label = `A label is at most ${MEMORY_LIMITS.labelChars} characters.`;
  if (draft.summary.trim() === "") errors.summary = "A one-line summary is required.";
  else if (draft.summary.length > MEMORY_LIMITS.summaryChars) errors.summary = `A summary is at most ${MEMORY_LIMITS.summaryChars} characters.`;
  const bodyLimit = draft.kind === "pinned" ? MEMORY_LIMITS.pinnedBodyBytes : MEMORY_LIMITS.bodyBytes;
  if (utf8Bytes(draft.body) > bodyLimit) errors.body = `The body is at most ${bodyLimit / 1024} KiB${draft.kind === "pinned" ? " for a pinned entry" : ""}.`;
  if (draft.keywords.length > MEMORY_LIMITS.keywords) errors.keywords = `At most ${MEMORY_LIMITS.keywords} keywords.`;
  else if (draft.keywords.some((k) => k.length > MEMORY_LIMITS.keywordChars))
    errors.keywords = `A keyword is at most ${MEMORY_LIMITS.keywordChars} characters.`;
  return errors;
}

export const hasDraftErrors = (errors: DraftErrors): boolean => Object.keys(errors).length > 0;

const sameKeywords = (a: readonly string[], b: readonly string[]) => a.length === b.length && a.every((k, i) => k === b[i]);

/** Names of the fields where the user's draft differs from the stored entry; the conflict view marks them. */
export function changedFields(draft: MemoryDraftVM, entry: MemoryEntryVM): readonly (keyof MemoryDraftVM)[] {
  const out: (keyof MemoryDraftVM)[] = [];
  if (draft.kind !== entry.kind) out.push("kind");
  if (draft.label !== entry.label) out.push("label");
  if (draft.summary !== entry.summary) out.push("summary");
  if (draft.body !== entry.body) out.push("body");
  if (!sameKeywords(draft.keywords, entry.keywords)) out.push("keywords");
  return out;
}

export const isDraftChanged = (draft: MemoryDraftVM, entry: MemoryEntryVM): boolean => changedFields(draft, entry).length > 0;

export const IMPORT_CLASS_LABEL: Readonly<Record<MemoryImportClassVM, string>> = {
  add: "Add",
  skip: "Identical",
  conflict: "Conflict",
  label_conflict: "Label conflict",
  rejected: "Rejected",
};

export const IMPORT_CHOICE_LABEL: Readonly<Record<MemoryImportChoiceVM, string>> = {
  keep_local: "Keep mine",
  take_imported: "Take imported",
  keep_both: "Keep both",
  skip: "Skip",
  rename: "Rename imported",
};

/** The choices the host accepts for an item class (workspace-memory §9); a rejected or identical item has nothing to choose. */
export function importChoicesFor(cls: MemoryImportClassVM): readonly MemoryImportChoiceVM[] {
  if (cls === "add") return ["take_imported", "skip"];
  if (cls === "conflict") return ["take_imported", "keep_local", "keep_both", "skip"];
  if (cls === "label_conflict") return ["rename", "skip"];
  return [];
}

/** What the user decided so far: a choice per item, and the new label of a rename. */
export interface ImportDecisions {
  readonly choices: Readonly<Record<string, MemoryImportChoiceVM>>;
  readonly renames: Readonly<Record<string, string>>;
}

export const defaultDecisions = (preview: MemoryImportPreviewVM): ImportDecisions => ({
  choices: Object.fromEntries(preview.items.map((i) => [i.itemId, i.defaultChoice])),
  renames: {},
});

export const choiceOf = (d: ImportDecisions, item: MemoryImportItemVM): MemoryImportChoiceVM => d.choices[item.itemId] ?? item.defaultChoice;

/** A rename needs a label that differs from the one that collides. */
export function renameProblem(item: MemoryImportItemVM, d: ImportDecisions): string | null {
  if (choiceOf(d, item) !== "rename") return null;
  const label = (d.renames[item.itemId] ?? "").trim();
  if (label === "") return "Enter a new label.";
  if (label === item.label) return "Pick a label that is not already taken.";
  return null;
}

export const canApplyImport = (preview: MemoryImportPreviewVM, d: ImportDecisions): boolean =>
  preview.items.some((i) => i.itemClass !== "rejected") && preview.items.every((i) => renameProblem(i, d) === null);

/** The `MemoryImportItemChoice` list ApplyImport takes: one explicit choice per item the host can act on. */
export function buildImportChoices(preview: MemoryImportPreviewVM, d: ImportDecisions): readonly MemoryImportChoiceInput[] {
  return preview.items
    .filter((i) => i.itemClass !== "rejected")
    .map((i) => {
      const choice = choiceOf(d, i);
      return choice === "rename" ? { itemId: i.itemId, choice, newLabel: (d.renames[i.itemId] ?? "").trim() } : { itemId: i.itemId, choice };
    });
}

/** How many items each class holds, for the diff's summary line. */
export function importSummary(preview: MemoryImportPreviewVM): Readonly<Record<MemoryImportClassVM, number>> {
  const counts: Record<MemoryImportClassVM, number> = { add: 0, skip: 0, conflict: 0, label_conflict: 0, rejected: 0 };
  for (const i of preview.items) counts[i.itemClass] += 1;
  return counts;
}
