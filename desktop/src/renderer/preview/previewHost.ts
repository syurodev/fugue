// A host that lives in the page, for the golden shots and the performance run: the real data layer
// and connection manager over an in-memory Connect transport. Nothing here is reachable from the
// production entry; main.tsx loads it only for `?session-preview=…`.

import { create, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { createRouterTransport } from "@connectrpc/connect";
import { type SubscribeResponse, SubscribeResponseSchema } from "../../gen/fugue/host/v1/event_pb";
import { HostService } from "../../gen/fugue/host/v1/host_pb";
import { HostStatusResponseSchema } from "../../gen/fugue/host/v1/status_pb";
import { InteractionService, ListPendingResponseSchema, type PendingRequest } from "../../gen/fugue/interaction/v1/interaction_pb";
import {
  TranscriptDeltaSchema,
  type TranscriptEntry,
  TranscriptEntrySchema,
  TranscriptPageResponseSchema,
  TranscriptService,
  TranscriptSnapshotSchema,
} from "../../gen/fugue/transcript/v1/transcript_pb";
import {
  ListSessionsResponseSchema,
  ListVendorModelsResponseSchema,
  ProbeVendorsResponseSchema,
  SendResponseSchema,
  StartSessionResponseSchema,
  Vendor,
  VendorService,
  type VendorSession,
} from "../../gen/fugue/vendors/v1/vendors_pb";
import { GetWorkspaceResponseSchema, ListWorkspacesResponseSchema, WorkspaceService } from "../../gen/fugue/workspace/v1/workspace_pb";
import { createHostData, type HostData } from "../data";
import { HostConnectionManager } from "../rpc/hostConnection";

export interface PreviewScenario {
  readonly entries: readonly TranscriptEntry[];
  readonly pending: readonly PendingRequest[];
  readonly sessions: readonly VendorSession[];
  /** Items the snapshot holds open (they stream). */
  readonly openItemIds: readonly string[];
}

class Channel {
  private readonly queue: SubscribeResponse[] = [];
  private wake: (() => void) | null = null;
  push(message: SubscribeResponse): void {
    this.queue.push(message);
    this.wake?.();
  }
  async *messages(signal: AbortSignal): AsyncGenerator<SubscribeResponse> {
    while (!signal.aborted) {
      const next = this.queue.shift();
      if (next) {
        yield next;
        continue;
      }
      await new Promise<void>((resolve) => {
        this.wake = resolve;
        signal.addEventListener("abort", () => resolve(), { once: true });
      });
    }
  }
}

export interface PreviewHost {
  readonly data: HostData;
  readonly starts: () => number;
  /** Shows `text` as the streaming view of the item, as a delta does. */
  streamInto(session: string, itemId: string, text: string): void;
  /** The newest sequence the scenario holds. */
  readonly lastSequence: number;
}

const INCARNATION = "preview-1";

export function createPreviewHost(scenario: PreviewScenario): PreviewHost {
  const channels = new Map<string, Set<Channel>>();
  let starts = 0;
  const lastSequence = scenario.entries.reduce((max, e) => Math.max(max, Number(e.sequence)), 0);

  const transport = createRouterTransport(({ service }) => {
    service(HostService, {
      hostStatus: () => create(HostStatusResponseSchema, { hostVersion: "preview", incarnationId: INCARNATION }),
      async *subscribe(req, ctx) {
        const channel = new Channel();
        const set = channels.get(req.topic) ?? new Set<Channel>();
        set.add(channel);
        channels.set(req.topic, set);
        if (req.topic.startsWith("transcript:")) {
          const open = scenario.entries.filter((e) => scenario.openItemIds.includes(e.itemId));
          const state = toBinary(
            TranscriptSnapshotSchema,
            create(TranscriptSnapshotSchema, {
              sequence: BigInt(lastSequence),
              sessionState: "running",
              items: open.map((e) => ({
                itemId: e.itemId,
                turnId: e.turnId,
                kind: e.kind,
                sequence: e.sequence,
                revision: e.revision,
                metadata: e.metadata,
                view: e.view,
                turnOrigin: e.turnOrigin,
              })),
            }),
          );
          yield create(SubscribeResponseSchema, { kind: { case: "snapshot", value: { sequence: BigInt(lastSequence), incarnationId: INCARNATION, state } } });
        }
        yield* channel.messages(ctx.signal);
        set.delete(channel);
      },
    });
    service(TranscriptService, {
      transcriptPage(req) {
        const all = scenario.entries.filter((e) => req.beforeSequence === 0n || e.sequence < req.beforeSequence);
        const window = all.slice(-req.limit);
        return create(TranscriptPageResponseSchema, { entries: [...window].reverse(), hasMore: all.length > window.length });
      },
    });
    service(InteractionService, {
      listPending: () => create(ListPendingResponseSchema, { requests: [...scenario.pending], sequence: 1n }),
      answer: (req) => ({ requestId: req.requestId, outcome: req.outcome }) as never,
    });
    service(VendorService, {
      probeVendors: () =>
        create(ProbeVendorsResponseSchema, {
          probes: [
            {
              vendor: Vendor.CLAUDE,
              outcome: "ok",
              login: "logged_in",
              capability: {
                effort: true,
                modelList: true,
                permissionModeSwitch: 1,
                permissionModeOptions: [
                  { id: "default", label: "Ask before edits", autoApproves: false },
                  { id: "acceptEdits", label: "Accept edits", autoApproves: false },
                  { id: "plan", label: "Plan mode", autoApproves: false },
                  { id: "auto", label: "auto", autoApproves: true },
                ],
              },
            },
            {
              vendor: Vendor.CODEX,
              outcome: "ok",
              login: "logged_in",
              capability: {
                effort: true,
                modelList: true,
                permissionModeSwitch: 2,
                permissionModeOptions: [
                  { id: "on-request", label: "on-request", autoApproves: false },
                  { id: "never", label: "never", autoApproves: true },
                ],
              },
            },
            { vendor: Vendor.AGY, outcome: "not_installed", login: "unknown", capability: { effort: false, modelList: false } },
          ],
        }),
      listSessions: () => create(ListSessionsResponseSchema, { sessions: [...scenario.sessions] }),
      listVendorModels: (req) => {
        if (req.vendor === Vendor.CLAUDE)
          return create(ListVendorModelsResponseSchema, {
            models: ["claude-opus-4-7", "claude-sonnet-4-6", "claude-haiku-4-5"].map((id, i) => ({ id, label: id, isDefault: i === 1 })),
            refreshing: false,
          });
        if (req.vendor === Vendor.CODEX)
          return create(ListVendorModelsResponseSchema, {
            models: ["gpt-5.2-codex", "gpt-5.2", "o4-mini"].map((id, i) => ({ id, label: id, isDefault: i === 0 })),
            refreshing: true,
          });
        return create(ListVendorModelsResponseSchema, { models: [], unavailableReason: "not_installed" });
      },
      startSession: () => {
        starts++;
        return create(StartSessionResponseSchema, { session: { sessionId: "preview-started" } });
      },
      send: () => create(SendResponseSchema, {}),
    });
    service(WorkspaceService, {
      listWorkspaces: () =>
        create(ListWorkspacesResponseSchema, {
          workspaces: [
            { id: "ws1", name: "fugue" },
            { id: "ws2", name: "base-doc" },
          ],
        }),
      getWorkspace: (req) =>
        create(GetWorkspaceResponseSchema, {
          workspace: {
            id: req.id,
            name: req.id === "ws1" ? "fugue" : "base-doc",
            roots: [
              { name: "desktop", path: "/w/desktop", access: "rw" },
              { name: "core", path: "/w/core", access: "rw" },
            ],
          },
        }),
    });
  });

  const manager = new HostConnectionManager({ transport });
  const data = createHostData({ transport, manager });
  manager.start();

  return {
    data,
    starts: () => starts,
    lastSequence,
    streamInto(session, itemId, text) {
      const delta = toBinary(TranscriptDeltaSchema, create(TranscriptDeltaSchema, { itemId, baseRevision: 1n, view: { text } }));
      const message = create(SubscribeResponseSchema, { kind: { case: "event", value: { sequence: 0n, type: "transcript.delta", payload: delta } } });
      for (const channel of channels.get(`transcript-delta:${session}`) ?? []) channel.push(message);
    },
  };
}

export type EntryInit = MessageInitShape<typeof TranscriptEntrySchema>;

export const entry = (init: EntryInit): TranscriptEntry => create(TranscriptEntrySchema, init);
