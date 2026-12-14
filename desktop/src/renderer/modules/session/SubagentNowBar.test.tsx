// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "../../../kit";
import { RunNowBar } from "./SubagentNowBar";
import { jumpToRunningStep } from "./subagentJump";
import { item } from "./transcript/fixtures";
import { extractSubagentRuns } from "./transcript/subagentSlotModel";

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

const parent = (status: string) => item({ id: "p", kind: "subagent", sequence: 1, meta: { status, taskId: "task-1" }, view: { title: "x", input: "Audit" } });
const step = (id: string, command: string, status = "running") =>
  item({ id, kind: "tool_call", sequence: 2, meta: { tool: "Bash", status, taskId: "task-1" }, view: { input: JSON.stringify({ command }) } });
const waitingStep = (id: string, command: string) =>
  item({
    id,
    kind: "tool_call",
    sequence: 2,
    meta: { tool: "Bash", status: "waiting", requestKind: "approval", taskId: "task-1" },
    view: { input: JSON.stringify({ command }) },
  });
const runOf = (status: string, kids: ReturnType<typeof step>[]) => {
  const [run] = extractSubagentRuns([parent(status), ...kids]);
  if (!run) throw new Error("no run");
  return run;
};
const bar = (run: ReturnType<typeof runOf>, onJump?: () => void) => createElement(TooltipProvider, null, createElement(RunNowBar, { run, onJump }));
const text = (host: HTMLElement) => host.querySelector('[role="status"]')?.textContent;

describe("RunNowBar", () => {
  it("is present for an active run, as a polite status region with a hidden spinner and a space between verb and object", () => {
    const { host } = mount(bar(runOf("running", [step("a", "go test ./...")])));
    const status = host.querySelector('[role="status"]');
    expect(status?.getAttribute("aria-live")).toBe("polite");
    expect(status?.textContent).toBe("Running go test ./...");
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
    expect(many.host.querySelector('[data-part="now-jump"]')?.getAttribute("aria-label")).toBe("Jump to step");
  });

  it("takes the warning tone and the approval wording while a step waits for the user", () => {
    const { host } = mount(bar(runOf("running", [waitingStep("w", "git push")]), () => {}));
    expect(text(host)).toBe("Waiting for approval git push");
    expect(host.querySelector('[data-part="subagent-now-bar"] [class*="text-status-warning"]')).not.toBeNull();
    expect(host.querySelector('[data-part="now-jump"]')).not.toBeNull();
  });

  it("holds the first line of a multi-line command in the bar", () => {
    const { host } = mount(bar(runOf("running", [step("a", "cd /x\nmake build\nmake test")])));
    expect(text(host)).toBe("Running cd /x");
    expect(host.querySelector('[data-part="now-text"]')?.getAttribute("tabindex")).toBe("0");
  });

  it("updates its text at most once per second", () => {
    const { host, root } = mount(bar(runOf("running", [step("a", "first")])));
    expect(text(host)).toContain("first");
    act(() => root.render(bar(runOf("running", [step("b", "second")]))));
    expect(text(host)).toContain("second");
    act(() => root.render(bar(runOf("running", [step("c", "third")]))));
    act(() => root.render(bar(runOf("running", [step("d", "fourth")]))));
    expect(text(host)).toContain("second");
    act(() => vi.advanceTimersByTime(1000));
    expect(text(host)).toContain("fourth");
  });

  it("offers Jump from the live model, not the throttled text", () => {
    const { host, root } = mount(bar(runOf("running", [step("a", "first")]), () => {}));
    act(() => root.render(bar(runOf("running", [step("b", "second")]), () => {})));
    act(() => root.render(bar(runOf("running", []), () => {})));
    // The text still says the step (within the throttle window), but nothing runs now: no Jump.
    expect(text(host)).toContain("second");
    expect(host.querySelector('[data-part="now-jump"]')).toBeNull();
  });

  it("does nothing harmful when Jump is clicked after the step ended inside the throttle window", () => {
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    const rows = document.createElement("div");
    const jump = () => jumpToRunningStep(rows);
    const { host } = mount(bar(runOf("running", [step("a", "first")]), jump));
    act(() => host.querySelector<HTMLElement>('[data-part="now-jump"]')?.click());
    expect(scroll).not.toHaveBeenCalled();
    expect(host.querySelector('[data-part="subagent-now-bar"]')).not.toBeNull();
  });

  it("ends with the run: the bar goes, and no timer is left for a value that was still pending", () => {
    const { host, root } = mount(bar(runOf("running", [step("a", "first")])));
    act(() => root.render(bar(runOf("running", [step("b", "second")]))));
    act(() => root.render(bar(runOf("running", [step("c", "third")]))));
    expect(vi.getTimerCount()).toBe(1);
    act(() => root.render(bar(runOf("succeeded", [step("c", "third", "succeeded")]))));
    expect(host.querySelector('[data-part="subagent-now-bar"]')).toBeNull();
    expect(vi.getTimerCount()).toBe(0);
    act(() => vi.advanceTimersByTime(2000));
    expect(host.querySelector('[data-part="subagent-now-bar"]')).toBeNull();
  });
});
