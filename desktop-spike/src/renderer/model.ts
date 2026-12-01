// Transcript view model shared by both variants: it lives on the renderer
// main thread in A and inside the Web Worker in B.
import { fromBinary } from "@bufbuild/protobuf";
import { TranscriptDeltaSchema, TranscriptItemEventSchema, TranscriptSnapshotSchema, type TranscriptDurableItem } from "../gen/fugue/transcript/v1/transcript_pb";

export interface Row {
  id: string;
  kind: number;
  seq: number;
  text: string;
}

const now = () => performance.timeOrigin + performance.now();
export const stampOf = (title: string) => (title.startsWith("ts:") ? Number(title.slice(3)) : NaN);

export class TranscriptModel {
  items: TranscriptDurableItem[] = [];
  private index = new Map<string, number>();
  snapshotBytes = 0;
  lastSeq = 0n;
  incarnation = "";
  /** host send stamps applied since the last take (for host->paint). */
  stamps: number[] = [];
  /** host -> applied latency in ms (host->recv). */
  recvLat: number[] = [];

  applySnapshot(state: Uint8Array, sequence: bigint, incarnation: string): void {
    this.snapshotBytes = state.length;
    this.items = fromBinary(TranscriptSnapshotSchema, state).items;
    this.index.clear();
    this.items.forEach((it, i) => this.index.set(it.itemId, i));
    this.lastSeq = sequence;
    this.incarnation = incarnation;
  }

  applyEvent(type: string, payload: Uint8Array, sequence: bigint): void {
    this.lastSeq = sequence;
    if (type === "transcript.delta") {
      const d = fromBinary(TranscriptDeltaSchema, payload);
      this.track(d.view?.title ?? "");
      const i = this.index.get(d.itemId);
      if (i !== undefined) this.items[i]!.view = d.view;
      else this.add({ itemId: d.itemId, view: d.view, sequence: 0n, kind: 2 } as TranscriptDurableItem);
    } else if (type === "transcript.item") {
      const e = fromBinary(TranscriptItemEventSchema, payload);
      this.track(e.view?.title ?? "");
      const i = this.index.get(e.itemId);
      if (i !== undefined) Object.assign(this.items[i]!, e);
      else this.add(e as unknown as TranscriptDurableItem);
    }
  }

  private add(it: TranscriptDurableItem): void {
    this.index.set(it.itemId, this.items.length);
    this.items.push(it);
  }

  private track(title: string): void {
    const s = stampOf(title);
    if (Number.isNaN(s)) return;
    this.recvLat.push(now() - s);
    this.stamps.push(s);
  }

  rows(start: number, end: number): Row[] {
    const out: Row[] = [];
    for (let i = Math.max(0, start); i < Math.min(end, this.items.length); i++) {
      const it = this.items[i]!;
      out.push({ id: it.itemId, kind: it.kind, seq: Number(it.sequence), text: (it.view?.text ?? "").slice(0, 240) });
    }
    return out;
  }
}

/** Worker -> main push of a window of rows. */
export interface VmPush {
  t: "vm";
  topic: string;
  count: number;
  start: number;
  rows: Row[];
  stamps: number[];
  snapshotBytes: number;
}
