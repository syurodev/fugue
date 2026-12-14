// @vitest-environment happy-dom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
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
const bash = (id: string, status: string, meta: Record<string, string> = {}) =>
  item({
    id,
    kind: "tool_call",
    sequence: 1,
    meta: { tool: "Bash", status, taskId: "task-1", ...meta },
    view: { input: JSON.stringify({ command: `cmd-${id}` }) },
  });

let mounted: { root: Root; host: HTMLElement } | undefined;
function mount(subagent: boolean, items = [bash("a", "succeeded"), bash("b", "running")]) {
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
            items.map((it) => createElement(ToolRow, { key: it.id, item: it, subagent })),
          ),
        ),
      ),
    ),
  );
  mounted = { root, host };
  return host;
}
afterEach(() => {
  if (mounted) {
    act(() => mounted?.root.unmount());
    mounted.host.remove();
    mounted = undefined;
  }
});

const rows = (host: HTMLElement) => [...host.querySelectorAll<HTMLElement>('[data-part="tool-row"]')];
const spins = (row: HTMLElement | undefined) => (row?.querySelector('[data-slot="trace-icon"] svg')?.getAttribute("class") ?? "").includes("animate-spin");

describe("the running row in the subagent Events list", () => {
  it("marks running rows only, with a spinner in place of the verb icon", () => {
    const r = rows(mount(true));
    expect(r.map((x) => x.getAttribute("data-step-running"))).toEqual([null, "true"]);
    expect(spins(r[1])).toBe(true);
    expect(spins(r[0])).toBe(false);
  });

  it("finds a row that waits for approval, without the running wash or spinner", () => {
    const r = rows(mount(true, [bash("w", "waiting", { requestKind: "approval" })]));
    expect(r[0]?.getAttribute("data-step-running")).toBe("true");
    expect(r[0]?.getAttribute("data-state")).toBe("waiting");
    expect(spins(r[0])).toBe(false);
    expect(r[0]?.className).not.toContain("bg-selected-wash");
  });

  it("leaves the main transcript's rows alone", () => {
    const host = mount(false);
    expect(host.querySelector("[data-step-running]")).toBeNull();
    expect(host.querySelector('[data-part="tool-row"] [class*="animate-spin"]')).toBeNull();
  });
});
