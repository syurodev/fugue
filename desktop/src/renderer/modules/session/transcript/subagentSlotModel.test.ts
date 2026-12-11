import { describe, expect, it } from "vitest";
import type { TranscriptItemVM } from "../../../data";
import { extractSubagentRuns, summarizeSubagents } from "./subagentSlotModel";

function makeItem(overrides: Partial<TranscriptItemVM> & { id: string; kind: string }): TranscriptItemVM {
  return {
    turnId: "t1",
    sequence: 1,
    revision: 1,
    createdAt: "2026-01-01T00:00:00Z",
    updatedAt: "2026-01-01T00:00:00Z",
    contentLocked: false,
    turnOrigin: "user",
    ...overrides,
    metadata: {
      origin: "",
      model: "",
      reasoningState: "",
      tool: "",
      status: "succeeded",
      exitCode: undefined,
      durationMillis: 0,
      workerId: "",
      changeKind: "",
      linesAdded: 0,
      linesRemoved: 0,
      requestKind: "",
      decision: "",
      decider: "",
      receipt: "",
      stepCount: 0,
      currentStep: 0,
      source: "",
      proposalId: "",
      agentCount: 0,
      taskId: "",
      agent: "",
      inputTokens: 0,
      outputTokens: 0,
      cacheTokens: 0,
      cost: 0,
      account: "",
      window: "",
      used: 0,
      resetAt: "",
      level: "",
      code: "",
      contentTruncated: false,
      rawTruncated: false,
      originalContentBytes: 0,
      originalRawBytes: 0,
      filesAdded: 0,
      filesModified: 0,
      filesDeleted: 0,
      filesRenamed: 0,
      overlapped: false,
      background: false,
      ...overrides.metadata,
    },
    view: {
      text: "",
      truncated: false,
      cutAt: 0,
      omittedBytes: 0,
      title: "",
      input: "",
      steps: [],
      files: [],
      ...overrides.view,
    },
  };
}

describe("subagentSlotModel", () => {
  it("groups nested child items by taskId and sorts active runs first", () => {
    const items: TranscriptItemVM[] = [
      makeItem({
        id: "sa-done",
        kind: "subagent",
        sequence: 1,
        metadata: { status: "succeeded", taskId: "task-1", stepCount: 2, durationMillis: 1500 } as TranscriptItemVM["metadata"],
        view: { title: "Explore auth", input: "Find auth handlers", text: "Done report" } as TranscriptItemVM["view"],
      }),
      makeItem({
        id: "child-1",
        kind: "tool_call",
        sequence: 2,
        metadata: { tool: "Read", status: "succeeded", taskId: "task-1" } as TranscriptItemVM["metadata"],
        view: { title: "Read auth.ts" } as TranscriptItemVM["view"],
      }),
      makeItem({
        id: "sa-bg",
        kind: "subagent",
        sequence: 3,
        metadata: { status: "running", background: true, taskId: "task-2", stepCount: 4, tool: "Bash" } as TranscriptItemVM["metadata"],
        view: { title: "Run test suite", input: "Run go test ./..." } as TranscriptItemVM["view"],
      }),
      makeItem({
        id: "child-2",
        kind: "tool_call",
        sequence: 4,
        metadata: { tool: "Bash", status: "running", taskId: "task-2" } as TranscriptItemVM["metadata"],
        view: { title: "go test ./..." } as TranscriptItemVM["view"],
      }),
    ];

    const runs = extractSubagentRuns(items);
    expect(runs.map((r) => r.id)).toEqual(["sa-bg", "sa-done"]);
    expect(runs[0]?.phase).toBe("background");
    expect(runs[0]?.children.map((c) => c.id)).toEqual(["child-2"]);
    expect(runs[1]?.phase).toBe("finished");
    expect(runs[1]?.output).toBe("Done report");
    expect(runs[1]?.children.map((c) => c.id)).toEqual(["child-1"]);
  });

  it("matches children by parent id, skips empty reasoning, and counts only work steps", () => {
    const items: TranscriptItemVM[] = [
      makeItem({
        id: "toolu-parent-1",
        kind: "subagent",
        sequence: 1,
        metadata: { status: "running", taskId: "", stepCount: 0 } as TranscriptItemVM["metadata"],
        view: { title: "Foreground worker" } as TranscriptItemVM["view"],
      }),
      makeItem({
        id: "empty-thought",
        kind: "reasoning",
        sequence: 2,
        metadata: { taskId: "toolu-parent-1" } as TranscriptItemVM["metadata"],
      }),
      makeItem({
        id: "child-thought",
        kind: "reasoning",
        sequence: 3,
        metadata: { taskId: "toolu-parent-1", reasoningState: "plain" } as TranscriptItemVM["metadata"],
        view: { text: "Checking adapter files" } as TranscriptItemVM["view"],
      }),
      makeItem({
        id: "child-tool",
        kind: "tool_call",
        sequence: 4,
        metadata: { tool: "Grep", status: "succeeded", taskId: "toolu-parent-1" } as TranscriptItemVM["metadata"],
        view: { title: "Grep" } as TranscriptItemVM["view"],
      }),
      makeItem({
        id: "child-msg",
        kind: "assistant_message",
        sequence: 5,
        metadata: { taskId: "toolu-parent-1" } as TranscriptItemVM["metadata"],
        view: { text: "Found two matches." } as TranscriptItemVM["view"],
      }),
    ];

    const runs = extractSubagentRuns(items);
    expect(runs).toHaveLength(1);
    expect(runs[0]?.children.map((c) => c.id)).toEqual(["child-thought", "child-tool", "child-msg"]);
    expect(runs[0]?.stepCount).toBe(1);
  });

  it("summarizes active, finished, and fallback background counts", () => {
    const finished = extractSubagentRuns([
      makeItem({
        id: "sa-1",
        kind: "subagent",
        metadata: { status: "succeeded", taskId: "t1" } as TranscriptItemVM["metadata"],
        view: { title: "Audit OAuth" } as TranscriptItemVM["view"],
      }),
      makeItem({
        id: "sa-2",
        kind: "subagent",
        metadata: { status: "failed", taskId: "t2" } as TranscriptItemVM["metadata"],
        view: { title: "Check guard" } as TranscriptItemVM["view"],
      }),
    ]);

    expect(summarizeSubagents(finished)).toMatchObject({
      total: 2,
      activeCount: 0,
      eyebrow: "Subagents",
      headline: "Check guard",
      countBadge: "2",
    });

    expect(summarizeSubagents([], 2)).toMatchObject({
      total: 2,
      activeCount: 2,
      eyebrow: "Subagents",
      headline: "2 running",
      countBadge: "+1",
    });

    expect(summarizeSubagents([], 0)).toEqual({
      total: 0,
      activeCount: 0,
      eyebrow: "",
      headline: "",
    });
  });
});
