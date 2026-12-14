// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "../../../kit";
import { canStopRun, SubagentHeaderStatus } from "./SubagentHeaderStatus";
import type { SubagentPhase } from "./transcript/subagentModel";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mounted: Array<{ root: Root; host: HTMLElement }> = [];
afterEach(() => {
  for (const { root, host } of mounted.splice(0)) {
    act(() => root.unmount());
    host.remove();
  }
});

function mount(phase: SubagentPhase, props: { canStop?: boolean; stopping?: boolean; onStop?: () => void } = {}) {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  act(() =>
    root.render(
      createElement(
        TooltipProvider,
        null,
        createElement(SubagentHeaderStatus, { phase, canStop: props.canStop ?? false, stopping: props.stopping ?? false, onStop: props.onStop ?? (() => {}) }),
      ),
    ),
  );
  mounted.push({ root, host });
  return host;
}

describe("canStopRun", () => {
  it("offers Stop only to a run that works, with the capability and a task id", () => {
    expect(canStopRun("running", "task-1", true)).toBe(true);
    expect(canStopRun("background", "task-1", true)).toBe(true);
    expect(canStopRun("running", "task-1", false)).toBe(false);
    expect(canStopRun("running", "", true)).toBe(false);
    for (const phase of ["finished", "failed", "stopped", "ended"] as const) expect(canStopRun(phase, "task-1", true)).toBe(false);
  });
});

describe("SubagentHeaderStatus", () => {
  it("shows an icon-only Stop button that stops the run once, and has no visible text", () => {
    const onStop = vi.fn();
    const host = mount("running", { canStop: true, onStop });
    const stop = host.querySelector('[data-part="subagent-stop"]') as HTMLButtonElement;
    expect(stop.getAttribute("aria-label")).toBe("Stop subagent");
    expect(host.textContent).toBe("");
    act(() => stop.click());
    expect(onStop).toHaveBeenCalledTimes(1);
  });

  it("disables Stop while the stop is pending", () => {
    const onStop = vi.fn();
    const host = mount("background", { canStop: true, stopping: true, onStop });
    const stop = host.querySelector('[data-part="subagent-stop"]') as HTMLButtonElement;
    act(() => stop.click());
    expect(onStop).not.toHaveBeenCalled();
  });

  it("has no Stop button without the capability or a task, and shows the status instead", () => {
    const host = mount("running", { canStop: false });
    expect(host.querySelector('[data-part="subagent-stop"]')).toBeNull();
    expect(host.querySelector('[data-part="subagent-status"]')?.getAttribute("aria-label")).toBe("Running");
  });

  it.each([
    ["finished", "Finished"],
    ["failed", "Failed"],
    ["stopped", "Stopped"],
    ["ended", "Ended"],
    ["background", "In background"],
  ] as const)("shows a %s run as an icon with the label %s and no text", (phase, label) => {
    const host = mount(phase);
    const status = host.querySelector('[data-part="subagent-status"]');
    expect(status?.getAttribute("aria-label")).toBe(label);
    expect(status?.getAttribute("data-phase")).toBe(phase);
    expect(status?.textContent).toBe("");
    expect(status?.querySelector("svg")).not.toBeNull();
  });
});
