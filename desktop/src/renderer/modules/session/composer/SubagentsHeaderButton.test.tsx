// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "../../../../kit";
import type { SubagentHeaderSummary, SubagentRun } from "../transcript/subagentSlotModel";
import { SubagentsHeaderButton } from "./SubagentsHeaderButton";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mounted: Array<{ root: Root; host: HTMLElement }> = [];

function run(id: string, over: Partial<SubagentRun> = {}): SubagentRun {
  return { id, title: `Task ${id}`, phase: "ended", danger: false, ...over } as SubagentRun;
}

function mount(summary: SubagentHeaderSummary, runs: readonly SubagentRun[], onOpen = () => {}): HTMLElement {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => {
    root.render(
      <TooltipProvider>
        <SubagentsHeaderButton summary={summary} runs={runs} onOpen={onOpen} />
      </TooltipProvider>,
    );
  });
  mounted.push({ root, host });
  return host;
}

afterEach(() => {
  while (mounted.length > 0) {
    const entry = mounted.pop();
    if (!entry) break;
    act(() => entry.root.unmount());
    entry.host.remove();
  }
});

describe("SubagentsHeaderButton", () => {
  it("shows an avatar group with the overflow circle and no readable text but the count", () => {
    const runs = [run("a", { phase: "running" }), run("b"), run("c", { danger: true }), run("d"), run("e")];
    const host = mount({ total: 5, activeCount: 1, headline: "Task a", primaryRun: runs[0] }, runs);
    const button = host.querySelector('[data-part="composer-subagents-button"]') as HTMLButtonElement;
    expect(button.getAttribute("aria-label")).toBe("1 running subagent, 5 total. Open subagents");
    expect(button.hasAttribute("title")).toBe(false);
    expect(button.querySelectorAll('[data-slot="avatar"]')).toHaveLength(3);
    expect(button.querySelector('[data-slot="avatar-group-count"]')?.textContent).toBe("+2");
    expect(button.querySelectorAll('[data-slot="avatar-badge"]')).toHaveLength(2);
    expect(button.querySelector('[data-slot="avatar-group"]')?.getAttribute("aria-hidden")).toBe("true");
    expect(button.textContent).not.toContain("Subagent");
    expect(button.textContent).not.toContain("Task a");
  });

  it("has no text inside the button when there is no overflow", () => {
    const runs = [run("a"), run("b")];
    const host = mount({ total: 2, activeCount: 0, headline: "Task b", primaryRun: runs[0] }, runs);
    const button = host.querySelector("button") as HTMLButtonElement;
    expect(button.getAttribute("aria-label")).toBe("2 subagents. Open subagents");
    expect(button.querySelector('[data-slot="avatar-group-count"]')).toBeNull();
    expect(button.textContent?.replace(/[A-Z]/g, "")).toBe("");
  });

  it("calls onOpen on click", () => {
    const onOpen = vi.fn();
    const host = mount({ total: 1, activeCount: 0, headline: "Task a" }, [run("a")], onOpen);
    act(() => {
      (host.querySelector("button") as HTMLButtonElement).click();
    });
    expect(onOpen).toHaveBeenCalledTimes(1);
  });

  it("renders nothing at total 0", () => {
    const host = mount({ total: 0, activeCount: 0, headline: "" }, []);
    expect(host.querySelector("button")).toBeNull();
  });
});
