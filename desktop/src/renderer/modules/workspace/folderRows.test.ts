import { describe, expect, it } from "vitest";
import type { RootDetailVM } from "../../data";
import {
  addFolder,
  confirmRemove,
  defaultRootName,
  type FolderRow,
  keepRow,
  MAX_ROOT_NAME_LENGTH,
  patchRow,
  ROOT_NAME_PATTERN,
  requestRemove,
  rowProblems,
  rowsDirty,
  rowsFromRoots,
  undoRemove,
  uniqueRootName,
} from "./folderRows";

const root = (name: string, path: string, access: "rw" | "ro" = "rw"): RootDetailVM => ({ name, path, access, missing: false });

function added(rows: readonly FolderRow[], path: string): readonly FolderRow[] {
  const result = addFolder(rows, path);
  if (!result.ok) throw new Error(result.error);
  return result.rows;
}

describe("source folder rows (DA-E19, DA-E20)", () => {
  it("names a new row after its folder and suffixes a name already taken", () => {
    expect(defaultRootName("/home/u/api")).toBe("api");
    expect(defaultRootName("/home/u/api/")).toBe("api");
    expect(defaultRootName("C:\\work\\web")).toBe("web");
    expect(defaultRootName("/")).toBe("root");
    expect(uniqueRootName("api", new Set(["api", "api-2"]))).toBe("api-3");

    let rows = added([], "/a/api");
    rows = added(rows, "/b/api");
    rows = added(rows, "/c/api");
    expect(rows.map((r) => r.name)).toEqual(["api", "api-2", "api-3"]);
    expect(rows.every((r) => r.access === "rw" && r.origin === "new")).toBe(true);
  });

  it("slugifies the folder's own name into a root name the host accepts", () => {
    expect(defaultRootName("/Users/u/CHIRO")).toBe("chiro");
    expect(defaultRootName("/home/u/my_app")).toBe("my-app");
    expect(defaultRootName("/home/u/My App v1.0")).toBe("my-app-v1-0");
    expect(defaultRootName("/home/u/Grüße")).toBe("gr-e");
    expect(defaultRootName("/home/u/___")).toBe("root");
    // Longer than the rule allows: cut at 32, and a cut on a hyphen leaves none behind.
    expect(defaultRootName("0123456789012345678901234567890123456789")).toBe("01234567890123456789012345678901");
    expect(defaultRootName(`a${"a".repeat(30)}-b`)).toBe("a".repeat(31));
    expect(defaultRootName("C:\\work\\Web App")).toBe("web-app");
    for (const name of [defaultRootName("/Users/u/CHIRO"), defaultRootName("/home/u/Grüße"), defaultRootName("/home/u/___")])
      expect(ROOT_NAME_PATTERN.test(name)).toBe(true);
  });

  it("keeps a suffixed name within the rule when the base fills it", () => {
    const full = "a".repeat(MAX_ROOT_NAME_LENGTH);
    const suffixed = uniqueRootName(full, new Set([full]));
    expect(suffixed).toBe(`${"a".repeat(30)}-2`);
    expect(ROOT_NAME_PATTERN.test(suffixed)).toBe(true);
    // A base cut just before its own hyphen does not leave a double hyphen.
    const hyphenated = `${"b".repeat(29)}-c`;
    expect(uniqueRootName(hyphenated, new Set([hyphenated]))).toBe(`${"b".repeat(29)}-2`);
  });

  it("rejects a path already in the list, naming the row that holds it, whatever its trailing separator", () => {
    const rows = added([], "/a/api");
    const again = addFolder(rows, "/a/api/");
    expect(again).toEqual({ ok: false, error: "This folder is already in the list", duplicateOf: rows[0]?.key });
    expect(addFolder(rows, "  ").ok).toBe(false);
  });

  it("rejects the path of an existing root and frees it once the root is removed", () => {
    let rows = rowsFromRoots([root("api", "/a/api")]);
    expect(addFolder(rows, "/a/api").ok).toBe(false);
    rows = confirmRemove(requestRemove(rows, rows[0]?.key ?? ""), rows[0]?.key ?? "");
    const result = addFolder(rows, "/a/api");
    expect(result.ok).toBe(true);
    // The name is free too: the removed row no longer holds "api".
    expect(result.ok && result.row.name).toBe("api");
  });

  it("removes a new row at once and asks first for an existing one", () => {
    let rows = added(rowsFromRoots([root("api", "/a/api")]), "/b/web");
    const [existing, fresh] = rows;
    rows = requestRemove(rows, fresh?.key ?? "");
    expect(rows.map((r) => r.key)).toEqual([existing?.key]);
    rows = requestRemove(rows, existing?.key ?? "");
    expect(rows[0]?.removal).toBe("confirming");
    expect(keepRow(rows, existing?.key ?? "")[0]?.removal).toBe("none");
    rows = confirmRemove(rows, existing?.key ?? "");
    expect(rows[0]?.removal).toBe("removed");
    expect(undoRemove(rows, existing?.key ?? "")[0]?.removal).toBe("none");
  });

  it("on Undo gives a root a fresh name when its name was reused meanwhile", () => {
    let rows = rowsFromRoots([root("api", "/a/api")]);
    const key = rows[0]?.key ?? "";
    rows = confirmRemove(requestRemove(rows, key), key);
    rows = added(rows, "/b/api");
    expect(rows[1]?.name).toBe("api");
    const undone = undoRemove(rows, key);
    expect(undone[0]?.removal).toBe("none");
    expect(undone[0]?.name).toBe("api-2");
  });

  it("is dirty for a new row, a removal, a rename or a permission change, and clean after Undo or Keep", () => {
    const base = rowsFromRoots([root("api", "/a/api")]);
    const key = base[0]?.key ?? "";
    expect(rowsDirty(base)).toBe(false);
    expect(rowsDirty(patchRow(base, key, { name: "core" }))).toBe(true);
    expect(rowsDirty(patchRow(base, key, { access: "ro" }))).toBe(true);
    expect(rowsDirty(added(base, "/b/web"))).toBe(true);
    const removed = confirmRemove(requestRemove(base, key), key);
    expect(rowsDirty(removed)).toBe(true);
    expect(rowsDirty(undoRemove(removed, key))).toBe(false);
    expect(rowsDirty(keepRow(requestRemove(base, key), key))).toBe(false);
  });

  it("reports a blank or repeated name, and ignores a removed row", () => {
    let rows = rowsFromRoots([root("api", "/a/api"), root("web", "/a/web")]);
    expect(rowProblems(rows)).toEqual([]);
    rows = patchRow(rows, rows[1]?.key ?? "", { name: "api" });
    expect(rowProblems(rows).map((p) => p.key)).toEqual([rows[1]?.key]);
    rows = patchRow(rows, rows[1]?.key ?? "", { name: " " });
    expect(rowProblems(rows)[0]?.message).toBe("Enter a name for this folder");
    expect(rowProblems(confirmRemove(rows, rows[1]?.key ?? ""))).toEqual([]);
  });

  it("reports a name the host would refuse and says what it wants instead", () => {
    let rows = rowsFromRoots([root("api", "/a/api")]);
    const key = rows[0]?.key ?? "";
    for (const bad of ["API", "my app", "-api", "a".repeat(MAX_ROOT_NAME_LENGTH + 1)]) {
      rows = patchRow(rows, key, { name: bad });
      expect(rowProblems(rows)[0]?.message).toBe("Use lowercase letters, numbers, and hyphens (max 32 characters)");
    }
    rows = patchRow(rows, key, { name: "api-2" });
    expect(rowProblems(rows)).toEqual([]);
  });
});
