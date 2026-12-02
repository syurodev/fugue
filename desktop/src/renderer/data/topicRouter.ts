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
import type { LiveStore } from "./liveStore";
import { deltaFromProto, itemFromProto, pendingFromJson, snapshotFromProto, stateFromProto, type WireJsonPending } from "./mappers";

export const TOPIC_INTERACTION = "interaction";
export const TOPIC_VENDOR_SESSIONS = "vendor-sessions";
export const TOPIC_WORKSPACES = "workspaces";
export const TOPIC_VAULT = "vault";
export const TOPIC_SECRETS = "secrets";
export const TOPIC_TRANSCRIPT = "transcript:";
export const TOPIC_TRANSCRIPT_DELTA = "transcript-delta:";

const EVENT_REQUESTED = "requested";
const EVENT_RESOLVED = "resolved";
const EVENT_TRANSCRIPT_ITEM = "transcript.item";
const EVENT_TRANSCRIPT_STATE = "transcript.state";
const EVENT_TRANSCRIPT_DELTA = "transcript.delta";

export const transcriptTopic = (session: string): string => `${TOPIC_TRANSCRIPT}${session}`;
export const transcriptDeltaTopic = (session: string): string => `${TOPIC_TRANSCRIPT_DELTA}${session}`;

/** What the router tells its owner after it applied an update. */
export interface RouterHooks {
  /** A transcript snapshot replaced the session's state: its newest page must be read again. */
  transcriptSnapshotApplied(session: string): void;
  /** The `interaction` state was replaced or dropped: the unary read should run again. */
  interactionsResynced(): void;
  /** The `vendor-sessions` topic spoke (snapshot, created, state changed or resync): the session list is stale. */
  vendorSessionsChanged(): void;
  /** The `workspaces` topic spoke: the workspace list and the workspaces read so far are stale. */
  workspacesChanged(): void;
  /** The `vault` topic spoke (snapshot or change): the vault status is stale. */
  vaultChanged(): void;
  /** The `secrets` topic spoke: the secret metadata list is stale. */
  secretsChanged(): void;
  /** An update could not be decoded; it was skipped. */
  decodeFailed(topic: string, error: unknown): void;
}

const text = new TextDecoder();
const parseJson = <T>(bytes: Uint8Array): T => JSON.parse(text.decode(bytes)) as T;

export function routeTopicUpdate(update: TopicUpdate, store: LiveStore, hooks: RouterHooks): void {
  try {
    if (update.topic === TOPIC_INTERACTION) routeInteraction(update, store, hooks);
    // These two topics only say "read again": the unary reads carry the full records, so no payload is decoded.
    else if (update.topic === TOPIC_VENDOR_SESSIONS) hooks.vendorSessionsChanged();
    else if (update.topic === TOPIC_WORKSPACES) hooks.workspacesChanged();
    // The vault and secrets payloads are never decoded: the unary reads carry the safe views.
    else if (update.topic === TOPIC_VAULT) hooks.vaultChanged();
    else if (update.topic === TOPIC_SECRETS) hooks.secretsChanged();
    else if (update.topic.startsWith(TOPIC_TRANSCRIPT_DELTA)) routeDelta(update, store, update.topic.slice(TOPIC_TRANSCRIPT_DELTA.length));
    else if (update.topic.startsWith(TOPIC_TRANSCRIPT)) routeTranscript(update, store, hooks, update.topic.slice(TOPIC_TRANSCRIPT.length));
  } catch (error) {
    hooks.decodeFailed(update.topic, error);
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
