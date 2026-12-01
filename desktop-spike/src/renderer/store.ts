import type { SubscribeResponse } from "../gen/fugue/host/v1/event_pb";
import type { WorkerLink } from "./link";
import { TranscriptModel, type Row, type VmPush } from "./model";

/** What the virtual list reads, identical for both variants. */
export interface RowStore {
  subscribe(cb: () => void): () => void;
  version(): number;
  count(): number;
  row(i: number): Row | undefined;
  setWindow(start: number, end: number): void;
  takeStamps(): number[];
  snapshotBytes(): number;
  /** Feed one Subscribe response. B ignores payloads: the worker has them. */
  applyResponse(r: SubscribeResponse): void;
  recvLatencies(): Promise<number[]>;
}

abstract class Base {
  protected v = 0;
  private cbs = new Set<() => void>();
  private scheduled = false;
  subscribe = (cb: () => void) => {
    this.cbs.add(cb);
    return () => this.cbs.delete(cb);
  };
  version = () => this.v;
  /** One notification per frame at most. */
  protected notify(): void {
    if (this.scheduled) return;
    this.scheduled = true;
    requestAnimationFrame(() => {
      this.scheduled = false;
      this.v++;
      this.cbs.forEach((c) => c());
    });
  }
}

/** Variant A: decode and keep everything on the renderer main thread. */
export class LocalStore extends Base implements RowStore {
  model = new TranscriptModel();
  private win: [number, number] = [0, 0];
  count = () => this.model.items.length;
  row = (i: number) => this.model.rows(i, i + 1)[0];
  setWindow(s: number, e: number) {
    this.win = [s, e];
  }
  takeStamps = () => this.model.stamps.splice(0);
  snapshotBytes = () => this.model.snapshotBytes;
  recvLatencies = () => Promise.resolve(this.model.recvLat);
  applyResponse(r: SubscribeResponse) {
    const k = r.kind;
    if (k.case === "snapshot") this.model.applySnapshot(k.value.state, k.value.sequence, k.value.incarnationId);
    else if (k.case === "event") this.model.applyEvent(k.value.type, k.value.payload, k.value.sequence);
    else return;
    this.notify();
  }
}

/** Variant B: the worker owns the model and pushes a window of rows. */
export class WorkerStore extends Base implements RowStore {
  private n = 0;
  private start = 0;
  private rows: Row[] = [];
  private stamps: number[] = [];
  private bytes = 0;
  constructor(private link: WorkerLink, readonly topic: string) {
    super();
  }
  onPush(p: VmPush) {
    if (p.topic !== this.topic) return;
    this.n = p.count;
    this.start = p.start;
    this.rows = p.rows;
    this.stamps.push(...p.stamps);
    this.bytes = p.snapshotBytes;
    this.notify();
  }
  count = () => this.n;
  row = (i: number) => this.rows[i - this.start];
  setWindow(s: number, e: number) {
    this.link.setWindow(this.topic, s, e);
  }
  takeStamps = () => this.stamps.splice(0);
  snapshotBytes = () => this.bytes;
  applyResponse() {}
  recvLatencies = () => this.link.recvLat(this.topic);
}
