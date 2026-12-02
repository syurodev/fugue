// The wired app frame (HostFrame) over a workspace host that keeps state, for
// the Playwright specs of the workspace dialogs and the settings screen
// (FUG-148, DA-E19, DA-E20). Workspaces, their roots and config hash change as
// the page's calls arrive, a `workspaces` event follows every write, and a
// spec can make the next call to a method fail through
// `window.__workspacePreview`. Query: `workspace-preview=1`, `theme`, and
// `seed=empty` for a host with no workspace.

import { create } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { useMemo } from "react";
import { GetPreferencesResponseSchema, PutPreferencesResponseSchema } from "../../gen/fugue/appstate/v1/appstate_pb";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import {
  AddRootResponseSchema,
  ConfirmWorkspaceConfigResponseSchema,
  CreateWorkspaceResponseSchema,
  DeleteWorkspaceResponseSchema,
  GetEffectiveConfigResponseSchema,
  GetWorkspaceResponseSchema,
  ListWorkspacesResponseSchema,
  RejectWorkspaceConfigResponseSchema,
  RemoveRootResponseSchema,
  UpdateRootResponseSchema,
  UpdateWorkspaceConfigResponseSchema,
  ValidateConfigResponseSchema,
  type Workspace,
  WorkspaceSchema,
} from "../../gen/fugue/workspace/v1/workspace_pb";
import { HostDataProvider } from "../data";
import { HostFrame } from "../HostFrame";
import { createPreviewHost, type PreviewHost } from "./previewHost";
import { transcriptScenario } from "./scenarios";

interface HostRoot {
  name: string;
  path: string;
  access: string;
}

interface HostWorkspace {
  id: string;
  name: string;
  hash: number;
  roots: HostRoot[];
  pending: boolean;
}

export interface WorkspacePreviewControl {
  /** What the page asked the host to do, in order: `method:detail@hash`. */
  readonly calls: string[];
  /** Makes the next call to `method` fail with the host's public code and message. */
  failNext(method: string, publicCode: string, message: string, code?: Code): void;
  /** Changes the workspace the way another client would: the hash moves and a `workspaces` event is pushed. */
  changeElsewhere(id: string): void;
  /** Marks a workspace as waiting for a policy confirmation. */
  holdPolicyChange(id: string): void;
}

declare global {
  interface Window {
    __workspacePreview?: WorkspacePreviewControl;
  }
}

const encoder = new TextEncoder();
const decoder = new TextDecoder();

function hostError(message: string, code: Code, publicCode: string): ConnectError {
  return new ConnectError(`${publicCode}: ${message}`, code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);
}

const hashOf = (ws: HostWorkspace) => `h${ws.hash}`;
const tomlOf = (ws: HostWorkspace) => `name = "${ws.name}"\nmode = "strict"\n`;

function wire(ws: HostWorkspace): Workspace {
  return create(WorkspaceSchema, {
    id: ws.id,
    name: ws.name,
    roots: ws.roots.map((r) => ({ ...r, missing: false })),
    rawToml: encoder.encode(tomlOf(ws)),
    configHash: hashOf(ws),
    pendingPolicyConfirmation: ws.pending,
    policyDiff: ws.pending ? [{ key: "approval_mode", oldValue: "ask", newValue: "auto" }] : [],
  });
}

function seedWorkspaces(empty: boolean): HostWorkspace[] {
  if (empty) return [];
  return [
    {
      id: "ws-fugue",
      name: "fugue",
      hash: 1,
      pending: false,
      roots: [
        { name: "desktop", path: "/Users/syuro/Workspace/PERSONAL/dev-kit/fugue-harness/desktop", access: "rw" },
        { name: "core", path: "/Users/syuro/Workspace/PERSONAL/dev-kit/fugue-harness", access: "rw" },
        { name: "base-doc", path: "/Users/syuro/Workspace/PERSONAL/dev-kit/base-doc/content/projects/dev-kit/core-harness", access: "ro" },
      ],
    },
    {
      id: "ws-docs",
      name: "base-doc",
      hash: 1,
      pending: false,
      roots: [{ name: "docs", path: "/Users/syuro/Workspace/PERSONAL/dev-kit/base-doc", access: "rw" }],
    },
  ];
}

function createHost(empty: boolean, theme: "light" | "dark"): PreviewHost {
  const workspaces = seedWorkspaces(empty);
  const failures = new Map<string, { publicCode: string; message: string; code: Code }>();
  const calls: string[] = [];
  let created = 0;
  let host: PreviewHost | undefined;
  const changed = () => host?.emit("workspaces", "workspace.changed");

  const find = (id: string): HostWorkspace => {
    const ws = workspaces.find((w) => w.id === id);
    if (!ws) throw hostError("no such workspace", Code.NotFound, "workspace.not_found");
    return ws;
  };
  // Every write: record it, fail it when a spec asked, and refuse a hash that is not the stored one.
  const write = (method: string, id: string, detail: string, expected: string): HostWorkspace => {
    calls.push(`${method}:${detail}@${expected}`);
    const planned = failures.get(method);
    if (planned) {
      failures.delete(method);
      throw hostError(planned.message, planned.code, planned.publicCode);
    }
    const ws = find(id);
    if (expected !== hashOf(ws)) throw hostError("the configuration changed since it was reviewed", Code.Aborted, "workspace.config_changed");
    return ws;
  };
  const bump = (ws: HostWorkspace): Workspace => {
    ws.hash += 1;
    changed();
    return wire(ws);
  };
  const requireName = (ws: HostWorkspace, name: string, except?: string) => {
    if (ws.roots.some((r) => r.name === name && r.name !== except))
      throw hostError(`a root named ${name} already exists`, Code.AlreadyExists, "workspace.root_exists");
  };

  // The stored theme is the page's `theme` parameter, so the preference the frame applies agrees with the shot.
  let prefs = { revision: 1n, document: JSON.stringify({ schema_version: 1, theme_mode: theme, ui_scale: 1 }) };

  host = createPreviewHost({
    ...transcriptScenario(false),
    tagSessions: true,
    sessions: [],
    noWorkspaces: empty,
    workspace: {
      listWorkspaces: () => create(ListWorkspacesResponseSchema, { workspaces: workspaces.map((w) => ({ id: w.id, name: w.name })) }),
      getWorkspace: (req) => create(GetWorkspaceResponseSchema, { workspace: wire(find(req.id)) }),
      createWorkspace: (req) => {
        calls.push(`create:${req.name}`);
        const planned = failures.get("create");
        if (planned) {
          failures.delete("create");
          throw hostError(planned.message, planned.code, planned.publicCode);
        }
        created += 1;
        const ws: HostWorkspace = { id: `ws-new-${created}`, name: req.name, hash: 1, roots: [], pending: false };
        workspaces.push(ws);
        changed();
        return create(CreateWorkspaceResponseSchema, { workspace: wire(ws) });
      },
      addRoot: (req) => {
        const ws = write("add", req.id, req.name, req.expectedHash);
        if (!req.path.startsWith("/")) throw hostError("the folder path must be absolute", Code.InvalidArgument, "workspace.root_invalid");
        requireName(ws, req.name);
        ws.roots.push({ name: req.name, path: req.path, access: req.access });
        return create(AddRootResponseSchema, { workspace: bump(ws) });
      },
      removeRoot: (req) => {
        const ws = write("remove", req.id, req.name, req.expectedHash);
        ws.roots = ws.roots.filter((r) => r.name !== req.name);
        return create(RemoveRootResponseSchema, { workspace: bump(ws) });
      },
      updateRoot: (req) => {
        const ws = write("edit", req.id, `${req.name}->${req.newName}:${req.access}`, req.expectedHash);
        requireName(ws, req.newName, req.name);
        ws.roots = ws.roots.map((r) => (r.name === req.name ? { name: req.newName, path: r.path, access: req.access } : r));
        return create(UpdateRootResponseSchema, { workspace: bump(ws) });
      },
      updateWorkspaceConfig: (req) => {
        const text = decoder.decode(req.rawToml);
        const ws = write("config", req.id, text.split("\n")[0] ?? "", req.expectedHash);
        const name = /^name = "(.*)"$/m.exec(text)?.[1];
        if (name !== undefined) ws.name = name;
        return create(UpdateWorkspaceConfigResponseSchema, { workspace: bump(ws) });
      },
      validateConfig: (req) => {
        const text = decoder.decode(req.rawToml);
        const line = text.split("\n").findIndex((l) => l.includes("bad_key"));
        return create(ValidateConfigResponseSchema, {
          issues: line < 0 ? [] : [{ key: "bad_key", line: BigInt(line + 1), column: 1n, message: "unknown key bad_key" }],
        });
      },
      getEffectiveConfig: () =>
        create(GetEffectiveConfigResponseSchema, {
          values: { approval_mode: "ask", sandbox_profile: "workspace-write", teams: { max_agents: 4 } },
          provenance: { approval_mode: 3n, sandbox_profile: 1n, "teams.max_agents": 2n },
        }),
      confirmWorkspaceConfig: (req) => {
        const ws = write("confirm", req.id, "", req.expectedHash);
        ws.pending = false;
        return create(ConfirmWorkspaceConfigResponseSchema, { workspace: bump(ws) });
      },
      rejectWorkspaceConfig: (req) => {
        const ws = write("reject", req.id, "", req.expectedHash);
        ws.pending = false;
        return create(RejectWorkspaceConfigResponseSchema, { workspace: bump(ws) });
      },
      deleteWorkspace: (req) => {
        const ws = write("delete", req.id, req.confirmName, req.expectedHash);
        if (req.confirmName !== ws.name) throw hostError("the name does not match", Code.InvalidArgument, "workspace.confirm_mismatch");
        workspaces.splice(workspaces.indexOf(ws), 1);
        changed();
        return create(DeleteWorkspaceResponseSchema, { id: req.id });
      },
    },
    appstate: {
      getPreferences: () => create(GetPreferencesResponseSchema, { revision: prefs.revision, preferences: encoder.encode(prefs.document) }),
      putPreferences: (req) => {
        if (req.expectedRevision !== prefs.revision) throw hostError("revision conflict", Code.Aborted, "appstate.revision_conflict");
        prefs = { revision: prefs.revision + 1n, document: decoder.decode(req.preferences) };
        calls.push(`prefs:${prefs.document}`);
        return create(PutPreferencesResponseSchema, { revision: prefs.revision });
      },
    },
  });

  window.__workspacePreview = {
    calls,
    failNext: (method, publicCode, message, code = Code.InvalidArgument) => void failures.set(method, { publicCode, message, code }),
    changeElsewhere: (id) => {
      find(id).hash += 1;
      changed();
    },
    holdPolicyChange: (id) => {
      const ws = find(id);
      ws.pending = true;
      ws.hash += 1;
      changed();
    },
  };
  return host;
}

export function WorkspacePreview() {
  const params = new URLSearchParams(window.location.search);
  const theme = params.get("theme") === "dark" ? "dark" : "light";
  const empty = params.get("seed") === "empty";
  const host = useMemo(() => createHost(empty, theme), [empty, theme]);
  return (
    <HostDataProvider data={host.data}>
      <HostFrame connected connecting={false} initialTheme={theme} platformOverride="linux" />
    </HostDataProvider>
  );
}
