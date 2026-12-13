// A host that lives in the page, for the golden shots and the performance run: the real data layer
// and connection manager over an in-memory Connect transport. Nothing here is reachable from the
// production entry; main.tsx loads it only for `?session-preview=…`.

import { clone, create, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { Code, ConnectError, createRouterTransport, type ServiceImpl } from "@connectrpc/connect";
import { AppStateService, ListWindowsResponseSchema, PutWindowResponseSchema } from "../../gen/fugue/appstate/v1/appstate_pb";
import { DatabaseService } from "../../gen/fugue/database/v1/database_pb";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { type SubscribeResponse, SubscribeResponseSchema } from "../../gen/fugue/host/v1/event_pb";
import { HostService } from "../../gen/fugue/host/v1/host_pb";
import { HostStatusResponseSchema } from "../../gen/fugue/host/v1/status_pb";
import { InteractionService, ListPendingResponseSchema, type PendingRequest } from "../../gen/fugue/interaction/v1/interaction_pb";
import { LangService, ListLanguageServersResponseSchema } from "../../gen/fugue/lang/v1/lang_pb";
import { ListEntriesResponseSchema, MemoryService } from "../../gen/fugue/memory/v1/memory_pb";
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
  GetStatusResponseSchema,
  LockResponseSchema,
  SetupResponseSchema,
  UnlockResponseSchema,
  UnlockWithRecoveryResponseSchema,
  VaultService,
  VaultStatusSchema,
} from "../../gen/fugue/vault/v1/vault_pb";
import {
  AuthenticateSessionMcpResponseSchema,
  BackgroundSessionTaskResponseSchema,
  CancelSessionQueuedResponseSchema,
  GetContextUsageResponseSchema,
  GetSessionMcpStatusResponseSchema,
  ListCommandsResponseSchema,
  ListSessionsResponseSchema,
  ListVendorModelsResponseSchema,
  ProbeVendorsResponseSchema,
  ReconnectSessionMcpResponseSchema,
  SendResponseSchema,
  SetSessionModelResponseSchema,
  StartSessionResponseSchema,
  StopSessionTaskResponseSchema,
  SubmitSessionMcpOAuthCallbackResponseSchema,
  ToggleSessionMcpResponseSchema,
  Vendor,
  VendorService,
  type VendorSession,
  VendorSessionSchema,
} from "../../gen/fugue/vendors/v1/vendors_pb";
import { GetWorkItemResponseSchema, ListWorkItemsResponseSchema, WorkItemPRReaderState, WorkItemService } from "../../gen/fugue/workitems/v1/workitems_pb";
import { GetWorkspaceResponseSchema, ListWorkspacesResponseSchema, WorkspaceService } from "../../gen/fugue/workspace/v1/workspace_pb";
import { createHostData, type HostData } from "../data";
import { HostConnectionManager } from "../rpc/hostConnection";

export interface PreviewScenario {
  readonly entries: readonly TranscriptEntry[];
  readonly pending: readonly PendingRequest[];
  readonly sessions: readonly VendorSession[];
  /** The session state the snapshot reports; `running` when absent. */
  readonly sessionState?: string;
  /** Items the snapshot holds open (they stream). */
  readonly openItemIds: readonly string[];
  /** Every session answers with its own id in front of the first user message, so a test can tell which transcript opened. */
  readonly tagSessions?: boolean;
  /** The MCP servers `GetSessionMcpStatus` lists; filesystem, github and postgres when absent. */
  readonly mcpServers?: readonly { readonly name: string; readonly status: string }[];
  /** What the vault holds when the host starts; unlocked when absent. */
  readonly vault?: "unlocked" | "locked" | "not_configured";
  /** The host has no workspace. */
  readonly noWorkspaces?: boolean;
  /** Handlers that replace the default workspace answers (the workspace preview keeps its own state). */
  readonly workspace?: Partial<ServiceImpl<typeof WorkspaceService>>;
  /** The language server service (fugue.lang.v1); the default knows no server, so no page shows a language server setting. */
  readonly lang?: Partial<ServiceImpl<typeof LangService>>;
  /** Handlers added to the app state service, for example the preferences. */
  readonly appstate?: Partial<ServiceImpl<typeof AppStateService>>;
  /** Handlers that replace the default vendor answers (a scenario that lists models with their effort levels). */
  readonly vendor?: Partial<ServiceImpl<typeof VendorService>>;
  /** The task hub's answers (fugue.workitems.v1); the default answers with an empty list. */
  readonly workitems?: Partial<ServiceImpl<typeof WorkItemService>>;
  /** Workspace memory's answers (fugue.memory.v1); the default answers with no entries. */
  readonly memory?: Partial<ServiceImpl<typeof MemoryService>>;
  /** The database service (fugue.database.v1), for a scene that runs a `.sql` file (FUG-293); the default has none. */
  readonly database?: Partial<ServiceImpl<typeof DatabaseService>>;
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
  /** How many ListCommands calls the host has answered. */
  readonly commandCalls: () => number;
  /** The sessions the host lists now. */
  readonly sessions: () => readonly VendorSession[];
  /** A session appears: ListSessions lists it and `vendor-sessions` reports it. */
  addSession(session: MessageInitShape<typeof VendorSessionSchema>): void;
  /** The context window the next GetContextUsage answers, as a share of 200k; and how many reads the host has answered. */
  setContextPercent(percent: number): void;
  setContextCategories(cats: readonly { readonly name: string; readonly tokens: number; readonly deferred?: boolean }[]): void;
  readonly contextReads: () => number;
  /** A session's state changes (`running`, `awaiting_approval`, ...). */
  setSessionState(sessionId: string, state: string): void;
  /** A session is gone: ListSessions stops listing it and the topic answers with a fresh snapshot. */
  removeSession(sessionId: string): void;
  /** Shows `text` as the streaming view of the item, as a delta does; `kind` is the item kind the host sends (absent: unspecified, an older host). */
  streamInto(session: string, itemId: string, text: string, baseRevision?: number, kind?: PreviewItemKind): void;
  /** Records a completed assistant message (or reasoning) item on `transcript:<session>`. */
  recordItem(session: string, init: { itemId: string; turnId?: string; text: string; kind?: PreviewItemKind; durationMillis?: number }): void;
  /** The newest sequence the scenario holds. */
  readonly lastSequence: number;
  /** The vault is locked from outside the app (the host, another window): `getStatus` answers `locked` and the `vault` topic speaks. */
  lockVault(): void;
  /** Pushes an event on a topic; `payload` is sent as JSON when the app reads one (`workspace_files`), empty for a bare signal such as `workspaces`. */
  emit(topic: string, type: string, payload?: unknown): void;
}

/** The item kinds a preview scenario streams or records. */
export type PreviewItemKind = "assistant_message" | "reasoning";

const PREVIEW_KINDS: Readonly<Record<PreviewItemKind, TranscriptKind>> = {
  assistant_message: TranscriptKind.ASSISTANT_MESSAGE,
  reasoning: TranscriptKind.REASONING,
};

const INCARNATION = "preview-1";

// The slash menu's vendor list as the host sends it: one description is short, one runs to the host's cap (so the
// row truncates it), and one command has none.
const PREVIEW_VENDOR_COMMANDS = [
  { name: "compact", description: "Free up context by summarizing the conversation so far" },
  { name: "review", description: "Review the current diff or a PR for bugs" },
  {
    name: "swarm",
    description:
      "(Preview & Quota Heavy) Run a swarm: several agents working in parallel on one task, each in its own conversation, collaborating through a shared message board. Use when the work splits into pieces that can be done at the sa…",
  },
  { name: "init", description: "" },
  { name: "recompile", description: "Rebuild the project and report what changed" },
];

/** The passphrase and recovery key the preview vault accepts. */
export const PREVIEW_VAULT_PASSPHRASE = "preview passphrase 1";
export const PREVIEW_VAULT_RECOVERY_KEY = "PREVIEW-RECOVERY-KEY-0000-1111-2222";

function vaultRefusal(code: Code, publicCode: string): ConnectError {
  return new ConnectError("preview host refusal", code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);
}

/** The default answers with a scenario's own handlers laid over them. */
function merged<T extends object>(base: Partial<T>, over: Partial<T> | undefined): Partial<T> {
  return { ...base, ...over };
}

export function createPreviewHost(scenario: PreviewScenario): PreviewHost {
  const channels = new Map<string, Set<Channel>>();
  let starts = 0;
  let commandCalls = 0;
  let contextPercentNow = 42;
  let contextCategoriesOverride: readonly { readonly name: string; readonly tokens: number; readonly deferred?: boolean }[] | undefined;
  let contextUsageReads = 0;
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
  let vaultState: string = scenario.vault ?? "unlocked";
  let vaultRevision = 1n;
  const vaultStatus = () => create(VaultStatusSchema, { state: vaultState, revision: vaultRevision, incarnation: INCARNATION });
  const moveVault = (next: string) => {
    vaultState = next;
    vaultRevision += 1n;
    publish(
      "vault",
      create(SubscribeResponseSchema, {
        kind: { case: "event", value: { sequence: BigInt(++sessionSeq), type: "vault.state_changed", payload: new Uint8Array() } },
      }),
    );
    return vaultStatus();
  };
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
              sessionState: scenario.sessionState ?? "running",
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
    service(VaultService, {
      getStatus: () => create(GetStatusResponseSchema, { status: vaultStatus() }),
      setup: (req) => {
        if (vaultState !== "not_configured") throw vaultRefusal(Code.FailedPrecondition, "vault.already_configured");
        if (req.passphrase.byteLength < 8) throw vaultRefusal(Code.InvalidArgument, "request.invalid");
        return create(SetupResponseSchema, { status: moveVault("unlocked"), recoveryKey: new TextEncoder().encode(PREVIEW_VAULT_RECOVERY_KEY) });
      },
      unlock: (req) => {
        if (new TextDecoder().decode(req.passphrase) !== PREVIEW_VAULT_PASSPHRASE) throw vaultRefusal(Code.PermissionDenied, "vault.invalid_passphrase");
        return create(UnlockResponseSchema, { status: moveVault("unlocked") });
      },
      unlockWithRecovery: (req) => {
        if (new TextDecoder().decode(req.recoveryKey) !== PREVIEW_VAULT_RECOVERY_KEY) throw vaultRefusal(Code.PermissionDenied, "vault.invalid_passphrase");
        return create(UnlockWithRecoveryResponseSchema, { status: moveVault("unlocked") });
      },
      lock: () => create(LockResponseSchema, { status: moveVault("locked") }),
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
      answer: (req) => {
        const w = globalThis as unknown as { __previewAnswers?: Array<{ requestId: string; outcome: string; optionId: string }> };
        w.__previewAnswers ??= [];
        w.__previewAnswers.push({ requestId: req.requestId, outcome: req.outcome, optionId: req.optionId ?? "" });
        return { requestId: req.requestId, outcome: req.outcome } as never;
      },
    });
    service(
      VendorService,
      merged<ServiceImpl<typeof VendorService>>(
        {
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
                    liveModelSwitch: true,
                    contextUsage: true,
                    liveMcpControl: true,
                    backgroundTaskControl: true,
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
          listCommands: () => {
            commandCalls++;
            return create(ListCommandsResponseSchema, {
              commandsRevision: 7n,
              groups: [
                { name: "vendor", vendorCommands: PREVIEW_VENDOR_COMMANDS },
                {
                  name: "fugue",
                  fugueCommands: [
                    { name: "/fugue:team", available: false, owner: "F11.2" },
                    { name: "/fugue:solo", available: false, owner: "F11.2" },
                    { name: "/fugue:account", available: true, owner: "F9.10" },
                  ],
                },
              ],
            });
          },
          listSessions: () => create(ListSessionsResponseSchema, { sessions: [...sessions] }),
          listVendorModels: (req) => {
            if (req.vendor === Vendor.CLAUDE)
              return create(ListVendorModelsResponseSchema, {
                // Claude lists its own default alias first, as the real vendor does.
                models: [
                  { id: "default", label: "Default (recommended)", isDefault: true },
                  ...["claude-opus-4-7", "claude-sonnet-4-6", "claude-haiku-4-5"].map((id) => ({ id, label: id, isDefault: false })),
                ],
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
          setSessionModel: (req) => {
            const idx = sessions.findIndex((s) => s.sessionId === req.sessionId);
            if (idx >= 0) {
              const existing = sessions[idx];
              if (existing) {
                const updated = create(VendorSessionSchema, { ...existing, model: req.model, updatedAt: new Date().toISOString() });
                sessions[idx] = updated;
                publish("vendor-sessions", sessionEvent("vendor_session.state_changed", updated));
                return create(SetSessionModelResponseSchema, { session: updated });
              }
            }
            return create(SetSessionModelResponseSchema, {});
          },
          getContextUsage: (req) => {
            contextUsageReads++;
            const sess = sessions.find((s) => s.sessionId === req.sessionId);
            return create(GetContextUsageResponseSchema, {
              model: sess?.model || "claude-sonnet-4-6",
              usedTokens: BigInt(contextPercentNow * 2000),
              windowTokens: 200000n,
              percentage: contextPercentNow,
              categories: (
                contextCategoriesOverride ?? [
                  { name: "System prompt", tokens: 12000, deferred: false },
                  { name: "Messages", tokens: 48000, deferred: false },
                  { name: "Tools", tokens: 16000, deferred: false },
                  { name: "MCP tools", tokens: 8000, deferred: true },
                ]
              ).map((c) => ({ name: c.name, tokens: BigInt(c.tokens), deferred: Boolean(c.deferred) })),
              autoCompactEnabled: true,
              autoCompactAt: 160000n,
            });
          },
          getSessionMcpStatus: () =>
            create(GetSessionMcpStatusResponseSchema, {
              servers: [
                ...(scenario.mcpServers ?? [
                  { name: "filesystem", status: "connected" },
                  { name: "github", status: "needs-auth" },
                  { name: "postgres", status: "disabled" },
                ]),
              ],
            }),
          reconnectSessionMcp: () => create(ReconnectSessionMcpResponseSchema, {}),
          toggleSessionMcp: () => create(ToggleSessionMcpResponseSchema, {}),
          authenticateSessionMcp: () =>
            create(AuthenticateSessionMcpResponseSchema, {
              authUrl: "https://example.com/oauth/authorize",
              callbackExpected: true,
            }),
          submitSessionMcpOAuthCallback: () => create(SubmitSessionMcpOAuthCallbackResponseSchema, {}),
          stopSessionTask: () => create(StopSessionTaskResponseSchema, {}),
          backgroundSessionTask: () => create(BackgroundSessionTaskResponseSchema, { background: true }),
          cancelSessionQueued: () => create(CancelSessionQueuedResponseSchema, { cancelled: ["queued-1"], stillQueued: [] }),
        },
        scenario.vendor,
      ),
    );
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
      WorkItemService,
      merged(
        {
          listWorkItems: () =>
            create(ListWorkItemsResponseSchema, {
              items: [],
              prReaderState: WorkItemPRReaderState.WORK_ITEM_PR_READER_STATE_OK,
              prReaderHint: "",
            }),
          getWorkItem: () => create(GetWorkItemResponseSchema, { prReaderState: WorkItemPRReaderState.WORK_ITEM_PR_READER_STATE_OK, prReaderHint: "" }),
        },
        scenario.workitems,
      ),
    );
    service(DatabaseService, merged({}, scenario.database));
    service(LangService, merged({ listLanguageServers: () => create(ListLanguageServersResponseSchema, { servers: [] }) }, scenario.lang));
    service(MemoryService, merged({ listEntries: () => create(ListEntriesResponseSchema, { entries: [] }) }, scenario.memory));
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
    commandCalls: () => commandCalls,
    sessions: () => sessions,
    addSession(init) {
      const session = create(VendorSessionSchema, init);
      sessions.push(session);
      publish("vendor-sessions", sessionEvent("vendor_session.created", session));
    },
    setContextPercent(percent) {
      contextPercentNow = percent;
    },
    setContextCategories(cats) {
      contextCategoriesOverride = cats;
    },
    contextReads: () => contextUsageReads,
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
    lockVault() {
      moveVault("locked");
    },
    emit(topic, type, payload) {
      const bytes = payload === undefined ? new Uint8Array() : new TextEncoder().encode(JSON.stringify(payload));
      publish(topic, create(SubscribeResponseSchema, { kind: { case: "event", value: { sequence: BigInt(++sessionSeq), type, payload: bytes } } }));
    },
    streamInto(session, itemId, text, baseRevision = 1, kind) {
      const delta = toBinary(
        TranscriptDeltaSchema,
        create(TranscriptDeltaSchema, {
          itemId,
          baseRevision: BigInt(baseRevision),
          kind: kind ? PREVIEW_KINDS[kind] : TranscriptKind.UNSPECIFIED,
          view: { text },
        }),
      );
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
          kind: PREVIEW_KINDS[init.kind ?? "assistant_message"],
          sequence: seq,
          revision: 1n,
          metadata: init.durationMillis ? { durationMillis: BigInt(init.durationMillis) } : undefined,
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
