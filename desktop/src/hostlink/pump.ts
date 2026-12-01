// StreamPump: the byte-credit and coalescing policy for one relayed stream.
// It knows nothing about HTTP/2 or ports, so the policy is testable alone.
//
// Credit: the renderer side grants credit in bytes. The pump sends data only
// while it holds credit and pauses its source when credit runs out, so the
// HTTP/2 flow-control window, not a queue in this process, holds the host back.
//
// Flush: a frame that arrives after a quiet period goes out at once (leading
// edge); frames that follow are coalesced for at most `flushIntervalMs` or
// until `flushBytes` have gathered. Trailing-edge coalescing (always wait the
// full interval) failed the host-to-paint latency gate in the transport spike.

/** The stream the pump reads from. */
export interface PumpSource {
  pause(): void;
  resume(): void;
  /** Bytes the source holds that the pump has not been given yet. */
  buffered(): number;
}

export interface PumpClock {
  now(): number;
  setTimeout(fn: () => void, ms: number): unknown;
  clearTimeout(handle: unknown): void;
}

export interface PumpOptions {
  source: PumpSource;
  /** Delivers one coalesced block to the renderer side. */
  emit(block: Uint8Array): void;
  clock: PumpClock;
  initialCredit: number;
  flushIntervalMs: number;
  flushBytes: number;
  /** True while the hostlink as a whole holds too much; the pump then pauses its source. */
  overBudget(): boolean;
  /** Called after bytes left the pump, so the owner can resume paused peers. */
  onRelief(): void;
  /** Called once after finish() when every byte has been emitted. */
  onDrained(): void;
}

export class StreamPump {
  private pending: Uint8Array[] = [];
  private pendingBytes = 0;
  private credit: number;
  private timer: unknown = null;
  private lastFlush = Number.NEGATIVE_INFINITY;
  private paused = false;
  private finished = false;
  private drained = false;
  private stopped = false;

  constructor(private readonly o: PumpOptions) {
    this.credit = o.initialCredit;
  }

  /** Bytes taken in and not yet emitted. */
  get held(): number {
    return this.pendingBytes;
  }

  push(chunk: Uint8Array): void {
    if (this.stopped || this.finished) return;
    this.pending.push(chunk);
    this.pendingBytes += chunk.length;
    if (this.credit > 0) {
      const sinceFlush = this.o.clock.now() - this.lastFlush;
      if (this.pendingBytes >= this.o.flushBytes || (this.timer === null && sinceFlush >= this.o.flushIntervalMs)) {
        this.flush();
      } else if (this.timer === null) {
        this.timer = this.o.clock.setTimeout(() => this.flush(), this.o.flushIntervalMs - sinceFlush);
      }
    }
    this.pauseIfNeeded();
  }

  grant(bytes: number): void {
    if (this.stopped) return;
    this.credit += bytes;
    this.flush();
    this.maybeResume();
  }

  /** The source ended: send what credit allows, then report drained. */
  finish(): void {
    if (this.stopped || this.finished) return;
    this.finished = true;
    this.flush();
    this.checkDrained();
  }

  /** Drops everything held and stops the pump. */
  stop(): void {
    if (this.stopped) return;
    this.stopped = true;
    this.clearTimer();
    this.pending = [];
    this.pendingBytes = 0;
  }

  /** Resumes the source when credit, held bytes and the shared budget allow it. */
  maybeResume(): void {
    if (this.stopped || !this.paused || this.credit <= 0 || this.pendingBytes > 0 || this.o.overBudget()) return;
    this.paused = false;
    this.o.source.resume();
  }

  private flush(): void {
    this.clearTimer();
    if (this.stopped || this.pendingBytes === 0 || this.credit <= 0) return;
    const block = this.pending.length === 1 ? (this.pending[0] as Uint8Array) : concat(this.pending, this.pendingBytes);
    this.pending = [];
    this.credit -= block.length;
    this.pendingBytes = 0;
    this.lastFlush = this.o.clock.now();
    this.o.emit(block);
    this.pauseIfNeeded();
    this.checkDrained();
    this.o.onRelief();
  }

  private pauseIfNeeded(): void {
    if (this.stopped || this.paused || this.finished) return;
    if (this.credit <= 0 || this.o.overBudget()) {
      this.paused = true;
      this.o.source.pause();
    }
  }

  private checkDrained(): void {
    if (this.finished && !this.drained && this.pendingBytes === 0) {
      this.drained = true;
      this.o.onDrained();
    }
  }

  private clearTimer(): void {
    if (this.timer !== null) {
      this.o.clock.clearTimeout(this.timer);
      this.timer = null;
    }
  }
}

function concat(parts: readonly Uint8Array[], total: number): Uint8Array {
  const out = new Uint8Array(total);
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}
