// The composer's reads and writes: vendor probes, model lists, workspaces,
// sessions, and the draft session's first send (StartSession, then Send).

import { type Client, Code, ConnectError } from "@connectrpc/connect";
import type { VendorService } from "../../gen/fugue/vendors/v1/vendors_pb";
import type { WorkspaceService } from "../../gen/fugue/workspace/v1/workspace_pb";
import { publicCodeOf } from "../rpc/errorDetails";
import {
  commandsFromProto,
  contextUsageFromProto,
  mcpAuthResultFromProto,
  mcpServersFromProto,
  modelsFromProto,
  probeFromProto,
  vendorEnumOf,
  vendorSessionFromProto,
  workspaceFromProto,
  workspaceSummaryFromProto,
} from "./composerMappers";
import {
  type BackgroundTaskResultVM,
  type CancelQueuedResultVM,
  type ContextUsageVM,
  DraftSendError,
  type DraftStartInput,
  type FileSearchVM,
  type McpAuthResultVM,
  type McpServerStatusVM,
  type PromptAttachmentInput,
  type SessionCommandsVM,
  type VendorId,
  type VendorModelsVM,
  type VendorProbeVM,
  type VendorSessionVM,
  type WorkspaceDirEntryVM,
  type WorkspaceSummaryVM,
  type WorkspaceVM,
} from "./composerTypes";

export interface ComposerActions {
  probeVendors(): Promise<readonly VendorProbeVM[]>;
  listSessions(): Promise<readonly VendorSessionVM[]>;
  listVendorModels(vendor: VendorId, accountId: string, refresh: boolean): Promise<VendorModelsVM>;
  listCommands(sessionId: string): Promise<SessionCommandsVM>;
  listWorkspaces(): Promise<readonly WorkspaceSummaryVM[]>;
  getWorkspace(id: string): Promise<WorkspaceVM | undefined>;
  listWorkspaceDir(workspaceId: string, rootName: string, path: string): Promise<readonly WorkspaceDirEntryVM[]>;
  /** Quick open: ranked file paths across the roots of a workspace (FUG-267). */
  findWorkspaceFiles(workspaceId: string, query: string, limit: number): Promise<FileSearchVM>;
  /** Sends a prompt into a running session with its own command id. */
  send(sessionId: string, text: string, attachments?: readonly PromptAttachmentInput[]): Promise<void>;
  /** Steers a currently running turn with new input and attachments. */
  steer(sessionId: string, text: string, attachments?: readonly PromptAttachmentInput[]): Promise<void>;
  interrupt(sessionId: string): Promise<void>;
  setSessionMode(sessionId: string, mode: string): Promise<void>;
  setSessionModel(sessionId: string, model: string): Promise<void>;
  getContextUsage(sessionId: string): Promise<ContextUsageVM>;
  getSessionMcpStatus(sessionId: string): Promise<readonly McpServerStatusVM[]>;
  reconnectSessionMcp(sessionId: string, name: string): Promise<void>;
  toggleSessionMcp(sessionId: string, name: string, enabled: boolean): Promise<void>;
  authenticateSessionMcp(sessionId: string, name: string): Promise<McpAuthResultVM>;
  submitSessionMcpOAuthCallback(sessionId: string, name: string, callbackUrl: string): Promise<void>;
  stopSessionTask(sessionId: string, taskId: string): Promise<void>;
  backgroundSessionTask(sessionId: string, toolUseId: string): Promise<BackgroundTaskResultVM>;
  cancelSessionQueued(sessionId: string): Promise<CancelQueuedResultVM>;
  /** A sender for one draft session: see `DraftSender`. */
  draftSender(): DraftSender;
}

/**
 * Starts a draft session on the first send. While a send runs a second one is
 * refused; if StartSession succeeded and Send failed, the next attempt sends
 * to the session already created instead of starting another.
 */
export interface DraftSender {
  /** Resolves with the new session id. Rejects with a `DraftSendError`. */
  send(input: DraftStartInput): Promise<string>;
  readonly busy: boolean;
}

interface Deps {
  readonly vendors: Client<typeof VendorService>;
  readonly workspaces: Client<typeof WorkspaceService>;
}

/** Turns any failure into the host's public code and message; the message is the host's own words. */
export function sendFailure(error: unknown, sessionId: string | undefined): DraftSendError {
  const failure = ConnectError.from(error);
  const code = publicCodeOf(failure) ?? (failure.code === Code.Unavailable ? "host.unavailable" : "failed");
  return new DraftSendError(code, failure.rawMessage, sessionId);
}

export function createComposerActions({ vendors, workspaces }: Deps): ComposerActions {
  const send = async (sessionId: string, text: string, attachments: readonly PromptAttachmentInput[] = []): Promise<void> => {
    await vendors.send({
      commandId: crypto.randomUUID(),
      sessionId,
      text,
      attachments: attachments.map((a) => ({ name: a.name, mediaType: a.mediaType, data: a.data })),
    });
  };
  const steer = async (sessionId: string, text: string, attachments: readonly PromptAttachmentInput[] = []): Promise<void> => {
    await vendors.steer({
      commandId: crypto.randomUUID(),
      sessionId,
      text,
      attachments: attachments.map((a) => ({ name: a.name, mediaType: a.mediaType, data: a.data })),
    });
  };
  return {
    async probeVendors() {
      const res = await vendors.probeVendors({ vendors: [] });
      return res.probes.flatMap((p) => probeFromProto(p) ?? []);
    },
    async listSessions() {
      return (await vendors.listSessions({})).sessions.map(vendorSessionFromProto);
    },
    async listVendorModels(vendor, accountId, refresh) {
      return modelsFromProto(await vendors.listVendorModels({ vendor: vendorEnumOf(vendor), accountId, refresh }));
    },
    async listCommands(sessionId) {
      return commandsFromProto(await vendors.listCommands({ sessionId }));
    },
    async listWorkspaces() {
      return (await workspaces.listWorkspaces({})).workspaces.map(workspaceSummaryFromProto);
    },
    async getWorkspace(id) {
      const res = await workspaces.getWorkspace({ id });
      return res.workspace ? workspaceFromProto(res.workspace) : undefined;
    },
    async listWorkspaceDir(workspaceId, rootName, path) {
      const res = await workspaces.listWorkspaceDir({ workspaceId, rootName, path });
      return res.entries.map((entry) => ({ name: entry.name, kind: entry.kind, size: Number(entry.size), ignored: entry.ignored }));
    },
    async findWorkspaceFiles(workspaceId, query, limit) {
      const res = await workspaces.findWorkspaceFiles({ workspaceId, query, limit });
      return { files: res.files.map((f) => ({ rootName: f.rootName, path: f.path })), truncated: res.truncated };
    },
    send,
    steer,
    async interrupt(sessionId) {
      await vendors.interrupt({ commandId: crypto.randomUUID(), sessionId });
    },
    async setSessionMode(sessionId, mode) {
      await vendors.setSessionMode({ commandId: crypto.randomUUID(), sessionId, mode });
    },
    async setSessionModel(sessionId, model) {
      await vendors.setSessionModel({ commandId: crypto.randomUUID(), sessionId, model });
    },
    async getContextUsage(sessionId) {
      return contextUsageFromProto(await vendors.getContextUsage({ sessionId }));
    },
    async getSessionMcpStatus(sessionId) {
      return mcpServersFromProto(await vendors.getSessionMcpStatus({ sessionId }));
    },
    async reconnectSessionMcp(sessionId, name) {
      await vendors.reconnectSessionMcp({ commandId: crypto.randomUUID(), sessionId, name });
    },
    async toggleSessionMcp(sessionId, name, enabled) {
      await vendors.toggleSessionMcp({ commandId: crypto.randomUUID(), sessionId, name, enabled });
    },
    async authenticateSessionMcp(sessionId, name) {
      return mcpAuthResultFromProto(await vendors.authenticateSessionMcp({ commandId: crypto.randomUUID(), sessionId, name }));
    },
    async submitSessionMcpOAuthCallback(sessionId, name, callbackUrl) {
      await vendors.submitSessionMcpOAuthCallback({ commandId: crypto.randomUUID(), sessionId, name, callbackUrl });
    },
    async stopSessionTask(sessionId, taskId) {
      await vendors.stopSessionTask({ commandId: crypto.randomUUID(), sessionId, taskId });
    },
    async backgroundSessionTask(sessionId, toolUseId) {
      const res = await vendors.backgroundSessionTask({ commandId: crypto.randomUUID(), sessionId, toolUseId });
      return { background: res.background };
    },
    async cancelSessionQueued(sessionId) {
      const res = await vendors.cancelSessionQueued({ commandId: crypto.randomUUID(), sessionId });
      return { cancelled: res.cancelled, stillQueued: res.stillQueued };
    },
    draftSender() {
      let started: string | undefined;
      let busy = false;
      return {
        get busy() {
          return busy;
        },
        async send(input) {
          if (busy) throw new DraftSendError("draft.busy", "A send is already in progress", started);
          busy = true;
          try {
            if (started === undefined) {
              try {
                const res = await vendors.startSession({
                  commandId: crypto.randomUUID(),
                  vendor: vendorEnumOf(input.vendor),
                  workspaceId: input.workspaceId,
                  rootName: input.rootName,
                  profile: { model: input.model, effort: input.effort, resumeSessionId: "", permissionMode: input.permissionMode },
                });
                started = res.session?.sessionId;
              } catch (error) {
                throw sendFailure(error, undefined);
              }
              if (!started) throw new DraftSendError("failed", "The host did not return a session id", undefined);
            }
            try {
              await send(started, input.text, input.attachments);
            } catch (error) {
              throw sendFailure(error, started);
            }
            return started;
          } finally {
            busy = false;
          }
        },
      };
    },
  };
}
