// The transcript data layer against the fake host over the real transport:
// keyset paging, the merge of paged and live items, and the resync after a
// reconnect or a new host incarnation.

import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { TranscriptKind, type TranscriptPageRequest, TranscriptPageResponseSchema } from "../../gen/fugue/transcript/v1/transcript_pb";
import { until } from "../../testing/harness";
import { entryFromProto } from "./mappers";
import { queryKeys } from "./queryKeys";
import { deltaEvent, entry, type ItemSpec, itemEvent, stateEvent, transcriptSnapshot } from "./testing/dataFixtures";
import { type DataLayer, eventMessage, snapshotMessage, startDataLayer } from "./testing/dataHarness";
import { transcriptDeltaTopic, transcriptTopic } from "./topicRouter";
import { PAGE_LIMIT } from "./transcriptLoader";

/** A host whose transcript holds `specs`; it pages the way the real one does (newest first within a page). */
function transcriptHost(specs: () => readonly ItemSpec[]) {
  const requests: TranscriptPageRequest[] = [];
  const gate: { current: Promise<void> | null } = { current: null };
  return {
    requests,
    /** Holds the next page responses until `release` is called. */
    hold(): () => void {
      let release: () => void = () => undefined;
      gate.current = new Promise<void>((resolve) => {
        release = () => {
          gate.current = null;
          resolve();
        };
      });
      return release;
    },
    impl: {
      async transcriptPage(request: TranscriptPageRequest) {
        requests.push(request);
        // The host reads its history when the request arrives, then answers when released.
        const history = specs();
        await gate.current;
        const all = history.filter((s) => request.beforeSequence === 0n || BigInt(s.sequence) < request.beforeSequence);
        const window = all.slice(-request.limit);
        return create(TranscriptPageResponseSchema, { entries: window.map(entry).reverse(), hasMore: all.length > window.length });
      },
    },
  };
}

const range = (from: number, to: number): ItemSpec[] => Array.from({ length: to - from + 1 }, (_, i) => ({ sequence: from + i }));

/** Subscribe answers a transcript topic with a snapshot, as a host does for a stream without a usable cursor. */
function snapshotFor(session: string, sequence: number, open: ItemSpec[] = []) {
  return (request: { topic: string }) =>
    request.topic === transcriptTopic(session) ? [snapshotMessage(sequence, "inc-A", transcriptSnapshot(sequence, open))] : [];
}

const stateOf = (layer: DataLayer, session = "s1") => layer.data.store.getState().transcripts[session];
const sequencesOf = (layer: DataLayer, session = "s1") => stateOf(layer, session)?.items.map((i) => i.sequence) ?? [];

describe("transcript paging", () => {
  it("reads the newest page after the snapshot, then older pages by cursor until the host reports no more", async () => {
    const host = transcriptHost(() => range(1, 450));
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", 450);
    layer.data.watchTranscript("s1");

    await until(() => stateOf(layer)?.newestLoaded === true);
    expect(host.requests.map((r) => [r.beforeSequence, r.limit])).toEqual([[0n, PAGE_LIMIT]]);
    expect(sequencesOf(layer)).toEqual(range(251, 450).map((s) => s.sequence));
    expect(stateOf(layer)?.hasMore).toBe(true);

    await layer.data.transcripts.loadOlder("s1");
    expect(host.requests[1]).toMatchObject({ beforeSequence: 251n, limit: PAGE_LIMIT });
    expect(sequencesOf(layer)).toEqual(range(51, 450).map((s) => s.sequence));
    expect(stateOf(layer)?.hasMore).toBe(true);

    await layer.data.transcripts.loadOlder("s1");
    expect(host.requests[2]).toMatchObject({ beforeSequence: 51n });
    expect(sequencesOf(layer)).toEqual(range(1, 450).map((s) => s.sequence));
    expect(stateOf(layer)?.hasMore).toBe(false);

    // History is complete: no request goes out, not even an empty one.
    await layer.data.transcripts.loadOlder("s1");
    expect(host.requests).toHaveLength(3);
  });

  it("does not page on when the newest page is exactly the whole history", async () => {
    const host = transcriptHost(() => range(1, PAGE_LIMIT));
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", PAGE_LIMIT);
    layer.data.watchTranscript("s1");
    await until(() => stateOf(layer)?.newestLoaded === true);
    expect(stateOf(layer)?.hasMore).toBe(false);
    await layer.data.transcripts.loadOlder("s1");
    expect(host.requests).toHaveLength(1);
  });

  it("never runs two older-page loads at once for a session", async () => {
    const host = transcriptHost(() => range(1, 450));
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", 450);
    layer.data.watchTranscript("s1");
    await until(() => stateOf(layer)?.newestLoaded === true);

    const release = host.hold();
    const first = layer.data.transcripts.loadOlder("s1");
    const second = layer.data.transcripts.loadOlder("s1");
    await until(() => host.requests.length === 2);
    expect(stateOf(layer)?.loadingOlder).toBe(true);
    release();
    await Promise.all([first, second]);

    expect(host.requests).toHaveLength(2);
    expect(stateOf(layer)?.loadingOlder).toBe(false);
    expect(sequencesOf(layer)).toEqual(range(51, 450).map((s) => s.sequence));
  });

  it("keeps a live item that arrives while the newest page loads", async () => {
    const host = transcriptHost(() => range(1, 10));
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", 10);
    const release = host.hold();
    layer.data.watchTranscript("s1");
    await until(() => host.requests.length === 1);

    layer.feeds.push(transcriptTopic("s1"), eventMessage(11, "transcript.item", itemEvent({ sequence: 11 })));
    await until(() => sequencesOf(layer).includes(11));
    release();
    await until(() => stateOf(layer)?.newestLoaded === true);

    expect(sequencesOf(layer)).toEqual(range(1, 11).map((s) => s.sequence));
  });

  it("merges one item that exists in a page and on the topic: the higher revision wins, the list stays sorted", async () => {
    const host = transcriptHost(() => [...range(1, 4), { sequence: 5, revision: 2, text: "from page" }]);
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", 5, [{ sequence: 5, revision: 1, text: "from snapshot" }]);
    const release = host.hold();
    layer.data.watchTranscript("s1");
    await until(() => host.requests.length === 1);

    layer.feeds.push(transcriptTopic("s1"), eventMessage(6, "transcript.item", itemEvent({ sequence: 5, revision: 3, text: "from event" })));
    await until(() => stateOf(layer)?.items.find((i) => i.sequence === 5)?.revision === 3);
    release();
    await until(() => stateOf(layer)?.newestLoaded === true);

    const items = stateOf(layer)?.items ?? [];
    expect(items.map((i) => i.sequence)).toEqual([1, 2, 3, 4, 5]);
    expect(items.find((i) => i.sequence === 5)).toMatchObject({ revision: 3, view: { text: "from event" } });
  });

  it("lets a page that carries a newer revision replace the snapshot's item", async () => {
    const host = transcriptHost(() => [{ sequence: 1, revision: 4, text: "page" }]);
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", 1, [{ sequence: 1, revision: 2, text: "snapshot" }]);
    layer.data.watchTranscript("s1");
    await until(() => stateOf(layer)?.newestLoaded === true);
    expect(stateOf(layer)?.items[0]).toMatchObject({ revision: 4, view: { text: "page" } });
  });

  it("reports a failed page and reads it again on request", async () => {
    let failing = true;
    const host = transcriptHost(() => range(1, 3));
    const impl = {
      transcriptPage: (request: TranscriptPageRequest) => {
        if (failing) throw new Error("transcript read failed");
        return host.impl.transcriptPage(request);
      },
    };
    const layer = await startDataLayer({ transcript: impl });
    layer.feeds.initial = snapshotFor("s1", 3);
    layer.data.watchTranscript("s1");
    await until(() => stateOf(layer)?.error?.scope === "newest");
    expect(stateOf(layer)?.newestLoaded).toBe(false);

    failing = false;
    await layer.data.transcripts.loadNewest("s1");
    expect(stateOf(layer)).toMatchObject({ newestLoaded: true, error: null });
    expect(sequencesOf(layer)).toEqual([1, 2, 3]);
  });
});

describe("transcript resync", () => {
  it("replaces the state, not merges it, when the host comes back as a new incarnation", async () => {
    let specs = range(1, 5);
    const host = transcriptHost(() => specs);
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", 5);
    layer.data.watchTranscript("s1");
    await until(() => sequencesOf(layer).length === 5);
    const cursorsBefore = layer.feeds.requests.filter((r) => r.topic === transcriptTopic("s1")).length;

    // A new process with other history; the old items must not survive.
    specs = range(100, 102);
    layer.incarnation = "inc-B";
    layer.feeds.initial = (request) =>
      request.topic === transcriptTopic("s1") ? [snapshotMessage(102, "inc-B", transcriptSnapshot(102, [{ sequence: 102, text: "open" }]))] : [];
    await layer.restartHost({ transcript: host.impl });

    await until(() => sequencesOf(layer).join() === "100,101,102");
    expect(host.requests.at(-1)).toMatchObject({ beforeSequence: 0n });
    expect(stateOf(layer)?.generation).toBeGreaterThan(1);
    // Every topic resubscribed without the old position.
    const resubscribed = layer.feeds.requests.filter((r) => r.topic === transcriptTopic("s1")).slice(cursorsBefore);
    expect(resubscribed.length).toBeGreaterThan(0);
    expect(resubscribed.every((r) => r.cursor === undefined)).toBe(true);
  });

  it("replaces the state when the host answers a reconnect with a snapshot", async () => {
    let specs = range(1, 5);
    const host = transcriptHost(() => specs);
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", 5);
    layer.data.watchTranscript("s1");
    await until(() => sequencesOf(layer).length === 5);

    // Same incarnation, but the host cannot catch the client up from its cursor.
    specs = range(7, 9);
    layer.feeds.initial = (request) => (request.topic === transcriptTopic("s1") ? [snapshotMessage(9, "inc-A", transcriptSnapshot(9))] : []);
    await layer.restartHost({ transcript: host.impl });

    await until(() => sequencesOf(layer).join() === "7,8,9");
  });

  it("resumes from its cursor when the host catches the client up, keeping what it holds", async () => {
    const host = transcriptHost(() => range(1, 5));
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", 5);
    layer.data.watchTranscript("s1");
    await until(() => stateOf(layer)?.newestLoaded === true);
    layer.feeds.push(transcriptTopic("s1"), eventMessage(6, "transcript.item", itemEvent({ sequence: 6 })));
    await until(() => sequencesOf(layer).includes(6));

    layer.feeds.initial = (request) =>
      request.topic === transcriptTopic("s1")
        ? [eventMessage(7, "transcript.item", itemEvent({ sequence: 7 })), eventMessage(6, "transcript.item", itemEvent({ sequence: 6, revision: 9 }))]
        : [];
    await layer.restartHost({ transcript: host.impl });
    await until(() => sequencesOf(layer).includes(7));

    const resumed = layer.feeds.requests.filter((r) => r.topic === transcriptTopic("s1")).at(-1);
    expect(resumed?.cursor?.sequence).toBe(6n);
    // The replayed event 6 is below the applied sequence and is dropped.
    expect(stateOf(layer)?.items.find((i) => i.sequence === 6)?.revision).toBe(1);
    expect(sequencesOf(layer)).toEqual([1, 2, 3, 4, 5, 6, 7]);
    expect(host.requests).toHaveLength(1);
  });

  it("drops the state and reads again after a resync_required end", async () => {
    let specs = range(1, 3);
    const host = transcriptHost(() => specs);
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", 3);
    layer.data.watchTranscript("s1");
    await until(() => sequencesOf(layer).length === 3);

    specs = range(20, 21);
    layer.feeds.initial = (request) => (request.topic === transcriptTopic("s1") ? [snapshotMessage(21, "inc-A", transcriptSnapshot(21))] : []);
    layer.feeds.resync(transcriptTopic("s1"));

    await until(() => sequencesOf(layer).join() === "20,21");
    expect(host.requests).toHaveLength(2);
  });

  it("drops a page read that started before the resync", async () => {
    let specs = range(1, 3);
    const host = transcriptHost(() => specs);
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", 3);
    const release = host.hold();
    layer.data.watchTranscript("s1");
    await until(() => host.requests.length === 1);

    specs = range(50, 51);
    layer.feeds.initial = (request) => (request.topic === transcriptTopic("s1") ? [snapshotMessage(51, "inc-A", transcriptSnapshot(51))] : []);
    layer.feeds.resync(transcriptTopic("s1"));
    await until(() => host.requests.length === 2);
    release();

    await until(() => sequencesOf(layer).join() === "50,51");
    expect(stateOf(layer)?.newestLoaded).toBe(true);
  });

  it("forgets a session's state and subscriptions when its last view lets go", async () => {
    const host = transcriptHost(() => range(1, 3));
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", 3);
    const releaseA = layer.data.watchTranscript("s1");
    const releaseB = layer.data.watchTranscript("s1");
    await until(() => sequencesOf(layer).length === 3);
    expect(layer.feeds.subscribedTo(transcriptTopic("s1"))).toBe(1);

    releaseA();
    expect(sequencesOf(layer)).toHaveLength(3);
    releaseB();
    expect(sequencesOf(layer)).toEqual([]);
    expect("s1" in layer.data.store.getState().transcripts).toBe(false);
  });

  it("discards a page that was in flight when the session was released and watched again", async () => {
    let specs = range(1, 3);
    const host = transcriptHost(() => specs);
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", 3);
    const release = host.hold();
    const unwatch = layer.data.watchTranscript("s1");
    await until(() => host.requests.length === 1);

    unwatch();
    expect("s1" in layer.data.store.getState().transcripts).toBe(false);

    specs = range(50, 51);
    layer.feeds.initial = snapshotFor("s1", 51);
    layer.data.watchTranscript("s1");
    await until(() => host.requests.length === 2);
    release();

    await until(() => stateOf(layer)?.newestLoaded === true);
    // The first read (items 1-3) belonged to the old watch.
    expect(sequencesOf(layer)).toEqual([50, 51]);
  });

  it("does not bring a released session back when its page read finishes", async () => {
    const host = transcriptHost(() => range(1, 3));
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", 3);
    const release = host.hold();
    const unwatch = layer.data.watchTranscript("s1");
    await until(() => host.requests.length === 1);
    unwatch();
    release();
    await until(() => host.requests.length === 1 && !stateOf(layer));
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect("s1" in layer.data.store.getState().transcripts).toBe(false);
  });
});

describe("transcript item detail", () => {
  it("reads the full item once per (session, item, revision)", async () => {
    let reads = 0;
    const host = transcriptHost(() => range(1, 1));
    const layer = await startDataLayer({
      transcript: {
        ...host.impl,
        transcriptItem: () => {
          reads++;
          return {
            item: {
              entry: entry({ sequence: 1, revision: 2, text: "short" }),
              contentJson: new TextEncoder().encode(JSON.stringify({ Text: "the full text" })),
            },
          };
        },
      },
    });
    const item = entryFromProto(entry({ sequence: 1, revision: 2 }));
    const query = layer.data.transcripts.detailQuery("s1", item);
    const first = await layer.data.queryClient.fetchQuery(query);
    const again = await layer.data.queryClient.fetchQuery(layer.data.transcripts.detailQuery("s1", item));
    expect(first.view.text).toBe("the full text");
    expect(again).toBe(first);
    expect(reads).toBe(1);

    await layer.data.queryClient.fetchQuery(layer.data.transcripts.detailQuery("s1", { ...item, revision: 3 }));
    expect(reads).toBe(2);
    expect(layer.data.queryClient.getQueryData(queryKeys.transcriptDetail("s1", item.id, 2))).toBe(first);
  });
});

describe("provisional delta streaming", () => {
  it("streams a reasoning delta as a provisional reasoning item and replaces it on record (FUG-177)", async () => {
    const host = transcriptHost(() => range(1, 2));
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", 2);
    layer.data.watchTranscript("s1");
    await until(() => stateOf(layer)?.newestLoaded === true);

    layer.feeds.push(transcriptDeltaTopic("s1"), eventMessage(1, "transcript.delta", deltaEvent("m-1-thinking-1", 0, "weighing", TranscriptKind.REASONING)));
    await until(() => stateOf(layer)?.items.find((i) => i.id === "m-1-thinking-1")?.streaming?.text === "weighing");
    expect(stateOf(layer)?.items.find((i) => i.id === "m-1-thinking-1")).toMatchObject({ kind: "reasoning", provisional: true });

    layer.feeds.push(
      transcriptTopic("s1"),
      eventMessage(
        3,
        "transcript.item",
        itemEvent({ id: "m-1-thinking-1", sequence: 3, revision: 1, kind: TranscriptKind.REASONING, text: "weighing options" }),
      ),
    );
    await until(() => stateOf(layer)?.items.find((i) => i.id === "m-1-thinking-1")?.provisional === undefined);
    const rows = (stateOf(layer)?.items ?? []).filter((i) => i.id === "m-1-thinking-1");
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ kind: "reasoning", view: { text: "weighing options" } });
    expect(rows[0]?.streaming).toBeUndefined();
  });

  it("streams deltas before the item is recorded, replaces the provisional item on record, and cleans up on resync/turn end", async () => {
    const host = transcriptHost(() => range(1, 2));
    const layer = await startDataLayer({ transcript: host.impl });
    layer.feeds.initial = snapshotFor("s1", 2);
    layer.data.watchTranscript("s1");
    await until(() => stateOf(layer)?.newestLoaded === true);

    layer.feeds.push(transcriptDeltaTopic("s1"), eventMessage(1, "transcript.delta", deltaEvent("msg-live", 0, "Hel")));
    layer.feeds.push(transcriptDeltaTopic("s1"), eventMessage(2, "transcript.delta", deltaEvent("msg-live", 0, "Hello world")));
    await until(() => stateOf(layer)?.items.find((i) => i.id === "msg-live")?.streaming?.text === "Hello world");

    const provisional = stateOf(layer)?.items.find((i) => i.id === "msg-live");
    expect(provisional).toMatchObject({ kind: "assistant_message", provisional: true, streaming: { text: "Hello world" } });

    // Record the item on the durable topic: replaces the provisional item with one durable entry.
    layer.feeds.push(transcriptTopic("s1"), eventMessage(3, "transcript.item", itemEvent({ id: "msg-live", sequence: 3, revision: 1, text: "Hello world!" })));
    await until(() => stateOf(layer)?.items.find((i) => i.id === "msg-live")?.provisional === undefined);
    const items = stateOf(layer)?.items ?? [];
    expect(items.filter((i) => i.id === "msg-live")).toHaveLength(1);
    const replaced = items.find((i) => i.id === "msg-live");
    expect(replaced).toMatchObject({ view: { text: "Hello world!" } });
    expect(replaced?.streaming).toBeUndefined();
    expect(replaced?.provisional).toBeUndefined();

    // A second provisional item is cleaned up when the turn ends without storing it.
    layer.feeds.push(transcriptDeltaTopic("s1"), eventMessage(3, "transcript.delta", deltaEvent("msg-aborted", 0, "temp")));
    await until(() => stateOf(layer)?.items.some((i) => i.id === "msg-aborted") === true);
    layer.feeds.push(transcriptTopic("s1"), eventMessage(4, "transcript.state", stateEvent("proved")));
    await until(() => !stateOf(layer)?.items.some((i) => i.id === "msg-aborted"));
  });
});
