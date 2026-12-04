// Wire to view model for the vendor and workspace reads. Generated protobuf
// types stay behind this file.

import {
  type Capability,
  type ListCommandsResponse,
  type ListVendorModelsResponse,
  PermissionModeSwitch,
  type Vendor,
  Vendor as VendorEnum,
  type VendorProbe,
  type VendorSession,
} from "../../gen/fugue/vendors/v1/vendors_pb";
import type { Workspace, WorkspaceSummary } from "../../gen/fugue/workspace/v1/workspace_pb";
import {
  NO_CAPABILITY_VM,
  type SessionCommandsVM,
  type PermissionModeSwitch as SwitchName,
  type VendorCapabilityVM,
  type VendorId,
  type VendorModelsVM,
  type VendorProbeVM,
  type VendorSessionVM,
  type WorkspaceSummaryVM,
  type WorkspaceVM,
} from "./composerTypes";

export function vendorIdOf(vendor: Vendor): VendorId | undefined {
  switch (vendor) {
    case VendorEnum.CLAUDE:
      return "claude";
    case VendorEnum.CODEX:
      return "codex";
    case VendorEnum.AGY:
      return "agy";
    default:
      return undefined;
  }
}

export function vendorEnumOf(vendor: VendorId): Vendor {
  switch (vendor) {
    case "claude":
      return VendorEnum.CLAUDE;
    case "codex":
      return VendorEnum.CODEX;
    case "agy":
      return VendorEnum.AGY;
  }
}

const switchOf = (value: PermissionModeSwitch): SwitchName => {
  if (value === PermissionModeSwitch.IMMEDIATE) return "immediate";
  if (value === PermissionModeSwitch.NEXT_TURN) return "next_turn";
  return "none";
};

export function capabilityFromProto(c: Capability | undefined): VendorCapabilityVM {
  if (!c) return NO_CAPABILITY_VM;
  return {
    effort: c.effort,
    steer: c.steer,
    modelList: c.modelList,
    imageInput: c.imageInput,
    fileInput: c.fileInput,
    permissionModeSwitch: switchOf(c.permissionModeSwitch),
    permissionModeOptions: c.permissionModeOptions.map((o) => ({ id: o.id, label: o.label, autoApproves: o.autoApproves })),
  };
}

export function probeFromProto(p: VendorProbe): VendorProbeVM | undefined {
  const vendor = vendorIdOf(p.vendor);
  if (!vendor) return undefined;
  return { vendor, outcome: p.outcome, login: p.login, version: p.version, capability: capabilityFromProto(p.capability) };
}

export function vendorSessionFromProto(s: VendorSession): VendorSessionVM {
  return {
    sessionId: s.sessionId,
    vendor: vendorIdOf(s.vendor),
    state: s.state,
    waitingReason: s.waitingReason,
    workspaceId: s.workspaceId,
    rootName: s.rootName,
    model: s.model,
    effort: s.effort,
    permissionMode: s.permissionMode,
    pendingPermissionMode: s.pendingPermissionMode,
    availablePermissionModes: s.availablePermissionModes,
    closeReason: s.closeReason,
    resumable: s.resumable,
    resumeBlock: s.resumeBlock,
    activity: s.activity,
    activityThinkingTokens: Number(s.activityThinkingTokens),
    createdAt: s.createdAt,
    updatedAt: s.updatedAt,
  };
}

export function modelsFromProto(r: ListVendorModelsResponse): VendorModelsVM {
  return {
    models: r.models.map((m) => ({ id: m.id, label: m.label, isDefault: m.isDefault })),
    unavailableReason: r.unavailableReason,
    refreshing: r.refreshing,
  };
}

const bare = (name: string): string => (name.startsWith("/") ? name.slice(1) : name);

export function commandsFromProto(r: ListCommandsResponse): SessionCommandsVM {
  return {
    revision: Number(r.commandsRevision),
    vendor: r.groups.flatMap((g) => g.vendorCommands.map((c) => bare(c.name))),
    fugue: r.groups.flatMap((g) => g.fugueCommands.map((c) => ({ name: bare(c.name), available: c.available, owner: c.owner }))),
  };
}

export function workspaceFromProto(w: Workspace): WorkspaceVM {
  return { id: w.id, name: w.name, roots: w.roots.map((r) => ({ name: r.name, missing: r.missing })) };
}

export function workspaceSummaryFromProto(w: WorkspaceSummary): WorkspaceSummaryVM {
  return { id: w.id, name: w.name };
}
