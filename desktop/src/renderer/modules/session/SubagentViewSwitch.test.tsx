// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it } from "vitest";
import { type SubagentView, SubagentViewSwitch } from "./SubagentViewSwitch";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mounted: Array<{ root: Root; host: HTMLElement }> = [];
afterEach(() => {
  for (const { root, host } of mounted.splice(0)) {
    act(() => root.unmount());
    host.remove();
  }
});

function mount(value: SubagentView, onChange: (v: SubagentView) => void) {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  act(() => root.render(createElement(SubagentViewSwitch, { value, onChange })));
  mounted.push({ root, host });
  return host;
}

const button = (host: HTMLElement, name: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === name) as HTMLButtonElement;

describe("SubagentViewSwitch", () => {
  it("is a labelled group with Events pressed when the view is events", () => {
    const host = mount("events", () => {});
    expect(host.querySelector('[role="group"]')?.getAttribute("aria-label")).toBe("Subagent view");
    expect(button(host, "Events").getAttribute("aria-pressed")).toBe("true");
    expect(button(host, "Transcript").getAttribute("aria-pressed")).toBe("false");
  });

  it("reports the other view when it is pressed, and nothing when the pressed one is pressed again", () => {
    const seen: SubagentView[] = [];
    const host = mount("events", (v) => seen.push(v));
    act(() => button(host, "Transcript").click());
    expect(seen).toEqual(["transcript"]);
    act(() => button(host, "Events").click());
    expect(seen).toEqual(["transcript"]);
  });

  it("shows the Transcript as pressed when it is the view", () => {
    const host = mount("transcript", () => {});
    expect(button(host, "Transcript").getAttribute("aria-pressed")).toBe("true");
  });
});
