// Turns the connection manager's topic updates into live-store actions. It
// knows the topic families the data layer reads: `interaction`,
// `transcript:<session>`, `transcript-delta:<session>`, and the change signals
// `vendor-sessions` and `workspaces`. Updates arrive in
// stream order; the models drop anything at or below the sequence they hold.

import { fromBinary } from "@bufbuild/protobuf";
import {
  TranscriptDeltaSchema,
  TranscriptDeltaSnapshotSchema,
  TranscriptItemEventSchema,
  TranscriptSnapshotSchema,
  TranscriptStateEventSchema,
} from "../../gen/fugue/transcript/v1/transcript_pb";
import type { TopicUpdate } from "../rpc/hostConnection";
import {
  accountFromJson,
  loginProgressFromJson,
  type WireJsonAccount,
  type WireJsonLoginProgress,
  type WireJsonLoginSnapshot,
  type WireJsonQuotaSnapshot,
} from "./accountsMappers";
import type { LiveStore } from "./liveStore";
import { deltaFromProto, itemFromProto, pendingFromJson, snapshotFromProto, stateFromProto, type WireJsonPending } from "./mappers";
import { lineFromWire, linesFromSnapshot } from "./teamMappers";
import type { ChannelLineVM } from "./teamTypes";
import { type FileWatchEvent, parseFileChange } from "./workspaceFiles";

export const TOPIC_INTERACTION = "interaction";
export const TOPIC_QUOTA = "quota";
export const TOPIC_LOGIN = "login";
export const TOPIC_VENDOR_SESSIONS = "vendor-sessions";
export const TOPIC_WORKSPACES = "workspaces";
export const TOPIC_VAULT = "vault";
export const TOPIC_SECRETS = "secrets";
export const TOPIC_WORKITEMS = "workitems";
export const TOPIC_SSH = "ssh";
export const TOPIC_TRANSCRIPT = "transcript:";
export const TOPIC_TRANSCRIPT_DELTA = "transcript-delta:";
export const TOPIC_TEAM = "team:";
export const TOPIC_WORKSPACE_FILES = "workspace_files";
/** `ui:<workspace_id>`: what an agent asks this window to open or fill (agent-ui §6). It keeps no buffer, so a window only sees what arrives while it listens. */
export const TOPIC_UI = "ui:";
const EVENT_UI_REQUEST = "ui.request";
export const uiTopic = (workspaceId: string): string => `${TOPIC_UI}${workspaceId}`;

/** Not journaled: the live activity of one running turn (host `vendor_session.activity`). */
export const EVENT_VENDOR_SESSION_ACTIVITY = "vendor_session.activity";
const EVENT_REQUESTED = "requested";
const EVENT_RESOLVED = "resolved";
const EVENT_QUOTA_ACCOUNT_CHANGED = "quota.account_changed";
const EVENT_LOGIN_PROGRESS = "login.progress";
const EVENT_TRANSCRIPT_ITEM = "transcript.item";
const EVENT_TRANSCRIPT_STATE = "transcript.state";
const EVENT_TRANSCRIPT_DELTA = "transcript.delta";
const EVENT_CHANNEL_APPENDED = "channel.appended";
const EVENT_USAGE_UPDATED = "usage.updated";

export const transcriptTopic = (session: string): string => `${TOPIC_TRANSCRIPT}${session}`;
export const teamTopic = (team: string): string => `${TOPIC_TEAM}${team}`;
export const transcriptDeltaTopic = (session: string): string => `${TOPIC_TRANSCRIPT_DELTA}${session}`;

/** One change of a team's channel, as the `team:<id>` topic delivered it. */
export type TeamChannelChange =
  | { readonly kind: "snapshot"; readonly lines: readonly ChannelLineVM[] }
  | { readonly kind: "appended"; readonly line: ChannelLineVM }
  /** A task of the team reported usage (FUG-29); the host throttles this signal, and the counters come from the team read model. */
  | { readonly kind: "usage" }
  /** The stream restarts and answers with a fresh snapshot. */
  | { readonly kind: "resync" };

/** What the router tells its owner after it applied an update. */
export interface RouterHooks {
  /** A transcript snapshot replaced the session's state: its newest page must be read again. */
  transcriptSnapshotApplied(session: string): void;
  /** The `interaction` state was replaced or dropped: the unary read should run again. */
  interactionsResynced(): void;
  /** The `quota` or `login` topic asked to resync: accounts should be read again. */
  accountsResynced?(): void;
  /** The `vendor-sessions` topic spoke (snapshot, created, state changed or resync): the session list is stale. */
  vendorSessionsChanged(): void;
  /** One session's live activity changed: patch it in the cached list; never read the list again. */
  vendorSessionActivity(
    sessionId: string,
    activity: string,
    thinkingTokens: number,
    subagentParentItemId?: string,
    subagentEvents?: number,
    backgroundAgents?: number,
  ): void;
  /** The `workspaces` topic spoke: the workspace list and the workspaces read so far are stale. */
  workspacesChanged(): void;
  /** The `vault` topic spoke (snapshot or change): the vault status is stale. */
  vaultChanged(): void;
  /** The `secrets` topic spoke: the secret metadata list is stale. */
  secretsChanged(): void;
  /** The `ssh` topic spoke: every SSH read is stale; events carry ids and kinds only. */
  sshChanged(): void;
  /** The `workitems` topic spoke: every work item read is stale; events carry metadata only. */
  workitemsChanged(): void;
  /** The `team:<id>` topic spoke: the channel lines changed, and the team read model is stale. */
  teamChannel(team: string, change: TeamChannelChange): void;
  /** The `workspace_files` topic spoke: a file an editor has open changed on disk, or events were lost. */
  workspaceFileEvent(event: FileWatchEvent): void;
  /** A `ui:<workspace_id>` request arrived: the receiver filters it, and the payload is untrusted. */
  agentUiRequest?(workspaceId: string, payload: Uint8Array): void;
  /** An update could not be decoded; it was skipped. */
  decodeFailed(topic: string, error: unknown): void;
}

const text = new TextDecoder();
const parseJson = <T>(bytes: Uint8Array): T => JSON.parse(text.decode(bytes)) as T;

export function routeTopicUpdate(update: TopicUpdate, store: LiveStore, hooks: RouterHooks): void {
  try {
    if (update.topic === TOPIC_INTERACTION) routeInteraction(update, store, hooks);
    else if (update.topic === TOPIC_QUOTA) routeQuota(update, store, hooks);
    else if (update.topic === TOPIC_LOGIN) routeLogin(update, store, hooks);
    // These two topics only say "read again": the unary reads carry the full records, so no payload is decoded.
    else if (update.topic === TOPIC_VENDOR_SESSIONS) routeVendorSessions(update, hooks);
    else if (update.topic === TOPIC_WORKSPACES) hooks.workspacesChanged();
    // The vault and secrets payloads are never decoded: the unary reads carry the safe views.
    else if (update.topic === TOPIC_VAULT) hooks.vaultChanged();
    else if (update.topic === TOPIC_SECRETS) hooks.secretsChanged();
    // The ssh payload is ids and kinds only: the unary reads carry the configurations.
    else if (update.topic === TOPIC_SSH) hooks.sshChanged();
    // The workitems payload is metadata only (task-hub §9): the reads carry the content.
    else if (update.topic === TOPIC_WORKITEMS) hooks.workitemsChanged();
    else if (update.topic === TOPIC_WORKSPACE_FILES) routeWorkspaceFiles(update, hooks);
    else if (update.topic.startsWith(TOPIC_UI)) routeUi(update, hooks, update.topic.slice(TOPIC_UI.length));
    else if (update.topic.startsWith(TOPIC_TEAM)) routeTeam(update, hooks, update.topic.slice(TOPIC_TEAM.length));
    else if (update.topic.startsWith(TOPIC_TRANSCRIPT_DELTA)) routeDelta(update, store, update.topic.slice(TOPIC_TRANSCRIPT_DELTA.length));
    else if (update.topic.startsWith(TOPIC_TRANSCRIPT)) routeTranscript(update, store, hooks, update.topic.slice(TOPIC_TRANSCRIPT.length));
  } catch (error) {
    hooks.decodeFailed(update.topic, error);
  }
}

/** The ui topic has no snapshot content and no catch-up: only a live request does anything. */
function routeUi(update: TopicUpdate, hooks: RouterHooks, workspaceId: string): void {
  if (update.kind === "event" && update.type === EVENT_UI_REQUEST) hooks.agentUiRequest?.(workspaceId, update.payload);
}

/** A change of an open file goes to the editors that hold it; a lost stream makes them check every file they hold. */
function routeWorkspaceFiles(update: TopicUpdate, hooks: RouterHooks): void {
  if (update.kind === "resync") {
    hooks.workspaceFileEvent({ kind: "resync" });
    return;
  }
  if (update.kind !== "event" || update.type !== "file_changed") return;
  const change = parseFileChange(update.payload);
  if (change) hooks.workspaceFileEvent({ kind: "changed", change });
}

/** A live activity event patches one session; every other word of the topic (snapshot, durable event, resync) reads the list again. */
function routeVendorSessions(update: TopicUpdate, hooks: RouterHooks): void {
  if (update.kind !== "event" || update.type !== EVENT_VENDOR_SESSION_ACTIVITY) {
    hooks.vendorSessionsChanged();
    return;
  }
  const live = activityFromJson(update.payload);
  if (!live) return;
  if (live.subagentParentItemId !== "" || live.subagentEvents !== 0 || live.backgroundAgents !== 0) {
    hooks.vendorSessionActivity(live.sessionId, live.activity, live.thinkingTokens, live.subagentParentItemId, live.subagentEvents, live.backgroundAgents);
  } else {
    hooks.vendorSessionActivity(live.sessionId, live.activity, live.thinkingTokens);
  }
}

function activityFromJson(bytes: Uint8Array): {
  sessionId: string;
  activity: string;
  thinkingTokens: number;
  subagentParentItemId: string;
  subagentEvents: number;
  backgroundAgents: number;
} | null {
  try {
    const wire = parseJson<{
      session_id?: unknown;
      activity?: unknown;
      activity_thinking_tokens?: unknown;
      subagent_parent_item_id?: unknown;
      subagent_events?: unknown;
      background_agents?: unknown;
    }>(bytes);
    if (typeof wire.session_id !== "string" || wire.session_id === "") return null;
    const tokens = typeof wire.activity_thinking_tokens === "number" ? wire.activity_thinking_tokens : 0;
    const subagentParentItemId = typeof wire.subagent_parent_item_id === "string" ? wire.subagent_parent_item_id : "";
    const subagentEvents = typeof wire.subagent_events === "number" ? wire.subagent_events : 0;
    return {
      sessionId: wire.session_id,
      activity: typeof wire.activity === "string" ? wire.activity : "",
      thinkingTokens: tokens,
      subagentParentItemId,
      subagentEvents,
      backgroundAgents: typeof wire.background_agents === "number" ? wire.background_agents : 0,
    };
  } catch {
    return null;
  }
}

function routeQuota(update: TopicUpdate, store: LiveStore, hooks: RouterHooks): void {
  const live = store.getState();
  switch (update.kind) {
    case "snapshot": {
      const snap = update.state.byteLength === 0 ? null : parseJson<WireJsonQuotaSnapshot | null>(update.state);
      const accounts = (snap?.accounts ?? []).map(accountFromJson);
      live.accountsSnapshot(update.incarnationId, accounts);
      return;
    }
    case "event":
      if (update.type === EVENT_QUOTA_ACCOUNT_CHANGED) {
        live.accountsQuotaChanged(accountFromJson(parseJson<WireJsonAccount>(update.payload)));
      }
      return;
    case "resync":
      live.accountsDropped();
      hooks.accountsResynced?.();
      return;
  }
}

function routeLogin(update: TopicUpdate, store: LiveStore, hooks: RouterHooks): void {
  const live = store.getState();
  switch (update.kind) {
    case "snapshot": {
      const snap = update.state.byteLength === 0 ? null : parseJson<WireJsonLoginSnapshot | null>(update.state);
      const logins = (snap?.logins ?? []).map(loginProgressFromJson);
      live.accountsLoginSnapshot(update.incarnationId, logins);
      return;
    }
    case "event":
      if (update.type === EVENT_LOGIN_PROGRESS) {
        live.accountsLoginProgress(loginProgressFromJson(parseJson<WireJsonLoginProgress>(update.payload)));
      }
      return;
    case "resync":
      hooks.accountsResynced?.();
      return;
  }
}

function routeInteraction(update: TopicUpdate, store: LiveStore, hooks: RouterHooks): void {
  const live = store.getState();
  switch (update.kind) {
    case "snapshot": {
      const requests = update.state.byteLength === 0 ? [] : (parseJson<WireJsonPending[] | null>(update.state) ?? []);
      live.interactionSnapshot(update.incarnationId, Number(update.sequence), requests.map(pendingFromJson));
      return;
    }
    case "event":
      if (update.type === EVENT_REQUESTED) {
        live.interactionRequested(Number(update.sequence), pendingFromJson(parseJson<WireJsonPending>(update.payload)));
      } else if (update.type === EVENT_RESOLVED) {
        live.interactionResolved(Number(update.sequence), parseJson<{ request_id?: string }>(update.payload).request_id ?? "");
      }
      return;
    case "resync":
      live.interactionDropped();
      hooks.interactionsResynced();
      return;
  }
}

function routeTranscript(update: TopicUpdate, store: LiveStore, hooks: RouterHooks, session: string): void {
  const live = store.getState();
  switch (update.kind) {
    case "snapshot":
      live.transcriptSnapshot(session, snapshotFromProto(fromBinary(TranscriptSnapshotSchema, update.state)));
      hooks.transcriptSnapshotApplied(session);
      return;
    case "event":
      if (update.type === EVENT_TRANSCRIPT_ITEM) {
        const wire = fromBinary(TranscriptItemEventSchema, update.payload);
        live.transcriptItem(session, Number(update.sequence), itemFromProto(wire));
      } else if (update.type === EVENT_TRANSCRIPT_STATE) {
        live.transcriptState(session, Number(update.sequence), stateFromProto(fromBinary(TranscriptStateEventSchema, update.payload)));
      }
      return;
    case "resync":
      // The stream restarts and answers with a fresh snapshot.
      live.transcriptDropped(session);
      return;
  }
}

function routeDelta(update: TopicUpdate, store: LiveStore, session: string): void {
  const live = store.getState();
  switch (update.kind) {
    case "snapshot":
      // A snapshot's deltas carry no sequence of their own.
      for (const delta of fromBinary(TranscriptDeltaSnapshotSchema, update.state).items) live.transcriptDelta(session, 0, deltaFromProto(delta));
      return;
    case "event":
      if (update.type === EVENT_TRANSCRIPT_DELTA)
        live.transcriptDelta(session, Number(update.sequence), deltaFromProto(fromBinary(TranscriptDeltaSchema, update.payload)));
      return;
    case "resync":
      return;
  }
}

function routeTeam(update: TopicUpdate, hooks: RouterHooks, team: string): void {
  switch (update.kind) {
    case "snapshot":
      hooks.teamChannel(team, { kind: "snapshot", lines: update.state.byteLength === 0 ? [] : linesFromSnapshot(parseJson<unknown>(update.state)) });
      return;
    case "event": {
      if (update.type === EVENT_USAGE_UPDATED) {
        hooks.teamChannel(team, { kind: "usage" });
        return;
      }
      if (update.type !== EVENT_CHANNEL_APPENDED) return;
      const line = lineFromWire(parseJson<unknown>(update.payload));
      if (line) hooks.teamChannel(team, { kind: "appended", line });
      return;
    }
    case "resync":
      hooks.teamChannel(team, { kind: "resync" });
      return;
  }
}
