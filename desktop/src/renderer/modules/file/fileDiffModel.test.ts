import { describe, expect, it } from "vitest";
import { baselineLabel, bufferForm, DIFF_MAX_CHARS, diffGate, turnInProgress } from "./fileDiffModel";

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

describe("baselineLabel while a turn runs (FUG-272)", () => {
  it("says the baseline is from the turn before, for every baseline that can be compared with", () => {
    expect(baselineLabel(turn("x"), true).short).toBe("Turn running, since previous turn started");
    expect(baselineLabel(turn("", false), true).short).toBe("Turn running, new in the previous turn");
    expect(baselineLabel({ kind: "seen", text: "x", revision: "seen:1" }, true).short).toBe("Turn running, since the tab's last version");
  });

  it("explains in the long text that two turns can be mixed until the turn ends", () => {
    for (const base of [turn("x"), turn("", false), { kind: "seen", text: "x", revision: "seen:1" } as const]) {
      expect(baselineLabel(base, true).long).toContain("can mix the edits of two turns");
    }
    expect(baselineLabel({ kind: "seen", text: "x", revision: "seen:1" }, true).long).toContain("No start-of-turn snapshot");
  });

  it("is the plain label once no turn runs, and has nothing to say without a baseline", () => {
    expect(baselineLabel(turn("x"), false)).toEqual(baselineLabel(turn("x")));
    expect(baselineLabel(turn("x")).long).not.toContain("still working");
    expect(baselineLabel({ kind: "none" }, true)).toEqual({ short: "", long: "" });
  });
});

describe("turnInProgress", () => {
  it("is true while the session runs a turn, including when the turn waits for an approval", () => {
    expect(turnInProgress("running")).toBe(true);
    expect(turnInProgress("awaiting_approval")).toBe(true);
  });

  it("is false between turns, while waiting for quota, and when the session is stopped or unknown", () => {
    for (const state of ["starting", "ready", "waiting", "detached", "closed", "", undefined]) expect(turnInProgress(state)).toBe(false);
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
