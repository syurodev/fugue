import { describe, expect, it } from "vitest";
import { UnsavedGate } from "./unsavedGate";

describe("UnsavedGate", () => {
  it("passes when the count is 0 and requests once when it is positive", () => {
    const gate = new UnsavedGate();
    expect(gate.onClose(1)).toBe("pass");
    gate.setCount(1, 2);
    expect(gate.onClose(1)).toBe("request");
  });

  it("asks again on a second close while a request is outstanding, so a lost dialog cannot block the window", () => {
    const gate = new UnsavedGate();
    gate.setCount(1, 2);
    expect(gate.onClose(1)).toBe("request");
    expect(gate.onClose(1)).toBe("request");
    expect(gate.resolve(1, true)).toBe(true);
    expect(gate.onClose(1)).toBe("pass");
  });

  it("forgets the count and the question when the renderer can no longer answer", () => {
    const gate = new UnsavedGate();
    gate.setCount(1, 4);
    gate.onClose(1);
    gate.reset(1);
    expect(gate.count(1)).toBe(0);
    expect(gate.resolve(1, true)).toBe(false);
    expect(gate.onClose(1)).toBe("pass");
  });

  it("consumes a confirmation exactly once", () => {
    const gate = new UnsavedGate();
    gate.setCount(1, 2);
    gate.onClose(1);
    expect(gate.resolve(1, true)).toBe(true);
    expect(gate.onClose(1)).toBe("pass");
    expect(gate.onClose(1)).toBe("request");
  });

  it("keeps the window on proceed=false and ignores unsolicited answers", () => {
    const gate = new UnsavedGate();
    gate.setCount(1, 2);
    expect(gate.resolve(1, true)).toBe(false);
    gate.onClose(1);
    expect(gate.resolve(1, false)).toBe(false);
    expect(gate.onClose(1)).toBe("request");
  });

  it("ignores invalid counts", () => {
    const gate = new UnsavedGate();
    for (const bad of [-1, 1.5, Number.NaN, 10_001, "3", null]) gate.setCount(1, bad);
    expect(gate.count(1)).toBe(0);
    gate.setCount(1, 10_000);
    expect(gate.count(1)).toBe(10_000);
  });

  it("clears count, pending and confirmation when the window closes", () => {
    const gate = new UnsavedGate();
    gate.setCount(1, 3);
    gate.onClose(1);
    gate.resolve(1, true);
    gate.clearWindow(1);
    expect(gate.count(1)).toBe(0);
    expect(gate.onClose(1)).toBe("pass");
    gate.setCount(2, 1);
    gate.onClose(2);
    gate.clearWindow(2);
    gate.setCount(2, 1);
    expect(gate.onClose(2)).toBe("request");
  });
});
