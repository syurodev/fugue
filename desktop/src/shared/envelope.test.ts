import { describe, expect, it } from "vitest";
import { EndStreamScanner, EnvelopeError, EnvelopeReader, FLAG_END_STREAM, frame } from "./envelope";

function wire(payloads: Uint8Array[], flagsOfLast = 0): Uint8Array {
  const parts = payloads.map((p, i) => frame(i === payloads.length - 1 ? flagsOfLast : 0, p));
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

const payloads = [new Uint8Array(0), new Uint8Array([1, 2, 3]), new Uint8Array(300).fill(7), new Uint8Array(70_000).fill(9)];

describe("EnvelopeReader reassembly", () => {
  it.each([1, 2, 4, 5, 6, 97, 4096, 70_005, 1_000_000])("rebuilds every envelope from chunks of %i bytes", (step) => {
    const data = wire(payloads);
    const reader = new EnvelopeReader();
    const got: Uint8Array[] = [];
    for (let at = 0; at < data.length; at += step) for (const e of reader.push(data.subarray(at, at + step))) got.push(e.data);
    expect(got.map((g) => g.length)).toEqual(payloads.map((p) => p.length));
    expect(got[3]?.every((b) => b === 9)).toBe(true);
    expect(reader.pending).toBe(0);
  });

  it("reports the bytes of an envelope that is not complete", () => {
    const reader = new EnvelopeReader();
    reader.push(frame(0, new Uint8Array(10)).subarray(0, 8));
    expect(reader.pending).toBe(8);
    reader.push(new Uint8Array(0));
    expect(reader.pending).toBe(8);
  });

  it("keeps the flags of each envelope", () => {
    const [last] = new EnvelopeReader().push(frame(FLAG_END_STREAM, new TextEncoder().encode("{}")));
    expect(last?.flags).toBe(FLAG_END_STREAM);
  });

  it("rejects a length prefix above the limit", () => {
    expect(() => new EnvelopeReader().push(new Uint8Array([0, 0xff, 0xff, 0xff, 0xff]))).toThrow(EnvelopeError);
  });
});

describe("EndStreamScanner", () => {
  it("sees the end-stream envelope however the bytes are cut", () => {
    const data = wire([new Uint8Array(40), new TextEncoder().encode("{}")], FLAG_END_STREAM);
    for (const step of [1, 3, 5, 7, 100]) {
      const scanner = new EndStreamScanner();
      for (let at = 0; at < data.length; at += step) scanner.push(data.subarray(at, at + step));
      expect(scanner.sawEnd).toBe(true);
    }
  });

  it("does not see an end when the stream stops after ordinary messages", () => {
    const scanner = new EndStreamScanner();
    scanner.push(wire([new Uint8Array(40), new Uint8Array(5)]));
    expect(scanner.sawEnd).toBe(false);
    expect(scanner.midEnvelope).toBe(false);
  });

  it("does not see an end when the end-stream envelope is cut off", () => {
    const scanner = new EndStreamScanner();
    scanner.push(frame(FLAG_END_STREAM, new TextEncoder().encode("{}")).subarray(0, 6));
    expect(scanner.sawEnd).toBe(false);
    expect(scanner.midEnvelope).toBe(true);
  });

  it("sees an empty end-stream envelope", () => {
    const scanner = new EndStreamScanner();
    scanner.push(frame(FLAG_END_STREAM, new Uint8Array(0)));
    expect(scanner.sawEnd).toBe(true);
  });

  it("rejects a length prefix above the limit", () => {
    expect(() => new EndStreamScanner().push(new Uint8Array([0, 0xff, 0xff, 0xff, 0xff]))).toThrow(EnvelopeError);
  });
});
