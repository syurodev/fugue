// @vitest-environment happy-dom

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { jumpToRunningStep } from "./subagentJump";
import { item } from "./transcript/fixtures";
import { ToolRow } from "./transcript/rows/ToolRow";
import { SessionContext } from "./transcript/SessionContext";

vi.mock("../../data", async (importOriginal) => {
  const real = await importOriginal<typeof import("../../data")>();
  const idle = { isPending: false, mutate: () => {} };
  return { ...real, useStopSessionTask: () => idle, useBackgroundSessionTask: () => idle };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ctx = { sessionId: "s", vendor: "claude", workspaceId: "w", rootName: "r", openInbox: () => {}, liveTokens: null, subagentActivity: null };
const bash = (id: string, status: string) =>
  item({ id, kind: "tool_call", sequence: 1, meta: { tool: "Bash", status, taskId: "task-1" }, view: { input: JSON.stringify({ command: `cmd-${id}` }) } });

let mounted: { root: Root; host: HTMLElement } | undefined;
const scroll = vi.fn();

function mount(subagent: boolean) {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  act(() =>
    root.render(
      createElement(
        QueryClientProvider,
        { client: new QueryClient() },
        createElement(
          SessionContext,
          { value: ctx },
          createElement(
            "div",
            null,
            [bash("a", "succeeded"), bash("b", "running"), bash("c", "running")].map((it) => createElement(ToolRow, { key: it.id, item: it, subagent })),
          ),
        ),
      ),
    ),
  );
  mounted = { root, host };
  return host;
}

beforeEach(() => {
  vi.useFakeTimers();
  scroll.mockReset();
  Element.prototype.scrollIntoView = scroll;
  globalThis.matchMedia = ((q: string) => ({ matches: false, media: q })) as unknown as typeof matchMedia;
});
afterEach(() => {
  if (mounted) {
    act(() => mounted?.root.unmount());
    mounted.host.remove();
    mounted = undefined;
  }
  vi.useRealTimers();
});

describe("the running row in the subagent Events list", () => {
  it("marks running rows only, with a spinner in place of the verb icon, and leaves the main transcript's rows alone", () => {
    const host = mount(true);
    const rows = [...host.querySelectorAll<HTMLElement>('[data-part="tool-row"]')];
    expect(rows.map((r) => r.getAttribute("data-step-running"))).toEqual([null, "true", "true"]);
    expect(rows[1]?.querySelector('[data-slot="trace-icon"] svg')?.getAttribute("class")).toContain("animate-spin");
    expect(rows[0]?.querySelector('[data-slot="trace-icon"] svg')?.getAttribute("class")).not.toContain("animate-spin");
    act(() => mounted?.root.unmount());
    mounted?.host.remove();
    const main = mount(false);
    expect(main.querySelector("[data-step-running]")).toBeNull();
    expect(main.querySelector('[data-part="tool-row"] [class*="animate-spin"]')).toBeNull();
  });

  it("Jump to step scrolls to the newest running row and flashes it, then lets go", () => {
    const host = mount(true);
    expect(jumpToRunningStep(host)).toBe(true);
    const newest = host.querySelectorAll('[data-part="tool-row"]')[2] as HTMLElement;
    expect(scroll.mock.instances[0]).toBe(newest);
    expect(scroll).toHaveBeenCalledWith({ block: "center", behavior: "smooth" });
    expect(newest.getAttribute("data-flash")).toBe("true");
    act(() => vi.advanceTimersByTime(1300));
    expect(newest.hasAttribute("data-flash")).toBe(false);
  });

  it("under reduced motion scrolls instantly and does not flash", () => {
    globalThis.matchMedia = ((q: string) => ({ matches: true, media: q })) as unknown as typeof matchMedia;
    const host = mount(true);
    expect(jumpToRunningStep(host)).toBe(true);
    expect(scroll).toHaveBeenCalledWith({ block: "center", behavior: "auto" });
    expect(host.querySelector("[data-flash]")).toBeNull();
  });

  it("does nothing when no step runs", () => {
    const host = document.createElement("div");
    expect(jumpToRunningStep(host)).toBe(false);
    expect(jumpToRunningStep(null)).toBe(false);
    expect(scroll).not.toHaveBeenCalled();
  });
});
