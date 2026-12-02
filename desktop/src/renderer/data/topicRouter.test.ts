import { describe, expect, it, vi } from "vitest";
import type { TopicUpdate } from "../rpc/hostConnection";
import { createLiveStore } from "./liveStore";
import { deltaEvent, deltaSnapshot, itemEvent, jsonBytes, pendingObject, transcriptSnapshot } from "./testing/dataFixtures";
import { routeTopicUpdate, transcriptDeltaTopic, transcriptTopic } from "./topicRouter";

function setup() {
  const store = createLiveStore();
  const hooks = {
    transcriptSnapshotApplied: vi.fn(),
    interactionsResynced: vi.fn(),
    vendorSessionsChanged: vi.fn(),
    workspacesChanged: vi.fn(),
    vaultChanged: vi.fn(),
    secretsChanged: vi.fn(),
    decodeFailed: vi.fn(),
  };
  return { store, hooks, route: (update: TopicUpdate) => routeTopicUpdate(update, store, hooks) };
}

const event = (topic: string, sequence: number, type: string, payload: Uint8Array): TopicUpdate => ({
  kind: "event",
  topic,
  sequence: BigInt(sequence),
  type,
  payload,
});
const snapshot = (topic: string, sequence: number, state: Uint8Array): TopicUpdate => ({
  kind: "snapshot",
  topic,
  sequence: BigInt(sequence),
  incarnationId: "inc-A",
  state,
});

describe("routeTopicUpdate", () => {
  it("applies a transcript snapshot and asks for the newest page", () => {
    const { store, hooks, route } = setup();
    route(snapshot(transcriptTopic("s1"), 7, transcriptSnapshot(7, [{ sequence: 7 }], "running")));
    expect(store.getState().transcripts.s1).toMatchObject({ sessionState: "running", lastSequence: 7 });
    expect(hooks.transcriptSnapshotApplied).toHaveBeenCalledWith("s1");
  });

  it("keeps a session's topics apart", () => {
    const { store, route } = setup();
    route(snapshot(transcriptTopic("s1"), 1, transcriptSnapshot(1)));
    route(snapshot(transcriptTopic("s2"), 1, transcriptSnapshot(1)));
    route(event(transcriptTopic("s2"), 2, "transcript.item", itemEvent({ sequence: 2 })));
    expect(store.getState().transcripts.s1?.items).toHaveLength(0);
    expect(store.getState().transcripts.s2?.items).toHaveLength(1);
  });

  it("applies the delta topic's snapshot and events as streaming views", () => {
    const { store, route } = setup();
    route(snapshot(transcriptTopic("s1"), 3, transcriptSnapshot(3, [{ sequence: 3 }])));
    route(snapshot(transcriptDeltaTopic("s1"), 1, deltaSnapshot([{ itemId: "item-3", baseRevision: 1, text: "so far" }])));
    expect(store.getState().transcripts.s1?.items[0]?.streaming?.text).toBe("so far");
    route(event(transcriptDeltaTopic("s1"), 2, "transcript.delta", deltaEvent("item-3", 1, "so far, more")));
    expect(store.getState().transcripts.s1?.items[0]?.streaming?.text).toBe("so far, more");
  });

  it("reads the interaction topic's JSON, with an empty snapshot and a null one", () => {
    const { store, route } = setup();
    route(snapshot("interaction", 1, jsonBytes([pendingObject("a", { options: [{ id: "o", label: "Yes" }] })])));
    expect(store.getState().interactions.items[0]).toMatchObject({ requestId: "a", options: [{ id: "o", label: "Yes", description: "" }] });
    route(snapshot("interaction", 2, jsonBytes(null)));
    expect(store.getState().interactions.items).toEqual([]);
    route(snapshot("interaction", 3, new Uint8Array()));
    expect(store.getState().interactions.hasSnapshot).toBe(true);
  });

  it("drops the state of a topic that must resync", () => {
    const { store, hooks, route } = setup();
    route(snapshot("interaction", 1, jsonBytes([pendingObject("a")])));
    route({ kind: "resync", topic: "interaction" });
    expect(store.getState().interactions.items).toEqual([]);
    expect(hooks.interactionsResynced).toHaveBeenCalled();

    route(snapshot(transcriptTopic("s1"), 1, transcriptSnapshot(1, [{ sequence: 1 }])));
    route({ kind: "resync", topic: transcriptTopic("s1") });
    expect(store.getState().transcripts.s1?.items).toEqual([]);
  });

  it("skips an update it cannot decode and reports it", () => {
    const { store, hooks, route } = setup();
    route(event("interaction", 1, "requested", new TextEncoder().encode("{not json")));
    route(event(transcriptTopic("s1"), 1, "transcript.item", new Uint8Array([0xff, 0xff, 0xff])));
    expect(hooks.decodeFailed).toHaveBeenCalledTimes(2);
    expect(store.getState().interactions.items).toEqual([]);
  });

  it("tells the owner the vault and secrets topics spoke without decoding their payloads", () => {
    const { hooks, route } = setup();
    route(snapshot("vault", 1, new TextEncoder().encode('{"state":"locked"}')));
    route(event("vault", 2, "vault.changed", new Uint8Array([0xff])));
    route(event("secrets", 3, "secret.put", new Uint8Array([0xff])));
    route({ kind: "resync", topic: "secrets" });
    expect(hooks.vaultChanged).toHaveBeenCalledTimes(2);
    expect(hooks.secretsChanged).toHaveBeenCalledTimes(2);
    expect(hooks.decodeFailed).not.toHaveBeenCalled();
  });

  it("ignores topics and event types it does not read", () => {
    const { store, hooks, route } = setup();
    route(snapshot("host", 1, new Uint8Array([1])));
    route(event("interaction", 1, "something.else", new Uint8Array()));
    expect(hooks.decodeFailed).not.toHaveBeenCalled();
    expect(store.getState().interactions.items).toEqual([]);
  });
});
