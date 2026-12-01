import { expect, test } from "bun:test";
import { EnvelopeReader, frame } from "./envelope";

test("reassembles envelopes split at every possible boundary", () => {
  const msgs = [new Uint8Array(0), new Uint8Array([1, 2, 3]), new Uint8Array(300).fill(7), new Uint8Array(70000).fill(9)];
  const wire = new Uint8Array(msgs.reduce((n, m) => n + 5 + m.length, 0));
  let o = 0;
  for (const m of msgs) {
    wire.set(frame(0, m), o);
    o += 5 + m.length;
  }
  for (const step of [1, 2, 4, 5, 6, 97, 4096, 70005, wire.length]) {
    const r = new EnvelopeReader();
    const got: Uint8Array[] = [];
    for (let p = 0; p < wire.length; p += step) for (const e of r.push(wire.subarray(p, p + step))) got.push(e.data);
    expect(got.map((g) => g.length)).toEqual(msgs.map((m) => m.length));
    expect(got[3]![69999]).toBe(9);
    expect(r.pending).toBe(0);
  }
});

test("rejects an oversized length prefix", () => {
  const r = new EnvelopeReader();
  expect(() => r.push(new Uint8Array([0, 0xff, 0xff, 0xff, 0xff]))).toThrow();
});
