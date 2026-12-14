import { describe, expect, it } from "vitest";
import { item } from "./fixtures";
import { buildSubagentTranscriptRows, modelDisplayName, type SubagentTranscriptInput, subagentModel } from "./subagentTranscriptModel";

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

describe("subagent model name", () => {
  it("shortens a Claude model id and keeps any other name", () => {
    expect(modelDisplayName("claude-sonnet-4-6")).toBe("Sonnet 4.6");
    expect(modelDisplayName("claude-haiku-5-5-20260101")).toBe("Haiku 5.5");
    expect(modelDisplayName("claude-opus-5")).toBe("Opus 5");
    expect(modelDisplayName("gpt-5")).toBe("gpt-5");
  });

  it("takes the first message that names a model", () => {
    expect(subagentModel([tool("t", 1), msg("a", 2, "x", "claude-opus-5")])).toBe("Opus 5");
    expect(subagentModel([tool("t", 1)])).toBe("");
  });
});
