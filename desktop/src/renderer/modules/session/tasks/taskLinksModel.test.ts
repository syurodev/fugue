import { describe, expect, it } from "vitest";
import type { WorkItemDetailVM, WorkItemLinkVM } from "../../../data";
import {
  filterTaskRows,
  flattenSections,
  moveEntry,
  parseTaskReference,
  type SessionTaskRow,
  selectionAfterRemoval,
  sessionTasksOf,
  taskButtonLabel,
  taskSections,
} from "./taskLinksModel";

const link = (over: Partial<WorkItemLinkVM>): WorkItemLinkVM => ({
  linkId: "l",
  itemId: "i",
  targetKind: "session",
  targetRef: "s1",
  source: "manual",
  state: "linked",
  firstAtMs: 0,
  lastAtMs: 0,
  ...over,
});

const detail = (key: string, links: readonly WorkItemLinkVM[], over: Partial<WorkItemDetailVM> = {}): WorkItemDetailVM =>
  ({
    itemId: `item-${key}`,
    key,
    title: `Title of ${key}`,
    statusCategory: "todo",
    archivedAtMs: null,
    snapshot: null,
    links,
    ...over,
  }) as unknown as WorkItemDetailVM;

describe("sessionTasksOf", () => {
  it("orders linked items by last_at, newest first, and splits out suggested ones", () => {
    const tasks = sessionTasksOf(
      [
        detail("PROJ-1", [link({ lastAtMs: 100 })]),
        detail("PROJ-2", [link({ lastAtMs: 300 })]),
        detail("PROJ-3", [link({ lastAtMs: 200 })]),
        detail("PROJ-4", [link({ lastAtMs: 900, state: "suggested", source: "mention" })]),
      ],
      "s1",
    );
    expect(tasks.linked.map((row) => row.key)).toEqual(["PROJ-2", "PROJ-3", "PROJ-1"]);
    expect(tasks.suggested.map((row) => row.key)).toEqual(["PROJ-4"]);
  });

  it("ignores dismissed links, other sessions, other target kinds and archived items", () => {
    const tasks = sessionTasksOf(
      [
        detail("PROJ-1", [link({ state: "dismissed" })]),
        detail("PROJ-2", [link({ targetRef: "s2" })]),
        detail("PROJ-3", [link({ targetKind: "branch", targetRef: "s1" })]),
        detail("PROJ-4", [link({})], { archivedAtMs: 5 }),
      ],
      "s1",
    );
    expect(tasks).toEqual({ linked: [], suggested: [] });
  });

  it("counts an item once and lets a linked link outrank a newer suggested one", () => {
    const tasks = sessionTasksOf([detail("PROJ-1", [link({ lastAtMs: 10 }), link({ linkId: "l2", state: "suggested", lastAtMs: 99 })])], "s1");
    expect(tasks.linked).toHaveLength(1);
    expect(tasks.suggested).toHaveLength(0);
  });

  it("breaks last_at ties by key and prefers the snapshot status category", () => {
    const tasks = sessionTasksOf(
      [
        detail("PROJ-9", [link({ lastAtMs: 5 })]),
        detail("PROJ-2", [link({ lastAtMs: 5 })], { snapshot: { statusCategory: "done" } as WorkItemDetailVM["snapshot"] }),
      ],
      "s1",
    );
    expect(tasks.linked.map((row) => row.key)).toEqual(["PROJ-2", "PROJ-9"]);
    expect(tasks.linked[0]?.statusCategory).toBe("done");
  });
});

describe("taskButtonLabel", () => {
  const row = (key: string): SessionTaskRow => ({ itemId: key, key, title: "", statusCategory: "todo", state: "linked", lastAtMs: 0 });
  it("is null with no item (the button says Link task)", () => {
    expect(taskButtonLabel([])).toBeNull();
  });
  it("shows the most recent key and the count of the rest, one button either way", () => {
    expect(taskButtonLabel([row("PROJ-123")])).toEqual({ key: "PROJ-123", more: 0 });
    expect(taskButtonLabel([row("PROJ-123"), row("A-1"), row("B-2"), row("C-3"), row("D-4")])).toEqual({ key: "PROJ-123", more: 4 });
  });
});

describe("parseTaskReference", () => {
  it.each([
    ["PROJ-123", { kind: "key", key: "PROJ-123" }],
    ["  proj-7 ", { kind: "key", key: "PROJ-7" }],
    ["https://acme.atlassian.net/browse/OPS-41", { kind: "url", url: "https://acme.atlassian.net/browse/OPS-41", key: "OPS-41" }],
    ["https://acme.atlassian.net/browse/ops-41/", { kind: "url", url: "https://acme.atlassian.net/browse/ops-41/", key: "OPS-41" }],
  ])("reads %s", (input, expected) => {
    expect(parseTaskReference(input)).toEqual(expected);
  });

  it.each([
    "",
    "retry policy",
    "UTF-0",
    "P-1",
    "PROJ-0",
    "PROJ-12345678",
    "http://acme.atlassian.net/browse/PROJ-1",
    "https://acme.atlassian.net/jira/PROJ-1",
    "https://user:pw@acme.atlassian.net/browse/PROJ-1",
    "https://acme.atlassian.net/browse/PROJ-1/extra",
    "not a url https://acme.atlassian.net/browse/PROJ-1",
  ])("treats %j as a plain search", (input) => {
    expect(parseTaskReference(input)).toBeNull();
  });
});

describe("taskSections and the keyboard", () => {
  const mk = (key: string, state: "linked" | "suggested", title = `T ${key}`): SessionTaskRow => ({
    itemId: key,
    key,
    title,
    statusCategory: "todo",
    state,
    lastAtMs: 0,
  });
  const tasks = { linked: [mk("PROJ-1", "linked", "retry policy"), mk("OPS-2", "linked")], suggested: [mk("PROJ-9", "suggested")] };

  it("filters both lists by key or title", () => {
    expect(filterTaskRows(tasks.linked, "retry").map((row) => row.key)).toEqual(["PROJ-1"]);
    expect(filterTaskRows(tasks.linked, "ops-2").map((row) => row.key)).toEqual(["OPS-2"]);
    expect(filterTaskRows(tasks.linked, "  ")).toHaveLength(2);
  });

  it("walks linked, then suggested, then the search actions", () => {
    const entries = flattenSections(taskSections(tasks, "", true));
    expect(entries.map((entry) => entry.id)).toEqual(["linked:PROJ-1", "linked:OPS-2", "suggested:PROJ-9"]);
  });

  it("offers Link for an unlisted key or URL and not for one already linked", () => {
    expect(taskSections(tasks, "NEW-5", true).actions).toEqual([{ kind: "link-reference", id: "link-reference", reference: { kind: "key", key: "NEW-5" } }]);
    expect(taskSections(tasks, "proj-1", true).actions).toEqual([]);
    expect(taskSections(tasks, "PROJ-9", true).actions).toHaveLength(1);
  });

  it("offers a local item only for free text that matches nothing", () => {
    expect(taskSections(tasks, "write the runbook", true).actions).toEqual([{ kind: "create-local", id: "create-local", title: "write the runbook" }]);
    expect(taskSections(tasks, "write the runbook", false).actions).toEqual([]);
    expect(taskSections(tasks, "retry", true).actions).toEqual([]);
  });

  it("moves with the arrows and clamps at the ends", () => {
    const entries = flattenSections(taskSections(tasks, "", true));
    expect(moveEntry(entries, null, 1)).toBe("linked:PROJ-1");
    expect(moveEntry(entries, null, -1)).toBe("suggested:PROJ-9");
    expect(moveEntry(entries, "linked:PROJ-1", 1)).toBe("linked:OPS-2");
    expect(moveEntry(entries, "suggested:PROJ-9", 1)).toBe("suggested:PROJ-9");
    expect(moveEntry(entries, "linked:PROJ-1", -1)).toBe("linked:PROJ-1");
    expect(moveEntry([], null, 1)).toBeNull();
  });

  it("keeps a selection after a dismissal: the next entry, else the previous one", () => {
    const entries = flattenSections(taskSections(tasks, "", true));
    expect(selectionAfterRemoval(entries, "linked:PROJ-1")).toBe("linked:OPS-2");
    expect(selectionAfterRemoval(entries, "suggested:PROJ-9")).toBe("linked:OPS-2");
    expect(selectionAfterRemoval(entries.slice(0, 1), "linked:PROJ-1")).toBeNull();
  });
});
