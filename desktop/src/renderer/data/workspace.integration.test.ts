import { create } from "@bufbuild/protobuf";
import { Code } from "@connectrpc/connect";
import { describe, expect, it, vi } from "vitest";
import { GetPreferencesResponseSchema, PutPreferencesResponseSchema } from "../../gen/fugue/appstate/v1/appstate_pb";
import {
  type AddRootRequest,
  AddRootResponseSchema,
  ConfigPatchOp,
  ConfirmWorkspaceConfigResponseSchema,
  CreateWorkspaceResponseSchema,
  DeleteWorkspaceResponseSchema,
  GetEffectiveConfigResponseSchema,
  GetWorkspaceResponseSchema,
  type PatchWorkspaceConfigRequest,
  PatchWorkspaceConfigResponseSchema,
  RemoveRootResponseSchema,
  type UpdateRootRequest,
  UpdateRootResponseSchema,
  type UpdateWorkspaceConfigRequest,
  UpdateWorkspaceConfigResponseSchema,
  ValidateConfigResponseSchema,
  WorkspaceSchema,
} from "../../gen/fugue/workspace/v1/workspace_pb";
import { hostError } from "../../testing/fakeHost";
import { until } from "../../testing/harness";
import { queryKeys } from "./queryKeys";
import { eventMessage, startDataLayer } from "./testing/dataHarness";
import { WorkspaceFailure } from "./workspaceTypes";

const enc = new TextEncoder();
const dec = new TextDecoder();

type WorkspaceInit = Parameters<typeof create<typeof WorkspaceSchema>>[1];

function workspace(over: { hash?: string; toml?: string } & NonNullable<WorkspaceInit> = {}) {
  const { hash, toml, ...rest } = over;
  return create(WorkspaceSchema, {
    id: "ws-1",
    name: "fugue",
    configHash: hash ?? "h0",
    rawToml: enc.encode(toml ?? 'name = "fugue"\nmode = "strict"\n'),
    roots: [{ name: "api", path: "/a/api", access: "rw", missing: false }],
    ...rest,
  });
}

describe("workspace dialogs and settings over the fake host (FUG-148)", () => {
  it("creates a workspace and adds roots, each call carrying the hash the one before returned", async () => {
    const adds: AddRootRequest[] = [];
    const layer = await startDataLayer({
      workspace: {
        createWorkspace: () => create(CreateWorkspaceResponseSchema, { workspace: workspace({ hash: "h0", roots: [] }) }),
        addRoot: (req) => {
          adds.push(req);
          return create(AddRootResponseSchema, { workspace: workspace({ hash: `h${adds.length}`, roots: [] }) });
        },
      },
    });
    await layer.connected();
    const actions = layer.data.workspaces;
    const created = await actions.createWorkspace("fugue");
    const first = await actions.addRoot(created.id, { name: "api", path: "/a/api", access: "rw" }, created.configHash);
    await actions.addRoot(created.id, { name: "web", path: "/b/web", access: "ro" }, first.configHash);
    expect(adds.map((a) => [a.id, a.name, a.path, a.access, a.expectedHash])).toEqual([
      ["ws-1", "api", "/a/api", "rw", "h0"],
      ["ws-1", "web", "/b/web", "ro", "h1"],
    ]);
  });

  it("maps the detail: roots with access, the config as text, the hash and the pending policy change", async () => {
    const layer = await startDataLayer({
      workspace: {
        getWorkspace: () =>
          create(GetWorkspaceResponseSchema, {
            workspace: workspace({
              roots: [{ name: "api", path: "/a/api", access: "ro", missing: true }],
              pendingPolicyConfirmation: true,
              policyDiff: [{ key: "approval_mode", oldValue: "ask", newValue: "auto" }],
              configErrorKey: "teams.max",
              configErrorLine: 4n,
              configErrorColumn: 2n,
            }),
          }),
      },
    });
    await layer.connected();
    expect(await layer.data.workspaces.getDetail("ws-1")).toEqual({
      id: "ws-1",
      name: "fugue",
      roots: [{ name: "api", path: "/a/api", access: "ro", missing: true }],
      rawToml: 'name = "fugue"\nmode = "strict"\n',
      configHash: "h0",
      pendingPolicyConfirmation: true,
      policyDiff: [{ key: "approval_mode", oldValue: "ask", newValue: "auto" }],
      configError: { key: "teams.max", line: 4, column: 2 },
    });
  });

  it("classifies failures by the host's public code and strips the code from the message shown on the row", async () => {
    const layer = await startDataLayer({
      workspace: {
        addRoot: () => {
          throw hostError("workspace.root_invalid: the path must be absolute", Code.InvalidArgument, "workspace.root_invalid");
        },
        removeRoot: () => {
          throw hostError("workspace.config_changed: the configuration changed", Code.Aborted, "workspace.config_changed");
        },
        updateRoot: () => {
          throw hostError("raw", Code.InvalidArgument, "workspace.config_invalid");
        },
        deleteWorkspace: () => {
          throw hostError("raw", Code.Unavailable, "host.unavailable");
        },
      },
    });
    await layer.connected();
    const w = layer.data.workspaces;
    await expect(w.addRoot("ws-1", { name: "a", path: "rel", access: "rw" }, "h0")).rejects.toMatchObject({
      kind: "failed",
      message: "the path must be absolute",
      publicCode: "workspace.root_invalid",
    });
    await expect(w.removeRoot("ws-1", "a", "h0")).rejects.toMatchObject({ kind: "config_changed", publicCode: "workspace.config_changed" });
    await expect(w.updateRoot("ws-1", { name: "a", newName: "b", path: "/a", access: "rw" }, "h0")).rejects.toMatchObject({ kind: "config_invalid" });
    await expect(w.deleteWorkspace("ws-1", "h0", "x")).rejects.toMatchObject({ kind: "unavailable" });
    await expect(w.removeRoot("ws-1", "a", "h0")).rejects.toBeInstanceOf(WorkspaceFailure);
  });

  it("renames through the raw config: reads the workspace, changes only the name line, and posts it on the expected hash", async () => {
    const posts: UpdateWorkspaceConfigRequest[] = [];
    const layer = await startDataLayer({
      workspace: {
        getWorkspace: () =>
          create(GetWorkspaceResponseSchema, { workspace: workspace({ hash: "h5", toml: '# note\nname = "fugue"\nmode = "strict"\n[teams]\nname = "x"\n' }) }),
        updateWorkspaceConfig: (req) => {
          posts.push(req);
          return create(UpdateWorkspaceConfigResponseSchema, { workspace: workspace({ hash: "h6", name: "core" }) });
        },
      },
    });
    await layer.connected();
    const renamed = await layer.data.workspaces.renameWorkspace("ws-1", "core", "h5");
    expect(renamed.configHash).toBe("h6");
    expect(posts).toHaveLength(1);
    expect(posts[0]?.expectedHash).toBe("h5");
    expect(dec.decode(posts[0]?.rawToml)).toBe('# note\nname = "core"\nmode = "strict"\n[teams]\nname = "x"\n');
  });

  it("fails a rename as stale, posting nothing, when the workspace's hash is no longer the one the dialog read", async () => {
    const posts: UpdateWorkspaceConfigRequest[] = [];
    const layer = await startDataLayer({
      workspace: {
        getWorkspace: () => create(GetWorkspaceResponseSchema, { workspace: workspace({ hash: "h9" }) }),
        updateWorkspaceConfig: (req) => {
          posts.push(req);
          return create(UpdateWorkspaceConfigResponseSchema, { workspace: workspace() });
        },
      },
    });
    await layer.connected();
    await expect(layer.data.workspaces.renameWorkspace("ws-1", "core", "h5")).rejects.toMatchObject({
      kind: "config_changed",
      publicCode: "workspace.config_changed",
    });
    expect(posts).toEqual([]);
  });

  it("refuses a rename whose edit would touch more than the name, posting nothing", async () => {
    const posts: UpdateWorkspaceConfigRequest[] = [];
    const layer = await startDataLayer({
      workspace: {
        getWorkspace: () => create(GetWorkspaceResponseSchema, { workspace: workspace({ hash: "h5", toml: '"name" = "fugue"\n' }) }),
        updateWorkspaceConfig: (req) => {
          posts.push(req);
          return create(UpdateWorkspaceConfigResponseSchema, { workspace: workspace() });
        },
      },
    });
    await layer.connected();
    await expect(layer.data.workspaces.renameWorkspace("ws-1", "core", "h5")).rejects.toMatchObject({ kind: "name_patch" });
    expect(posts).toEqual([]);
  });

  it("sends root updates, config patches, validation, confirm, reject and delete with their hashes", async () => {
    const updates: UpdateRootRequest[] = [];
    const patches: PatchWorkspaceConfigRequest[] = [];
    const seen: string[] = [];
    const layer = await startDataLayer({
      workspace: {
        updateRoot: (req) => {
          updates.push(req);
          return create(UpdateRootResponseSchema, { workspace: workspace({ hash: "h1" }) });
        },
        removeRoot: () => create(RemoveRootResponseSchema, { workspace: workspace({ hash: "h2" }) }),
        patchWorkspaceConfig: (req) => {
          patches.push(req);
          return create(PatchWorkspaceConfigResponseSchema, { workspace: workspace({ hash: "h3" }) });
        },
        validateConfig: (req) => {
          seen.push(`validate:${dec.decode(req.rawToml)}`);
          return create(ValidateConfigResponseSchema, { issues: [{ key: "mode", line: 2n, column: 1n, message: "unknown mode" }] });
        },
        confirmWorkspaceConfig: (req) => {
          seen.push(`confirm:${req.expectedHash}`);
          return create(ConfirmWorkspaceConfigResponseSchema, { workspace: workspace({ hash: "h4" }) });
        },
        deleteWorkspace: (req) => {
          seen.push(`delete:${req.id}:${req.expectedHash}:${req.confirmName}`);
          return create(DeleteWorkspaceResponseSchema, { id: req.id });
        },
      },
    });
    await layer.connected();
    const w = layer.data.workspaces;
    await w.updateRoot("ws-1", { name: "api", newName: "core", path: "/a/api", access: "ro" }, "h0");
    expect(updates[0]).toMatchObject({ id: "ws-1", name: "api", newName: "core", path: "/a/api", access: "ro", expectedHash: "h0" });
    await w.patchConfig(
      "ws-1",
      [
        { dottedKey: "approval_mode", value: "ask" },
        { dottedKey: "teams.max_agents", value: 3 },
        { dottedKey: "old", value: undefined },
      ],
      "h2",
    );
    expect(patches[0]?.expectedHash).toBe("h2");
    expect(patches[0]?.commandId).not.toBe("");
    expect(patches[0]?.patches.map((p) => [p.dottedKey, p.op])).toEqual([
      ["approval_mode", ConfigPatchOp.SET],
      ["teams.max_agents", ConfigPatchOp.SET],
      ["old", ConfigPatchOp.DELETE],
    ]);
    expect(await w.validateConfig("ws-1", 'mode = "x"')).toEqual([{ key: "mode", line: 2, column: 1, message: "unknown mode" }]);
    await w.confirmConfig("ws-1", "h3");
    await w.deleteWorkspace("ws-1", "h4", "fugue");
    expect(seen).toEqual(['validate:mode = "x"', "confirm:h3", "delete:ws-1:h4:fugue"]);
  });

  it("reads the effective config with the tier of each key", async () => {
    const layer = await startDataLayer({
      workspace: {
        getEffectiveConfig: () =>
          create(GetEffectiveConfigResponseSchema, {
            values: { approval_mode: "ask", teams: { max_agents: 3 } },
            provenance: { approval_mode: 3n, "teams.max_agents": 1n },
          }),
      },
    });
    await layer.connected();
    expect(await layer.data.workspaces.getEffectiveConfig("ws-1")).toEqual({
      values: { approval_mode: "ask", teams: { max_agents: 3 } },
      provenance: { approval_mode: 3, "teams.max_agents": 1 },
    });
  });

  it("marks every workspace read stale after a write that succeeded, and not after one that failed", async () => {
    const layer = await startDataLayer({
      workspace: {
        removeRoot: () => create(RemoveRootResponseSchema, { workspace: workspace() }),
        addRoot: () => {
          throw hostError("raw", Code.InvalidArgument, "workspace.root_invalid");
        },
      },
    });
    await layer.connected();
    const spy = vi.spyOn(layer.data.queryClient, "invalidateQueries");
    await expect(layer.data.workspaces.addRoot("ws-1", { name: "a", path: "x", access: "rw" }, "h0")).rejects.toBeInstanceOf(WorkspaceFailure);
    expect(spy).not.toHaveBeenCalled();
    await layer.data.workspaces.removeRoot("ws-1", "api", "h0");
    expect(spy).toHaveBeenCalledWith({ queryKey: queryKeys.workspacesAll });
  });

  it("reads the detail queries again when the workspaces topic speaks", async () => {
    const layer = await startDataLayer();
    await layer.connected();
    await until(() => layer.feeds.subscribedTo("workspaces") > 0);
    const spy = vi.spyOn(layer.data.queryClient, "invalidateQueries");
    layer.feeds.push("workspaces", eventMessage(2, "updated", enc.encode('{"id":"ws-1"}')));
    await until(() => spy.mock.calls.some(([filters]) => JSON.stringify(filters?.queryKey) === JSON.stringify(queryKeys.workspacesAll)));
    // The prefix covers the composer's reads and the detail and effective-config reads alike.
    expect(queryKeys.workspaceDetail("ws-1").slice(0, 1)).toEqual(queryKeys.workspacesAll);
    expect(queryKeys.effectiveConfig("ws-1").slice(0, 1)).toEqual(queryKeys.workspacesAll);
  });
});

describe("app preferences over the fake host (FUG-148)", () => {
  it("reads the document and its revision, and saves under CAS keeping the stored scale", async () => {
    const puts: { expectedRevision: bigint; document: unknown }[] = [];
    const layer = await startDataLayer({
      appstate: {
        getPreferences: () =>
          create(GetPreferencesResponseSchema, { revision: 4n, preferences: enc.encode('{"schema_version":1,"theme_mode":"dark","ui_scale":1.25}') }),
        putPreferences: (req) => {
          puts.push({ expectedRevision: req.expectedRevision, document: JSON.parse(dec.decode(req.preferences)) });
          return create(PutPreferencesResponseSchema, { revision: req.expectedRevision + 1n });
        },
      },
    });
    await layer.connected();
    const prefs = await layer.data.preferences.get();
    expect(prefs).toEqual({ themeMode: "dark", uiScale: 1.25, revision: 4n, higherSchema: false });
    expect(await layer.data.preferences.put({ themeMode: "light", uiScale: prefs.uiScale }, prefs.revision)).toBe(5n);
    expect(puts).toEqual([{ expectedRevision: 4n, document: { schema_version: 1, theme_mode: "light", ui_scale: 1.25 } }]);
  });

  it("reports a revision conflict as a stale write and marks the preferences stale after a save", async () => {
    let conflict = true;
    const layer = await startDataLayer({
      appstate: {
        putPreferences: (req) => {
          if (conflict) throw hostError("raw", Code.Aborted, "appstate.revision_conflict");
          return create(PutPreferencesResponseSchema, { revision: req.expectedRevision + 1n });
        },
      },
    });
    await layer.connected();
    const spy = vi.spyOn(layer.data.queryClient, "invalidateQueries");
    await expect(layer.data.preferences.put({ themeMode: "dark", uiScale: 1 }, 1n)).rejects.toMatchObject({ kind: "config_changed" });
    expect(spy).not.toHaveBeenCalled();
    conflict = false;
    await layer.data.preferences.put({ themeMode: "dark", uiScale: 1 }, 1n);
    expect(spy).toHaveBeenCalledWith({ queryKey: queryKeys.preferences });
  });
});
