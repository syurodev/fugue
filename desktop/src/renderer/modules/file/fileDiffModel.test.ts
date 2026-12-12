import { describe, expect, it } from "vitest";
import { baselineLabel, bufferForm, DIFF_MAX_CHARS, diffGate } from "./fileDiffModel";

const turn = (text: string, existed = true) => ({ kind: "turn", text, turnId: "t1", existed, revision: "turn:t1:1" }) as const;

describe("diffGate", () => {
  it("needs a baseline", () => {
    expect(diffGate({ kind: "none" }, 10)).toEqual({ kind: "none" });
  });

  it("builds the diff while both sides are within the cap", () => {
    expect(diffGate(turn("a".repeat(DIFF_MAX_CHARS)), DIFF_MAX_CHARS)).toEqual({ kind: "ok" });
    expect(diffGate({ kind: "seen", text: "x", revision: "seen:1" }, 3)).toEqual({ kind: "ok" });
  });

  it("falls back to the plain diff, and says why, when either side is over the cap or the host kept no copy", () => {
    expect(diffGate(turn("a".repeat(DIFF_MAX_CHARS + 1)), 5)).toMatchObject({ kind: "too_large", reason: expect.stringContaining("256 KiB") });
    expect(diffGate(turn("a"), DIFF_MAX_CHARS + 1)).toMatchObject({ kind: "too_large" });
    expect(diffGate({ kind: "too_large" }, 5)).toMatchObject({ kind: "too_large", reason: expect.stringContaining("1 MiB") });
  });
});

describe("baselineLabel", () => {
  it("names the turn snapshot, the file a turn created, and the fallback", () => {
    expect(baselineLabel(turn("x")).short).toBe("Since the agent's turn started");
    expect(baselineLabel(turn("", false)).short).toBe("New in the agent's turn");
    expect(baselineLabel({ kind: "seen", text: "x", revision: "seen:1" })).toMatchObject({
      short: "Since the last version this tab saw",
      long: expect.stringContaining("No start-of-turn snapshot"),
    });
    expect(baselineLabel({ kind: "none" }).short).toBe("");
  });
});

describe("bufferForm", () => {
  it("drops the BOM and one final newline, and turns CRLF into LF", () => {
    expect(bufferForm("a\nb\n")).toBe("a\nb");
    expect(bufferForm("﻿a\r\nb\r\n")).toBe("a\nb");
    expect(bufferForm("no newline")).toBe("no newline");
    expect(bufferForm("")).toBe("");
    expect(bufferForm("x\n\n")).toBe("x\n");
  });

  it("keeps the endings of a file that mixes them, as the host's read does", () => {
    expect(bufferForm("a\r\nb\nc\n")).toBe("a\r\nb\nc\n");
  });
});
