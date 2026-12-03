// A host that lives in the page, for the golden shots and the performance run: the real data layer
// and connection manager over an in-memory Connect transport. Nothing here is reachable from the
// production entry; main.tsx loads it only for `?session-preview=…`.

import { clone, create, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { Code, ConnectError, createRouterTransport, type ServiceImpl } from "@connectrpc/connect";
import { AppStateService, ListWindowsResponseSchema, PutWindowResponseSchema } from "../../gen/fugue/appstate/v1/appstate_pb";
import { type SubscribeResponse, SubscribeResponseSchema } from "../../gen/fugue/host/v1/event_pb";
import { HostService } from "../../gen/fugue/host/v1/host_pb";
import { HostStatusResponseSchema } from "../../gen/fugue/host/v1/status_pb";
import { InteractionService, ListPendingResponseSchema, type PendingRequest } from "../../gen/fugue/interaction/v1/interaction_pb";
import {
  TranscriptDeltaSchema,
  type TranscriptEntry,
  TranscriptEntrySchema,
  TranscriptItemEventSchema,
  TranscriptKind,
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
  VendorSessionSchema,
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
  /** Every session answers with its own id in front of the first user message, so a test can tell which transcript opened. */
  readonly tagSessions?: boolean;
  /** The host has no workspace. */
  readonly noWorkspaces?: boolean;
  /** Handlers that replace the default workspace answers (the workspace preview keeps its own state). */
  readonly workspace?: Partial<ServiceImpl<typeof WorkspaceService>>;
  /** Handlers added to the app state service, for example the preferences. */
  readonly appstate?: Partial<ServiceImpl<typeof AppStateService>>;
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
  /** The sessions the host lists now. */
  readonly sessions: () => readonly VendorSession[];
  /** A session appears: ListSessions lists it and `vendor-sessions` reports it. */
  addSession(session: MessageInitShape<typeof VendorSessionSchema>): void;
  /** A session's state changes (`running`, `awaiting_approval`, ...). */
  setSessionState(sessionId: string, state: string): void;
  /** A session is gone: ListSessions stops listing it and the topic answers with a fresh snapshot. */
  removeSession(sessionId: string): void;
  /** Shows `text` as the streaming view of the item, as a delta does. */
  streamInto(session: string, itemId: string, text: string, baseRevision?: number): void;
  /** Records a completed assistant message item on `transcript:<session>`. */
  recordItem(session: string, init: { itemId: string; turnId?: string; text: string }): void;
  /** The newest sequence the scenario holds. */
  readonly lastSequence: number;
  /** Pushes an event on a topic that carries no payload the app reads, such as `workspaces`. */
  emit(topic: string, type: string): void;
}

const INCARNATION = "preview-1";

/** The default answers with a scenario's own handlers laid over them. */
function merged<T extends object>(base: Partial<T>, over: Partial<T> | undefined): Partial<T> {
  return { ...base, ...over };
}

export function createPreviewHost(scenario: PreviewScenario): PreviewHost {
  const channels = new Map<string, Set<Channel>>();
  let starts = 0;
  const sessions: VendorSession[] = scenario.sessions.map((s) => create(VendorSessionSchema, s as never));
  let sessionSeq = 1;
  const publish = (topic: string, message: SubscribeResponse) => {
    for (const channel of channels.get(topic) ?? []) channel.push(message);
  };
  const sessionEvent = (type: string, session: VendorSession) =>
    create(SubscribeResponseSchema, {
      kind: {
        case: "event",
        value: {
          sequence: BigInt(++sessionSeq),
          type,
          payload: new TextEncoder().encode(JSON.stringify({ session_id: session.sessionId, state: session.state })),
        },
      },
    });
  const sessionsSnapshot = () =>
    create(SubscribeResponseSchema, {
      kind: {
        case: "snapshot",
        value: {
          sequence: BigInt(sessionSeq),
          incarnationId: INCARNATION,
          state: new TextEncoder().encode(JSON.stringify({ sessions: sessions.map((s) => ({ session_id: s.sessionId })) })),
        },
      },
    });
  const lastSequence = scenario.entries.reduce((max, e) => Math.max(max, Number(e.sequence)), 0);
  let nextTranscriptSeq = lastSequence;
  let nextDeltaSeq = 0;

  const transport = createRouterTransport(({ service }) => {
    service(HostService, {
      hostStatus: () => create(HostStatusResponseSchema, { hostVersion: "preview", incarnationId: INCARNATION }),
      async *subscribe(req, ctx) {
        const channel = new Channel();
        const set = channels.get(req.topic) ?? new Set<Channel>();
        set.add(channel);
        channels.set(req.topic, set);
        if (req.topic === "vendor-sessions") yield sessionsSnapshot();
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
        const window = all.slice(-req.limit).map((e) => {
          if (!scenario.tagSessions || e.kind !== TranscriptKind.USER_MESSAGE || e.sequence !== 1n) return e;
          const copy = clone(TranscriptEntrySchema, e);
          if (copy.view) copy.view.text = `(session ${req.sessionId}) ${copy.view.text}`;
          return copy;
        });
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
      listSessions: () => create(ListSessionsResponseSchema, { sessions: [...sessions] }),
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
      startSession: (req) => {
        starts++;
        const session = create(VendorSessionSchema, {
          sessionId: "preview-started",
          vendor: req.vendor,
          state: "ready",
          workspaceId: req.workspaceId,
          rootName: req.rootName,
          model: req.profile?.model ?? "",
          updatedAt: new Date().toISOString(),
        });
        sessions.push(session);
        publish("vendor-sessions", sessionEvent("vendor_session.created", session));
        return create(StartSessionResponseSchema, { session: { sessionId: session.sessionId } });
      },
      send: () => create(SendResponseSchema, {}),
    });
    service(
      AppStateService,
      merged(
        {
          listWindows: () => create(ListWindowsResponseSchema, { windows: readWindows().map(toWire) }),
          putWindow: (req) => {
            const windows = readWindows();
            const held = windows.find((w) => w.windowId === req.windowId);
            if ((held?.revision ?? 0) !== Number(req.expectedRevision)) throw new ConnectError("revision conflict", Code.Aborted);
            const next = { windowId: req.windowId, revision: (held?.revision ?? 0) + 1, layout: new TextDecoder().decode(req.layout), updatedAtMs: Date.now() };
            writeWindows([...windows.filter((w) => w.windowId !== req.windowId), next]);
            return create(PutWindowResponseSchema, { revision: BigInt(next.revision) });
          },
        },
        scenario.appstate,
      ),
    );
    service(
      WorkspaceService,
      merged(
        {
          listWorkspaces: () =>
            create(ListWorkspacesResponseSchema, {
              workspaces: scenario.noWorkspaces
                ? []
                : [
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
        },
        scenario.workspace,
      ),
    );
  });

  const manager = new HostConnectionManager({ transport });
  const data = createHostData({ transport, manager });
  manager.start();

  return {
    data,
    starts: () => starts,
    sessions: () => sessions,
    addSession(init) {
      const session = create(VendorSessionSchema, init);
      sessions.push(session);
      publish("vendor-sessions", sessionEvent("vendor_session.created", session));
    },
    setSessionState(sessionId, state) {
      const session = sessions.find((s) => s.sessionId === sessionId);
      if (!session) return;
      session.state = state;
      session.updatedAt = new Date().toISOString();
      publish("vendor-sessions", sessionEvent("vendor_session.state_changed", session));
    },
    removeSession(sessionId) {
      const at = sessions.findIndex((s) => s.sessionId === sessionId);
      if (at < 0) return;
      sessions.splice(at, 1);
      // A removal has no event: the topic ends the stream and the next snapshot lacks the session.
      publish("vendor-sessions", sessionsSnapshot());
    },
    lastSequence,
    emit(topic, type) {
      publish(topic, create(SubscribeResponseSchema, { kind: { case: "event", value: { sequence: BigInt(++sessionSeq), type, payload: new Uint8Array() } } }));
    },
    streamInto(session, itemId, text, baseRevision = 1) {
      const delta = toBinary(TranscriptDeltaSchema, create(TranscriptDeltaSchema, { itemId, baseRevision: BigInt(baseRevision), view: { text } }));
      const message = create(SubscribeResponseSchema, {
        kind: { case: "event", value: { sequence: BigInt(++nextDeltaSeq), type: "transcript.delta", payload: delta } },
      });
      for (const channel of channels.get(`transcript-delta:${session}`) ?? []) channel.push(message);
    },
    recordItem(session, init) {
      const seq = BigInt(++nextTranscriptSeq);
      const item = toBinary(
        TranscriptItemEventSchema,
        create(TranscriptItemEventSchema, {
          itemId: init.itemId,
          turnId: init.turnId ?? "t2",
          kind: TranscriptKind.ASSISTANT_MESSAGE,
          sequence: seq,
          revision: 1n,
          view: { text: init.text },
        }),
      );
      publish(
        `transcript:${session}`,
        create(SubscribeResponseSchema, { kind: { case: "event", value: { sequence: seq, type: "transcript.item", payload: item } } }),
      );
    },
  };
}

/** The preview's saved windows survive a page reload the way the host's survive an app restart. */
const WINDOWS_KEY = "fugue-preview-appstate";

interface StoredWindow {
  readonly windowId: string;
  readonly revision: number;
  readonly layout: string;
  readonly updatedAtMs: number;
}

function readWindows(): StoredWindow[] {
  try {
    return JSON.parse(globalThis.localStorage.getItem(WINDOWS_KEY) ?? "[]") as StoredWindow[];
  } catch {
    return [];
  }
}

function writeWindows(windows: StoredWindow[]): void {
  globalThis.localStorage.setItem(WINDOWS_KEY, JSON.stringify(windows));
}

const toWire = (w: StoredWindow) => ({
  windowId: w.windowId,
  revision: BigInt(w.revision),
  layout: new TextEncoder().encode(w.layout),
  updatedAt: { seconds: BigInt(Math.floor(w.updatedAtMs / 1000)), nanos: (w.updatedAtMs % 1000) * 1e6 },
});

export type EntryInit = MessageInitShape<typeof TranscriptEntrySchema>;

export const entry = (init: EntryInit): TranscriptEntry => create(TranscriptEntrySchema, init);
