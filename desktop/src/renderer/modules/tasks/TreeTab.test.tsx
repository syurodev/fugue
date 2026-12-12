// @vitest-environment happy-dom
import { act, type ReactElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { TaskNodeVM, UsageVM } from "../../data";
import { AgentNode } from "./TreeTab";

// A card calls stateBadge once per draw, so the calls count the cards that were drawn (each task has its own state string).
const drawn = vi.hoisted(() => ({ states: [] as string[] }));
vi.mock("../../data", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../data")>();
  return {
    ...actual,
    stateBadge: (state: string) => {
      drawn.states.push(state);
      return actual.stateBadge(state);
    },
  };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mounted: Array<{ root: Root; host: HTMLElement }> = [];

function mount(el: ReactElement): { root: Root; host: HTMLElement } {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => {
    root.render(el);
  });
  const entry = { root, host };
  mounted.push(entry);
  return entry;
}

afterEach(() => {
  drawn.states.length = 0;
  while (mounted.length > 0) {
    const entry = mounted.pop();
    if (!entry) continue;
    act(() => {
      entry.root.unmount();
    });
    entry.host.remove();
  }
});

const usage = (inputTokens: number, costMinor: number, currency = "USD"): UsageVM => ({ inputTokens, outputTokens: 0, cachedTokens: 0, costMinor, currency });

const task = (taskId: string, extra: Partial<TaskNodeVM> = {}): TaskNodeVM => ({
  taskId,
  parentTaskId: "",
  retryOf: "",
  followUpOf: "",
  followUpMode: "",
  followUpReason: "",
  attempt: 1,
  hierarchyRole: "member",
  catalogRole: taskId,
  vendor: "claude",
  model: "opus",
  effort: "",
  permission: "",
  accountId: "",
  state: "running",
  failureCode: "",
  sessionId: "",
  goal: "",
  writeScope: [],
  dependsOn: [],
  lastChannelSeq: 0,
  elapsedMs: 0,
  name: taskId,
  usage: null,
  tools: [],
  startedAtMs: 0,
  endedAtMs: 0,
  toolSpans: [],
  toolCallCount: 0,
  workItem: null,
  repo: "",
  ...extra,
});

const noop = () => undefined;

function card(node: TaskNodeVM, quota: "ok" | "near" | "over"): ReactElement {
  return (
    <AgentNode
      key={node.taskId}
      node={node}
      childCount={0}
      collapsed={false}
      focused={false}
      quota={quota}
      onToggle={noop}
      teamId="t1"
      teamState="active"
      followAvailable={false}
      followOpen={false}
      hasFollowOf={false}
      followOfText=""
      followOfTarget=""
      onFollowOpen={noop}
      onJump={noop}
    />
  );
}

function board(nodes: readonly TaskNodeVM[], quotaOf: (n: TaskNodeVM) => "ok" | "near" | "over"): ReactElement {
  return <>{nodes.map((n) => card(n, quotaOf(n)))}</>;
}

describe("AgentNode usage line (FUG-29)", () => {
  it("shows tokens and price, tints the line when the quota is near or over, and shows no price for a subscription", () => {
    const nodes = [task("a", { usage: usage(52_300, 27) }), task("b", { usage: usage(900, 0, "") }), task("c")];
    const { host } = mount(board(nodes, (n) => (n.taskId === "a" ? "near" : "ok")));
    const line = (id: string) => host.querySelector(`[data-task="${id}"] [data-part="agent-usage"]`);
    expect(line("a")?.textContent).toBe("52.3K tokens$0.27");
    expect(line("a")?.getAttribute("data-level")).toBe("near");
    expect(line("b")?.textContent).toBe("900 tokens");
    expect(line("c")).toBeNull();
  });

  it("draws again only the cards whose task or quota level changed", () => {
    const nodes = ["a", "b", "c", "d"].map((id) => task(id, { state: `s-${id}`, usage: usage(1000, 1) }));
    const { root } = mount(board(nodes, () => "ok"));
    expect(drawn.states.sort()).toEqual(["s-a", "s-b", "s-c", "s-d"]);
    drawn.states.length = 0;

    // A refetch that changes one task's usage keeps the other tasks as the same objects (reuseView).
    const changed = nodes.map((n) => (n.taskId === "b" ? { ...n, usage: usage(2500, 3) } : n));
    act(() => root.render(board(changed, () => "ok")));
    expect(drawn.states).toEqual(["s-b"]);
    drawn.states.length = 0;

    // The layout recomputing hands every card the same props again: nothing is drawn.
    act(() => root.render(board(changed, () => "ok")));
    expect(drawn.states).toEqual([]);

    // A quota change touches only the cards of that vendor.
    act(() => root.render(board(changed, (n) => (n.taskId === "c" || n.taskId === "d" ? "over" : "ok"))));
    expect(drawn.states.sort()).toEqual(["s-c", "s-d"]);
  });
});
