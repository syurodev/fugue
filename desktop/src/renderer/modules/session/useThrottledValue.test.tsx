// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "../../../kit";
import { RunNowBar } from "./SubagentNowBar";
import { item } from "./transcript/fixtures";
import { extractSubagentRuns } from "./transcript/subagentSlotModel";
import { useThrottledValue } from "./useThrottledValue";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mounted: Array<{ root: Root; host: HTMLElement }> = [];
beforeEach(() => vi.useFakeTimers({ now: 10_000_000 }));
afterEach(() => {
  for (const { root, host } of mounted.splice(0)) {
    act(() => root.unmount());
    host.remove();
  }
  vi.useRealTimers();
});

function mount(node: Parameters<Root["render"]>[0]) {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  act(() => root.render(node));
  mounted.push({ root, host });
  return { host, root };
}

function Probe({ value }: { value: string }) {
  return createElement("span", { "data-testid": "v" }, useThrottledValue(value, 1000));
}
const shown = (host: HTMLElement) => host.querySelector('[data-testid="v"]')?.textContent;

describe("useThrottledValue", () => {
  it("shows a change after a quiet spell at once, then holds later ones until the interval ends, on the last value", () => {
    const { host, root } = mount(createElement(Probe, { value: "a" }));
    expect(shown(host)).toBe("a");
    act(() => root.render(createElement(Probe, { value: "b" })));
    expect(shown(host)).toBe("b");
    act(() => root.render(createElement(Probe, { value: "c" })));
    act(() => vi.advanceTimersByTime(300));
    act(() => root.render(createElement(Probe, { value: "d" })));
    expect(shown(host)).toBe("b");
    act(() => vi.advanceTimersByTime(600));
    expect(shown(host)).toBe("b");
    act(() => vi.advanceTimersByTime(100));
    expect(shown(host)).toBe("d");
  });

  it("lets a second change through once the interval has passed", () => {
    const { host, root } = mount(createElement(Probe, { value: "a" }));
    act(() => root.render(createElement(Probe, { value: "b" })));
    act(() => vi.advanceTimersByTime(1500));
    act(() => root.render(createElement(Probe, { value: "c" })));
    expect(shown(host)).toBe("c");
  });
});

const parent = (status: string) => item({ id: "p", kind: "subagent", sequence: 1, meta: { status, taskId: "task-1" }, view: { title: "x", input: "Audit" } });
const step = (id: string, command: string, status = "running") =>
  item({ id, kind: "tool_call", sequence: 2, meta: { tool: "Bash", status, taskId: "task-1" }, view: { input: JSON.stringify({ command }) } });
const runOf = (status: string, kids: ReturnType<typeof step>[]) => {
  const [run] = extractSubagentRuns([parent(status), ...kids]);
  if (!run) throw new Error("no run");
  return run;
};
const bar = (run: ReturnType<typeof runOf>, onJump?: () => void) => createElement(TooltipProvider, null, createElement(RunNowBar, { run, onJump }));

describe("RunNowBar", () => {
  it("is present for an active run, as a polite status region with a hidden spinner", () => {
    const { host } = mount(bar(runOf("running", [step("a", "go test ./...")])));
    const status = host.querySelector('[role="status"]');
    expect(status?.getAttribute("aria-live")).toBe("polite");
    expect(status?.textContent).toBe("Runninggo test ./...");
    expect(host.querySelector('[data-part="subagent-now-bar"] svg')?.getAttribute("aria-hidden")).toBe("true");
  });

  it("is absent for a finished run", () => {
    const { host } = mount(bar(runOf("succeeded", [step("a", "ls", "succeeded")])));
    expect(host.querySelector('[data-part="subagent-now-bar"]')).toBeNull();
  });

  it("shows Thinking… with no step, and +N running with parallel steps", () => {
    const idle = mount(bar(runOf("running", [])));
    expect(idle.host.textContent).toBe("Thinking…");
    expect(idle.host.querySelector('[data-part="now-jump"]')).toBeNull();
    const many = mount(bar(runOf("running", [step("a", "one"), step("b", "two")]), () => {}));
    expect(many.host.querySelector('[data-part="now-more"]')?.textContent).toBe("+1 running");
    expect(many.host.querySelector('[data-part="now-jump"]')?.textContent).toBe("Jump to step");
  });

  it("updates its text at most once per second", () => {
    const { host, root } = mount(bar(runOf("running", [step("a", "first")])));
    expect(host.querySelector('[role="status"]')?.textContent).toContain("first");
    act(() => root.render(bar(runOf("running", [step("b", "second")]))));
    expect(host.querySelector('[role="status"]')?.textContent).toContain("second");
    act(() => root.render(bar(runOf("running", [step("c", "third")]))));
    act(() => root.render(bar(runOf("running", [step("d", "fourth")]))));
    expect(host.querySelector('[role="status"]')?.textContent).toContain("second");
    act(() => vi.advanceTimersByTime(1000));
    expect(host.querySelector('[role="status"]')?.textContent).toContain("fourth");
  });
});
