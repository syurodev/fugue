import { describe, expect, it } from "vitest";
import type { RootDetailVM, WorkspaceActions, WorkspaceDetailVM } from "../../data";
import { WorkspaceFailure } from "../../data";
import { applyStepToRows, type ChainStep, planCreate, planSave, runChain } from "./changeChain";
import { addFolder, confirmRemove, type FolderRow, patchRow, requestRemove, rowsFromRoots } from "./folderRows";

const root = (name: string, path: string): RootDetailVM => ({ name, path, access: "rw", missing: false });

function detail(id: string, name: string, hash: string, roots: readonly RootDetailVM[] = []): WorkspaceDetailVM {
  return { id, name, roots, rawToml: `name = "${name}"\n`, configHash: hash, pendingPolicyConfirmation: false, policyDiff: [], configError: null };
}

/** A host that hands out h1, h2, … and refuses a call whose expected hash is not the latest. */
function fakeHost(options: { failOn?: string; startAt?: number } = {}) {
  const calls: string[] = [];
  let n = options.startAt ?? 0;
  let current = detail("ws-1", "ws", `h${n}`);
  const step = (label: string, expected: string): WorkspaceDetailVM => {
    calls.push(`${label}@${expected}`);
    if (options.failOn === label) throw new WorkspaceFailure("failed", `host refused ${label}`);
    if (expected !== current.configHash) throw new WorkspaceFailure("config_changed", "stale", "workspace.config_changed");
    n += 1;
    current = { ...current, configHash: `h${n}` };
    return current;
  };
  const unused = () => Promise.reject(new Error("not used"));
  const actions: WorkspaceActions = {
    getDetail: unused,
    getEffectiveConfig: unused,
    validateConfig: unused,
    updateConfig: unused,
    patchConfig: unused,
    confirmConfig: unused,
    rejectConfig: unused,
    deleteWorkspace: unused,
    createWorkspace: async (name) => {
      calls.push(`create:${name}`);
      current = detail("ws-1", name, "h0");
      return current;
    },
    addRoot: async (_id, r, hash) => step(`add:${r.name}`, hash),
    removeRoot: async (_id, name, hash) => step(`remove:${name}`, hash),
    updateRoot: async (_id, r, hash) => step(`edit:${r.name}->${r.newName}:${r.access}`, hash),
    renameWorkspace: async (_id, name, hash) => step(`rename:${name}`, hash),
  };
  const setCurrentHash = (hash: string) => {
    current = { ...current, configHash: hash };
  };
  return { actions, calls, setCurrentHash };
}

function newRows(...paths: string[]): readonly FolderRow[] {
  let rows: readonly FolderRow[] = [];
  for (const path of paths) {
    const result = addFolder(rows, path);
    if (!result.ok) throw new Error(result.error);
    rows = result.rows;
  }
  return rows;
}

describe("New workspace chain (DA-E19)", () => {
  it("creates, then adds each row in list order, each on the hash the step before returned", async () => {
    const host = fakeHost();
    const rows = newRows("/a/api", "/b/web");
    const outcome = await runChain(host.actions, null, planCreate(null, " ws ", rows));
    expect(outcome.failed).toBeNull();
    expect(host.calls).toEqual(["create:ws", "add:api@h0", "add:web@h1"]);
    expect(outcome.baseline?.configHash).toBe("h2");
  });

  it("keeps the workspace and the roots added when a step fails, and a second run continues from the failing row only", async () => {
    const failing = fakeHost({ failOn: "add:web" });
    let rows = newRows("/a/api", "/b/web", "/c/docs");
    const first = await runChain(failing.actions, null, planCreate(null, "ws", rows), (step) => {
      rows = applyStepToRows(rows, step);
    });
    expect(first.failed?.failure.message).toBe("host refused add:web");
    expect(first.failed?.step).toMatchObject({ kind: "add", input: { name: "web" } });
    expect(first.baseline?.id).toBe("ws-1");
    // api was added and is now a root the host has; web and docs are still new.
    expect(rows.map((r) => `${r.name}:${r.origin}`)).toEqual(["api:existing", "web:new", "docs:new"]);
    expect(failing.calls).toEqual(["create:ws", "add:api@h0", "add:web@h1"]);

    // Retry with a host that accepts: no second create, no second add of api, and the chain goes on at web.
    const retry = fakeHost({ startAt: 1 });
    const plan = planCreate(first.baseline, "ws", rows);
    expect(plan.map((s) => (s.kind === "add" ? `add:${s.input.name}` : s.kind))).toEqual(["add:web", "add:docs"]);
    const second = await runChain(retry.actions, first.baseline, plan);
    expect(second.failed).toBeNull();
    expect(retry.calls).toEqual(["add:web@h1", "add:docs@h2"]);
  });

  it("lets the user fix or drop the failing row and press again", async () => {
    const failing = fakeHost({ failOn: "add:web" });
    let rows = newRows("/a/api", "/b/web");
    const first = await runChain(failing.actions, null, planCreate(null, "ws", rows), (step) => {
      rows = applyStepToRows(rows, step);
    });
    const webKey = rows[1]?.key ?? "";
    rows = requestRemove(rows, webKey);
    expect(planCreate(first.baseline, "ws", rows)).toEqual([]);
    rows = newRows("/a/api", "/b/web");
    expect(
      planCreate(first.baseline, "ws", patchRow(rows, rows[1]?.key ?? "", { name: "site" })).map((s) => (s.kind === "add" ? s.input.name : s.kind)),
    ).toEqual(["api", "site"]);
  });
});

describe("Workspace settings save chain (DA-E20)", () => {
  const baseline = detail("ws-1", "ws", "h0", [root("api", "/a/api"), root("web", "/b/web"), root("docs", "/c/docs")]);

  it("sends rename, then removes, then edits, then adds, in that order and in list order within each group", async () => {
    let rows = rowsFromRoots(baseline.roots);
    const [api, web, docs] = rows;
    rows = confirmRemove(requestRemove(rows, docs?.key ?? ""), docs?.key ?? "");
    rows = confirmRemove(requestRemove(rows, api?.key ?? ""), api?.key ?? "");
    rows = patchRow(rows, web?.key ?? "", { name: "site", access: "ro" });
    const added = addFolder(rows, "/d/new");
    if (!added.ok) throw new Error(added.error);
    rows = added.rows;

    const plan = planSave(baseline, " renamed ", rows);
    expect(plan.map((s: ChainStep) => s.kind)).toEqual(["rename", "remove", "remove", "edit", "add"]);

    const host = fakeHost();
    const outcome = await runChain(host.actions, baseline, plan);
    expect(outcome.failed).toBeNull();
    expect(host.calls).toEqual(["rename:renamed@h0", "remove:api@h1", "remove:docs@h2", "edit:web->site:ro@h3", "add:new@h4"]);
  });

  it("plans nothing when nothing changed, and no rename for an unchanged name", () => {
    expect(planSave(baseline, "ws", rowsFromRoots(baseline.roots))).toEqual([]);
  });

  it("stops at a stale hash with the failure marked config_changed and sends nothing after it", async () => {
    const host = fakeHost();
    host.setCurrentHash("someone-else");
    let rows = rowsFromRoots(baseline.roots);
    rows = confirmRemove(requestRemove(rows, rows[0]?.key ?? ""), rows[0]?.key ?? "");
    rows = patchRow(rows, rows[1]?.key ?? "", { access: "ro" });
    const outcome = await runChain(host.actions, baseline, planSave(baseline, "ws", rows));
    expect(outcome.failed?.failure.kind).toBe("config_changed");
    expect(host.calls).toEqual(["remove:api@h0"]);
    expect(outcome.done).toEqual([]);
  });

  it("folds each success into the rows: removed rows go, edits and adds become the saved state", async () => {
    const host = fakeHost({ failOn: "add:new" });
    let rows = rowsFromRoots(baseline.roots);
    rows = confirmRemove(requestRemove(rows, rows[2]?.key ?? ""), rows[2]?.key ?? "");
    rows = patchRow(rows, rows[0]?.key ?? "", { name: "core" });
    const added = addFolder(rows, "/d/new");
    if (!added.ok) throw new Error(added.error);
    rows = added.rows;
    const outcome = await runChain(host.actions, baseline, planSave(baseline, "ws", rows), (step) => {
      rows = applyStepToRows(rows, step);
    });
    expect(outcome.failed?.step.kind).toBe("add");
    expect(rows.map((r) => `${r.name}:${r.origin}:${r.savedName}`)).toEqual(["core:existing:core", "web:existing:web", "new:new:"]);
    // A second press plans only the add that failed.
    expect(planSave(outcome.baseline ?? baseline, "ws", rows).map((s) => s.kind)).toEqual(["add"]);
  });
});
