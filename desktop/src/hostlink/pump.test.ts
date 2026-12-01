import { describe, expect, it } from "vitest";
import { type PumpClock, StreamPump } from "./pump";

class FakeClock implements PumpClock {
  t = 1000;
  private timers: { at: number; fn: () => void; id: number }[] = [];
  private next = 1;
  now() {
    return this.t;
  }
  setTimeout(fn: () => void, ms: number) {
    const id = this.next++;
    this.timers.push({ at: this.t + ms, fn, id });
    return id;
  }
  clearTimeout(handle: unknown) {
    this.timers = this.timers.filter((x) => x.id !== handle);
  }
  advance(ms: number) {
    const end = this.t + ms;
    for (;;) {
      const due = this.timers.filter((x) => x.at <= end).sort((a, b) => a.at - b.at)[0];
      if (!due) break;
      this.timers = this.timers.filter((x) => x !== due);
      this.t = due.at;
      due.fn();
    }
    this.t = end;
  }
  get timersLeft() {
    return this.timers.length;
  }
}

function setup(over: { credit?: number; flushBytes?: number; budget?: () => boolean } = {}) {
  const clock = new FakeClock();
  const emitted: { at: number; bytes: number }[] = [];
  const log = { pauses: 0, resumes: 0, drained: 0, relief: 0 };
  const pump = new StreamPump({
    source: { pause: () => log.pauses++, resume: () => log.resumes++, buffered: () => 0 },
    emit: (b) => emitted.push({ at: clock.now(), bytes: b.length }),
    clock,
    initialCredit: over.credit ?? 1_000_000,
    flushIntervalMs: 16,
    flushBytes: over.flushBytes ?? 64 * 1024,
    overBudget: over.budget ?? (() => false),
    onRelief: () => log.relief++,
    onDrained: () => log.drained++,
  });
  return { clock, emitted, log, pump };
}

const chunk = (n: number) => new Uint8Array(n);

describe("leading-edge flush", () => {
  it("sends the first frame after a quiet period at once, without waiting 16 ms", () => {
    const { pump, emitted, clock } = setup();
    pump.push(chunk(100));
    expect(emitted).toEqual([{ at: 1000, bytes: 100 }]);
    clock.advance(500);
    pump.push(chunk(50));
    expect(emitted.at(-1)).toEqual({ at: 1500, bytes: 50 });
  });

  it("coalesces the frames that follow until 16 ms after the last flush", () => {
    const { pump, emitted, clock } = setup();
    pump.push(chunk(10));
    clock.advance(4);
    pump.push(chunk(20));
    clock.advance(4);
    pump.push(chunk(30));
    expect(emitted).toHaveLength(1);
    clock.advance(8);
    expect(emitted).toEqual([
      { at: 1000, bytes: 10 },
      { at: 1016, bytes: 50 },
    ]);
  });

  it("flushes early once 64 KiB have gathered", () => {
    const { pump, emitted, clock } = setup({ flushBytes: 64 * 1024 });
    pump.push(chunk(1));
    clock.advance(1);
    pump.push(chunk(40 * 1024));
    expect(emitted).toHaveLength(1);
    pump.push(chunk(30 * 1024));
    expect(emitted).toHaveLength(2);
    expect(emitted[1]?.bytes).toBe(70 * 1024);
    expect(clock.timersLeft).toBe(0);
  });
});

describe("credit", () => {
  it("pauses the source when credit runs out and holds the rest", () => {
    const { pump, emitted, log } = setup({ credit: 100 });
    pump.push(chunk(100));
    expect(log.pauses).toBe(1);
    pump.push(chunk(60));
    expect(emitted.map((e) => e.bytes)).toEqual([100]);
    expect(pump.held).toBe(60);
  });

  it("sends the held bytes and resumes the source when credit comes back", () => {
    const { pump, emitted, log } = setup({ credit: 100 });
    pump.push(chunk(100));
    pump.push(chunk(60));
    pump.grant(200);
    expect(emitted.map((e) => e.bytes)).toEqual([100, 60]);
    expect(pump.held).toBe(0);
    expect(log.resumes).toBe(1);
  });

  it("keeps the source paused while the shared budget is over", () => {
    let over = true;
    const { pump, log } = setup({ credit: 100, budget: () => over });
    pump.push(chunk(100));
    expect(log.pauses).toBe(1);
    pump.grant(100);
    expect(log.resumes).toBe(0);
    over = false;
    pump.maybeResume();
    expect(log.resumes).toBe(1);
  });

  it("holds bytes that arrive before any credit and releases them in order", () => {
    const { pump, emitted } = setup({ credit: 0 });
    pump.push(chunk(5));
    pump.push(chunk(7));
    expect(emitted).toHaveLength(0);
    pump.grant(1000);
    expect(emitted.map((e) => e.bytes)).toEqual([12]);
  });
});

describe("finish", () => {
  it("reports drained after the last byte is out", () => {
    const { pump, log } = setup({ credit: 10 });
    pump.push(chunk(10));
    pump.push(chunk(5));
    pump.finish();
    expect(log.drained).toBe(0);
    pump.grant(5);
    expect(log.drained).toBe(1);
  });

  it("reports drained at once when nothing is held", () => {
    const { pump, log } = setup();
    pump.finish();
    expect(log.drained).toBe(1);
  });

  it("drops everything after stop", () => {
    const { pump, emitted, clock } = setup();
    pump.push(chunk(1));
    clock.advance(1);
    pump.push(chunk(5));
    pump.stop();
    clock.advance(100);
    pump.push(chunk(9));
    pump.grant(10);
    expect(emitted).toHaveLength(1);
    expect(pump.held).toBe(0);
  });
});
