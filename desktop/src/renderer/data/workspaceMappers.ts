// Wire to view model for the workspace detail and effective config.

import type { JsonObject } from "@bufbuild/protobuf";
import { type Client, Code, ConnectError } from "@connectrpc/connect";
import type { ConfigIssue, Workspace, WorkspaceService } from "../../gen/fugue/workspace/v1/workspace_pb";
import { publicCodeOf } from "../rpc/errorDetails";
import {
  type ConfigIssueVM,
  type EffectiveConfigVM,
  type RootAccess,
  type RootDetailVM,
  type WorkspaceDetailVM,
  WorkspaceFailure,
  type WorkspaceFailureKind,
} from "./workspaceTypes";

const decoder = new TextDecoder();

export function rootAccessOf(access: string): RootAccess {
  return access === "ro" ? "ro" : "rw";
}

export function workspaceDetailFromProto(w: Workspace): WorkspaceDetailVM {
  const roots: RootDetailVM[] = w.roots.map((r) => ({ name: r.name, path: r.path, access: rootAccessOf(r.access), missing: r.missing }));
  return {
    id: w.id,
    name: w.name,
    roots,
    rawToml: decoder.decode(w.rawToml),
    configHash: w.configHash,
    pendingPolicyConfirmation: w.pendingPolicyConfirmation,
    policyDiff: w.policyDiff.map((d) => ({ key: d.key, oldValue: d.oldValue, newValue: d.newValue })),
    configError:
      w.configErrorKey === "" && w.configErrorLine === 0n
        ? null
        : { key: w.configErrorKey, line: Number(w.configErrorLine), column: Number(w.configErrorColumn) },
  };
}

export function effectiveConfigFromProto(values: JsonObject | undefined, provenance: Readonly<Record<string, bigint>>): EffectiveConfigVM {
  const tiers: Record<string, number> = {};
  for (const [key, tier] of Object.entries(provenance)) tiers[key] = Number(tier);
  return { values: values ?? {}, provenance: tiers };
}

export function configIssueFromProto(issue: ConfigIssue): ConfigIssueVM {
  return { key: issue.key, line: Number(issue.line), column: Number(issue.column), message: issue.message };
}

/** The host prefixes its message with `<public.code>: `; the row shows the words only. */
export function stripCodePrefix(message: string, publicCode: string | undefined): string {
  if (publicCode && message.startsWith(`${publicCode}:`)) return message.slice(publicCode.length + 1).trim();
  const match = /^[a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+:\s+/.exec(message);
  return match ? message.slice(match[0].length) : message;
}

/** Classifies a failure by the host's public code and Connect code only. */
export function classifyWorkspaceError(error: unknown): WorkspaceFailure {
  if (error instanceof WorkspaceFailure) return error;
  const failure = ConnectError.from(error);
  const publicCode = publicCodeOf(failure);
  let kind: WorkspaceFailureKind = "failed";
  if (publicCode === "workspace.config_changed") kind = "config_changed";
  else if (publicCode === "workspace.config_invalid") kind = "config_invalid";
  else if (publicCode === "host.unavailable" || failure.code === Code.Unavailable || failure.code === Code.DeadlineExceeded) kind = "unavailable";
  const words = stripCodePrefix(failure.rawMessage, publicCode);
  const fallback = kind === "unavailable" ? "The host is not reachable." : "The host refused the request.";
  return new WorkspaceFailure(kind, words === "" ? fallback : words, publicCode);
}

export type WorkspaceClient = Client<typeof WorkspaceService>;
