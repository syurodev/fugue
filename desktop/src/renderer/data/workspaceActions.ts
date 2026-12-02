// The workspace reads and writes the dialogs and the settings screen use
// (FUG-148). Every write carries the hash the caller holds (compare-and-swap)
// and answers with the workspace as it is afterwards, so a chain of changes
// passes each answer's `configHash` to the next call. Failures reject with a
// `WorkspaceFailure`; nothing here guesses at a host message.

import { create } from "@bufbuild/protobuf";
import { ValueSchema } from "@bufbuild/protobuf/wkt";
import { ConfigPatchOp, ConfigPatchSchema, type Workspace } from "../../gen/fugue/workspace/v1/workspace_pb";
import { patchConfigName } from "./tomlName";
import { classifyWorkspaceError, configIssueFromProto, effectiveConfigFromProto, type WorkspaceClient, workspaceDetailFromProto } from "./workspaceMappers";
import {
  type ConfigIssueVM,
  type EffectiveConfigVM,
  type PutRootInput,
  type UpdateRootInput,
  type WorkspaceDetailVM,
  WorkspaceFailure,
} from "./workspaceTypes";

const encoder = new TextEncoder();

export type ConfigPatchValue = string | number | boolean | null;

export interface ConfigPatchInput {
  readonly dottedKey: string;
  /** `undefined` deletes the key. */
  readonly value: ConfigPatchValue | undefined;
}

export interface WorkspaceActions {
  getDetail(id: string): Promise<WorkspaceDetailVM>;
  getEffectiveConfig(id: string): Promise<EffectiveConfigVM>;
  validateConfig(id: string, rawToml: string): Promise<readonly ConfigIssueVM[]>;
  createWorkspace(name: string): Promise<WorkspaceDetailVM>;
  addRoot(id: string, root: PutRootInput, expectedHash: string): Promise<WorkspaceDetailVM>;
  removeRoot(id: string, name: string, expectedHash: string): Promise<WorkspaceDetailVM>;
  updateRoot(id: string, input: UpdateRootInput, expectedHash: string): Promise<WorkspaceDetailVM>;
  /**
   * Renames the workspace through its raw config. The config is read again and
   * must still carry `expectedHash`; otherwise nothing is posted and the call
   * fails as a stale hash, the same as a refused compare-and-swap.
   */
  renameWorkspace(id: string, name: string, expectedHash: string): Promise<WorkspaceDetailVM>;
  updateConfig(id: string, rawToml: string, expectedHash: string): Promise<WorkspaceDetailVM>;
  patchConfig(id: string, patches: readonly ConfigPatchInput[], expectedHash: string): Promise<WorkspaceDetailVM>;
  confirmConfig(id: string, expectedHash: string): Promise<WorkspaceDetailVM>;
  rejectConfig(id: string, expectedHash: string): Promise<WorkspaceDetailVM>;
  deleteWorkspace(id: string, expectedHash: string, confirmName: string): Promise<void>;
}

function structValue(value: ConfigPatchValue) {
  if (value === null) return create(ValueSchema, { kind: { case: "nullValue", value: 0 } });
  if (typeof value === "string") return create(ValueSchema, { kind: { case: "stringValue", value } });
  if (typeof value === "number") return create(ValueSchema, { kind: { case: "numberValue", value } });
  return create(ValueSchema, { kind: { case: "boolValue", value } });
}

async function guard<T>(call: () => Promise<T>): Promise<T> {
  try {
    return await call();
  } catch (error) {
    throw classifyWorkspaceError(error);
  }
}

export function createWorkspaceActions(client: WorkspaceClient): WorkspaceActions {
  const detail = (res: { workspace?: Workspace }): WorkspaceDetailVM => {
    if (!res.workspace) throw new WorkspaceFailure("failed", "The host did not return the workspace");
    return workspaceDetailFromProto(res.workspace);
  };
  const getDetail = (id: string) => guard(async () => detail(await client.getWorkspace({ id })));
  return {
    getDetail,
    getEffectiveConfig: (id) =>
      guard(async () => {
        const res = await client.getEffectiveConfig({ id });
        return effectiveConfigFromProto(res.values, res.provenance);
      }),
    validateConfig: (id, rawToml) =>
      guard(async () => (await client.validateConfig({ id, rawToml: encoder.encode(rawToml) })).issues.map(configIssueFromProto)),
    createWorkspace: (name) => guard(async () => detail(await client.createWorkspace({ name }))),
    addRoot: (id, root, expectedHash) =>
      guard(async () => detail(await client.addRoot({ id, name: root.name, path: root.path, access: root.access, expectedHash }))),
    removeRoot: (id, name, expectedHash) => guard(async () => detail(await client.removeRoot({ id, name, expectedHash }))),
    updateRoot: (id, input, expectedHash) =>
      guard(async () =>
        detail(await client.updateRoot({ id, name: input.name, newName: input.newName, path: input.path, access: input.access, expectedHash })),
      ),
    async renameWorkspace(id, name, expectedHash) {
      const current = await getDetail(id);
      if (current.configHash !== expectedHash)
        throw new WorkspaceFailure("config_changed", "The workspace changed since it was reviewed", "workspace.config_changed");
      const rawToml = encoder.encode(patchConfigName(current.rawToml, name));
      return guard(async () => detail(await client.updateWorkspaceConfig({ id, rawToml, expectedHash })));
    },
    updateConfig: (id, rawToml, expectedHash) =>
      guard(async () => detail(await client.updateWorkspaceConfig({ id, rawToml: encoder.encode(rawToml), expectedHash }))),
    patchConfig: (id, patches, expectedHash) =>
      guard(async () =>
        detail(
          await client.patchWorkspaceConfig({
            commandId: crypto.randomUUID(),
            workspaceId: id,
            expectedHash,
            patches: patches.map((p) =>
              p.value === undefined
                ? create(ConfigPatchSchema, { dottedKey: p.dottedKey, op: ConfigPatchOp.DELETE })
                : create(ConfigPatchSchema, { dottedKey: p.dottedKey, op: ConfigPatchOp.SET, value: structValue(p.value) }),
            ),
          }),
        ),
      ),
    confirmConfig: (id, expectedHash) => guard(async () => detail(await client.confirmWorkspaceConfig({ id, expectedHash }))),
    rejectConfig: (id, expectedHash) => guard(async () => detail(await client.rejectWorkspaceConfig({ id, expectedHash }))),
    deleteWorkspace: (id, expectedHash, confirmName) =>
      guard(async () => {
        await client.deleteWorkspace({ id, expectedHash, confirmName });
      }),
  };
}
