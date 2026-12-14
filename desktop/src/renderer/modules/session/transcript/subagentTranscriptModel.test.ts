import { describe, expect, it } from "vitest";
import { item } from "./fixtures";
import {
  buildSubagentTranscriptRows,
  keepFollowingAfterEnd,
  type SubagentTranscriptInput,
  subagentGroupLabel,
  subagentGroupOpenByDefault,
} from "./subagentTranscriptModel";

const parent = item({ id: "run", kind: "subagent", sequence: 1, meta: { taskId: "task-run", status: "running" } });
const T = { taskId: "task-run" };
const msg = (id: string, seq: number, text: string, model = "") =>
  item({ id, kind: "assistant_message", sequence: seq, meta: { ...T, model }, view: { text } });
const tool = (id: string, seq: number, extra: Parameters<typeof item>[0]["meta"] = {}, text = "") =>
  item({ id, kind: "tool_call", sequence: seq, meta: { ...T, tool: "Bash", ...extra }, view: { input: '{"command":"ls"}', text } });
const think = (id: string, seq: number, text: string) =>
  item({ id, kind: "reasoning", sequence: seq, meta: { ...T, reasoningState: "plain" }, view: { text } });

const build = (over: Partial<SubagentTranscriptInput> = {}) =>
  buildSubagentTranscriptRows({ item: parent, prompt: "Scan the repo", output: "", children: [], active: false, ...over });
const types = (rows: ReturnType<typeof build>) => rows.map((r) => r.type);

describe("buildSubagentTranscriptRows", () => {
  it("puts the prompt first as a user message, then the messages and one work group between them", () => {
    const rows = build({ children: [msg("a", 1, "Looking."), tool("t1", 2), tool("t2", 3), msg("b", 4, "Done scanning.")] });
    expect(types(rows)).toEqual(["user", "assistant", "work", "assistant"]);
    const user = rows[0];
    expect(user?.type === "user" && user.item.kind === "user_message" && user.item.view.text).toBe("Scan the repo");
  });

  it("keeps the children in order and shows them although they carry the run's task id", () => {
    const rows = build({ children: [tool("t1", 1), msg("a", 2, "Found it."), tool("t2", 3)] });
    expect(types(rows)).toEqual(["user", "work", "assistant", "work"]);
    const work = rows.find((r) => r.type === "work");
    expect(work?.type === "work" && work.items.map((i) => i.id)).toEqual(["t1"]);
  });

  it("has no prompt row for an empty prompt", () => {
    expect(types(build({ prompt: "  ", children: [tool("t1", 1)] }))).toEqual(["work"]);
  });

  it("skips a thought with no text and a message with no text", () => {
    const rows = build({ children: [think("r0", 1, ""), msg("m0", 2, "   "), msg("m1", 3, "Hi")] });
    expect(types(rows)).toEqual(["user", "assistant"]);
  });

  it("groups a failed call with the rest of its work", () => {
    const rows = build({ children: [tool("ok", 1, { status: "succeeded" }, "x"), tool("bad", 2, { status: "failed" }, "exit 1")] });
    const work = rows.find((r) => r.type === "work");
    expect(work?.type === "work" && work.items.map((i) => i.metadata.status)).toEqual(["succeeded", "failed"]);
  });

  it("adds a Model line under the prompt only when a child names the model", () => {
    expect(types(build({ children: [msg("a", 1, "Hi", "claude-sonnet-4-6")] }))).toEqual(["user", "model", "assistant"]);
    const named = build({ children: [msg("a", 1, "Hi", "claude-sonnet-4-6")] })[1];
    expect(named?.type === "model" && named.label).toBe("Sonnet 4.6");
    expect(types(build({ children: [msg("a", 1, "Hi")] }))).toEqual(["user", "assistant"]);
  });

  it("appends the final report when it adds something, and hides it when it equals the last message", () => {
    expect(types(build({ children: [msg("a", 1, "Working.")], output: "Found two callers." }))).toEqual(["user", "assistant", "assistant"]);
    expect(types(build({ children: [msg("a", 1, "  Found two callers.\n")], output: "Found two callers." }))).toEqual(["user", "assistant"]);
    expect(types(build({ children: [tool("t", 1)], output: "Result" }))).toEqual(["user", "work", "assistant"]);
    expect(types(build({ children: [tool("t", 1)], output: "  " }))).toEqual(["user", "work"]);
  });

  it("ends a running or background run with the live dots, and a finished one without", () => {
    expect(types(build({ children: [tool("t", 1)], active: true })).at(-1)).toBe("live");
    expect(types(build({ children: [tool("t", 1)], active: false })).at(-1)).toBe("work");
  });

  it("says so when nothing but the prompt exists, by whether the run is active", () => {
    const waiting = build({ active: true }).at(-1);
    expect(waiting?.type === "empty" && waiting.active).toBe(true);
    const none = build({ active: false }).at(-1);
    expect(none?.type === "empty" && none.active).toBe(false);
  });
});

const modelLabel = (model: string) => {
  const row = build({ children: [msg("a", 1, "Hi", model)] }).find((r) => r.type === "model");
  return row?.type === "model" ? row.label : undefined;
};

describe("subagent model name", () => {
  it("shortens a Claude model id and keeps any other name", () => {
    expect(modelLabel("claude-sonnet-4-6")).toBe("Sonnet 4.6");
    expect(modelLabel("claude-haiku-5-5-20260101")).toBe("Haiku 5.5");
    expect(modelLabel("claude-opus-5")).toBe("Opus 5");
    expect(modelLabel("gpt-5")).toBe("gpt-5");
  });

  it("takes the first message that names a model, and none when no child does", () => {
    const rows = build({ children: [tool("t", 1), msg("a", 2, "x", "claude-opus-5"), msg("b", 3, "y", "claude-sonnet-4-6")] });
    const row = rows.find((r) => r.type === "model");
    expect(row?.type === "model" && row.label).toBe("Opus 5");
    expect(modelLabel("")).toBeUndefined();
  });
});

describe("synthetic items", () => {
  it("keeps the prompt and report items while their text is the same, so their rows are not drawn again", () => {
    const children = [msg("a", 1, "Working.")];
    const first = build({ children, output: "Report" });
    const second = build({ children, output: "Report" });
    expect(second[0]).toMatchObject({ item: (first[0] as { item: unknown }).item });
    expect((second[0] as { item: unknown }).item).toBe((first[0] as { item: unknown }).item);
    expect((second.at(-1) as { item: unknown }).item).toBe((first.at(-1) as { item: unknown }).item);
    const changed = build({ children, output: "Report 2" });
    expect((changed.at(-1) as { item: unknown }).item).not.toBe((first.at(-1) as { item: unknown }).item);
  });

  it("dates the report by the end of the run and the prompt by its start", () => {
    const dated = item({
      id: "run",
      kind: "subagent",
      sequence: 1,
      meta: { taskId: "task-run" },
      createdAt: "2026-01-01T10:00:00Z",
      updatedAt: "2026-01-01T10:05:00Z",
    });
    const rows = buildSubagentTranscriptRows({ item: dated, prompt: "p", output: "Done.", children: [tool("t", 1)], active: false });
    const user = rows[0];
    const report = rows.at(-1);
    expect(user?.type === "user" && user.item.createdAt).toBe("2026-01-01T10:00:00Z");
    expect(report?.type === "assistant" && report.item.createdAt).toBe("2026-01-01T10:05:00Z");
  });
});

describe("work groups of the Transcript view", () => {
  const ok = tool("ok", 1, { status: "succeeded" }, "x");
  const bad = tool("bad", 2, { status: "failed" }, "exit 1");
  const bad2 = tool("bad2", 3, { status: "failed" }, "exit 2");
  const running = tool("run", 4, { status: "running" });

  it("counts failed calls in the header and leaves a clean group as the main transcript words it", () => {
    expect(subagentGroupLabel([ok])).toBe("Worked");
    expect(subagentGroupLabel([ok, bad])).toBe("Worked · 1 failed");
    expect(subagentGroupLabel([ok, bad, bad2])).toBe("Worked · 2 failed");
  });

  it("shows the current step of a running group, with its failures", () => {
    expect(subagentGroupLabel([ok, running])).toBe("Running ls");
    expect(subagentGroupLabel([bad, running])).toMatch(/ · 1 failed$/);
  });

  it("opens a finished group by itself only when a call failed, and never a running one", () => {
    expect(subagentGroupOpenByDefault([ok])).toBe(false);
    expect(subagentGroupOpenByDefault([ok, bad])).toBe(true);
    expect(subagentGroupOpenByDefault([ok, running])).toBe(false);
    expect(subagentGroupOpenByDefault([bad, running])).toBe(false);
  });
});

describe("keepFollowingAfterEnd", () => {
  it("keeps following for the render in which a run ends while the user is at the bottom", () => {
    expect(keepFollowingAfterEnd(true, false, true, false)).toBe(true);
  });

  it("does not follow when the user had scrolled up as the run ended", () => {
    expect(keepFollowingAfterEnd(true, false, false, false)).toBe(false);
  });

  it("changes nothing while the activity stays the same", () => {
    expect(keepFollowingAfterEnd(true, true, true, false)).toBe(false);
    expect(keepFollowingAfterEnd(false, false, false, true)).toBe(true);
    expect(keepFollowingAfterEnd(false, false, true, false)).toBe(false);
  });
});

describe("one streamed update over 500 children", () => {
  const children = Array.from({ length: 500 }, (_, i) =>
    i % 25 === 0 ? msg(`m${i}`, i, `Step ${i}`, "claude-sonnet-4-6") : tool(`t${i}`, i, { status: i % 97 === 0 ? "failed" : "succeeded" }, "out"),
  );

  it("builds the rows well inside a frame, and stays linear", () => {
    // The best of five batches: a loaded machine slows a batch, never the code.
    const time = (n: number) => {
      const slice = children.slice(0, n);
      buildSubagentTranscriptRows({ item: parent, prompt: "p", output: "", children: slice, active: true });
      let best = Number.POSITIVE_INFINITY;
      for (let batch = 0; batch < 5; batch += 1) {
        const start = performance.now();
        for (let i = 0; i < 10; i += 1) buildSubagentTranscriptRows({ item: parent, prompt: "p", output: "", children: slice, active: true });
        best = Math.min(best, (performance.now() - start) / 10);
      }
      return best;
    };
    const full = time(500);
    const half = time(250);
    console.info(`subagent transcript model: ${full.toFixed(2)} ms for 500 children, ${half.toFixed(2)} ms for 250`);
    // A frame is 16 ms; the bound is generous for a loaded machine and still fails on a quadratic build.
    expect(full).toBeLessThan(16);
    expect(full).toBeLessThan(half * 3.5 + 1);
  });
});
