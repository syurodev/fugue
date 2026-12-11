import { describe, expect, it } from "vitest";
import type { DirRead } from "../../data";
import {
  buildTreeRows,
  DIR_LIST_CAP,
  dirKey,
  dirsToList,
  isWorkspaceOpen,
  orderEntries,
  rootKey,
  type TreeInput,
  type TreeView,
  tabPathFor,
} from "./filesModel";

const entry = (name: string, kind: "file" | "dir", ignored = false) => ({ name, kind, size: 0, ignored });
const read = (...entries: ReturnType<typeof entry>[]): DirRead => ({ entries, isLoading: false, failed: false });
const ROOT = { name: "desktop", path: "/w/desktop", readOnly: false, missing: false };
const REF = { id: "w1", name: "fugue" };
const VIEW: TreeView = { workspaceOpen: {}, rootsClosed: new Set(), dirsOpen: new Set(), showIgnored: false };

function input(over: Partial<Omit<TreeInput, "view">> & { view?: Partial<TreeView> } = {}): TreeInput {
  const { view, ...rest } = over;
  return {
    workspaces: [REF],
    selectedWorkspaceId: "w1",
    roots: { w1: { status: "ready", roots: [ROOT] } },
    dirs: new Map([
      [dirKey("w1", "desktop", ""), read(entry("src", "dir"), entry("node_modules", "dir", true), entry("a.ts", "file"), entry("out.log", "file", true))],
    ]),
    view: { ...VIEW, ...view },
    ...rest,
  };
}

const keys = (rows: readonly { key: string }[]) => rows.map((r) => r.key);

describe("buildTreeRows", () => {
  it("lists folders first and hides ignored entries by default", () => {
    const rows = buildTreeRows(input());
    expect(rows.map((r) => (r.kind === "dir" || r.kind === "file" ? `${r.kind}:${r.name}` : r.kind))).toEqual(["workspace", "root", "dir:src", "file:a.ts"]);
  });

  it("shows ignored entries, marked, when asked", () => {
    const rows = buildTreeRows(input({ view: { showIgnored: true } }));
    const ignored = rows.flatMap((r) => ((r.kind === "dir" || r.kind === "file") && r.ignored ? [r.name] : []));
    expect(ignored).toEqual(["node_modules", "out.log"]);
  });

  it("opens a directory and nests its entries one level deeper", () => {
    const dirs = new Map([
      [dirKey("w1", "desktop", ""), read(entry("src", "dir"))],
      [dirKey("w1", "desktop", "src"), read(entry("main.ts", "file"))],
    ]);
    const rows = buildTreeRows(input({ dirs, view: { dirsOpen: new Set([dirKey("w1", "desktop", "src")]) } }));
    expect(rows.map((r) => `${r.depth}:${r.key}`)).toContain(`3:f|w1|desktop|src/main.ts`);
    const dir = rows.find((r) => r.kind === "dir");
    expect(dir).toMatchObject({ open: true, path: "src" });
  });

  it("says what is loading, failed, empty or capped", () => {
    const loading = new Map<string, DirRead>([[dirKey("w1", "desktop", ""), { entries: undefined, isLoading: true, failed: false }]]);
    expect(buildTreeRows(input({ dirs: loading })).at(-1)).toMatchObject({ kind: "note", text: "Loading…" });
    const failed = new Map<string, DirRead>([[dirKey("w1", "desktop", ""), { entries: undefined, isLoading: false, failed: true }]]);
    expect(buildTreeRows(input({ dirs: failed })).at(-1)).toMatchObject({ kind: "note", tone: "danger", retry: { path: "" } });
    const empty = new Map([[dirKey("w1", "desktop", ""), read()]]);
    expect(buildTreeRows(input({ dirs: empty })).at(-1)).toMatchObject({ text: "Empty." });
    const onlyIgnored = new Map([[dirKey("w1", "desktop", ""), read(entry(".git", "dir", true))]]);
    expect(buildTreeRows(input({ dirs: onlyIgnored })).at(-1)).toMatchObject({ text: "Only ignored entries." });
    const many = new Map([[dirKey("w1", "desktop", ""), read(...Array.from({ length: DIR_LIST_CAP }, (_, i) => entry(`f${i}`, "file")))]]);
    expect(buildTreeRows(input({ dirs: many })).at(-1)).toMatchObject({ text: "Showing the first 1,000 entries." });
  });

  it("keeps a closed root and a closed workspace to one row", () => {
    expect(keys(buildTreeRows(input({ view: { rootsClosed: new Set([rootKey("w1", "desktop")]) } })))).toEqual(["w|w1", "r|w1|desktop"]);
    expect(keys(buildTreeRows(input({ view: { workspaceOpen: { w1: false } } })))).toEqual(["w|w1"]);
  });

  it("explains a workspace whose roots are loading, failed or absent", () => {
    expect(buildTreeRows(input({ roots: { w1: { status: "loading" } } })).at(-1)).toMatchObject({ text: "Loading roots…" });
    expect(buildTreeRows(input({ roots: { w1: { status: "failed" } } })).at(-1)).toMatchObject({ tone: "danger" });
    expect(buildTreeRows(input({ roots: { w1: { status: "ready", roots: [] } } })).at(-1)).toMatchObject({ text: "No roots." });
  });

  it("does not list a missing root", () => {
    const rows = buildTreeRows(input({ roots: { w1: { status: "ready", roots: [{ ...ROOT, missing: true }] } } }));
    expect(rows.at(-1)).toMatchObject({ kind: "root", open: false });
  });
});

describe("what to read", () => {
  it("lists the root of an open root and its open directories, nothing for closed ones", () => {
    const view: TreeView = { ...VIEW, dirsOpen: new Set([dirKey("w1", "desktop", "src"), dirKey("w1", "other", "x")]) };
    const refs = dirsToList([REF], { w1: { status: "ready", roots: [ROOT] } }, view, "w1");
    expect(refs).toEqual([
      { workspaceId: "w1", rootName: "desktop", path: "" },
      { workspaceId: "w1", rootName: "desktop", path: "src" },
    ]);
    expect(dirsToList([REF], { w1: { status: "loading" } }, view, "w1")).toEqual([]);
    expect(dirsToList([REF], { w1: { status: "ready", roots: [ROOT] } }, view, "other")).toEqual([]);
  });

  it("opens the selected workspace until the user says otherwise", () => {
    expect(isWorkspaceOpen(VIEW, "w1", "w1")).toBe(true);
    expect(isWorkspaceOpen(VIEW, "w2", "w1")).toBe(false);
    expect(isWorkspaceOpen({ ...VIEW, workspaceOpen: { w1: false, w2: true } }, "w1", "w1")).toBe(false);
  });

  it("puts folders before files", () => {
    expect(orderEntries([entry("b", "file"), entry("a", "dir")]).map((e) => e.name)).toEqual(["a", "b"]);
  });
});

describe("tabPathFor", () => {
  it("keeps the relative path in the session's root and the absolute path in another root", () => {
    expect(tabPathFor({ rootName: "desktop", path: "src/a.ts" }, "desktop", "/w/desktop")).toBe("src/a.ts");
    expect(tabPathFor({ rootName: "core", path: "main.go" }, "desktop", "/w/core/")).toBe("/w/core/main.go");
    expect(tabPathFor({ rootName: "core", path: "main.go" }, "desktop", undefined)).toBe("main.go");
  });
});
