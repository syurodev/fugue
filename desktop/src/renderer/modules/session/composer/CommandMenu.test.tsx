// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it } from "vitest";
import { TooltipProvider } from "../../../../kit";
import { CommandMenu } from "./CommandMenu";
import type { CommandMenuGroup } from "./commandMenuModel";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mounted: Array<{ root: Root; host: HTMLElement }> = [];

function mount(groups: readonly CommandMenuGroup[]): HTMLElement {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => {
    root.render(
      <TooltipProvider>
        <CommandMenu id="menu" note="" groups={groups} activeKey={undefined} optionId={(key) => `opt-${key}`} onHover={() => {}} onPick={() => {}} />
      </TooltipProvider>,
    );
  });
  mounted.push({ root, host });
  return host;
}

afterEach(() => {
  while (mounted.length > 0) {
    const entry = mounted.pop();
    if (!entry) continue;
    act(() => entry.root.unmount());
    entry.host.remove();
  }
});

const item = (name: string, description: string, extra: { disabled?: boolean; reason?: string } = {}) => ({
  key: `vendor:${name}`,
  group: "vendor" as const,
  name,
  description,
  disabled: extra.disabled ?? false,
  reason: extra.reason ?? "",
});

describe("CommandMenu description", () => {
  it("shows the description after the name, muted and on one truncated line", () => {
    const host = mount([{ id: "vendor", label: "Commands", items: [item("swarm", "(Preview & Quota Heavy) Run a swarm")] }]);
    const row = host.querySelector('[role="option"]') as HTMLElement;
    const [name, description] = Array.from(row.querySelectorAll("span"));
    expect(name?.textContent).toBe("/swarm");
    expect(description?.textContent).toBe("(Preview & Quota Heavy) Run a swarm");
    expect(description?.className).toContain("truncate");
    expect(description?.className).toContain("text-fg-muted");
    expect(description?.className).toContain("text-right");
    // The row keeps one fixed height whatever the text, so the menu never jumps.
    expect(row.className).toContain("h-[var(--row-height)]");
    expect(row.className).not.toContain("min-h-");
  });

  it("renders vendor text as plain text, never as markup", () => {
    const host = mount([{ id: "vendor", label: "Commands", items: [item("x", '<img src=x onerror="1"> **bold**')] }]);
    expect(host.querySelector("img")).toBeNull();
    expect(host.querySelector("strong")).toBeNull();
    expect(host.querySelector('[role="option"]')?.textContent).toContain('<img src=x onerror="1"> **bold**');
  });

  it("leaves a row without a description as a name alone", () => {
    const host = mount([{ id: "vendor", label: "Commands", items: [item("init", "")] }]);
    expect(Array.from(host.querySelectorAll('[role="option"] span')).map((s) => s.textContent)).toEqual(["/init"]);
  });

  it("keeps the host's reason on a disabled row after the name", () => {
    const host = mount([{ id: "fugue", label: "Fugue", items: [item("fugue:team", "", { disabled: true, reason: "Not available yet" })] }]);
    const row = host.querySelector('[role="option"]') as HTMLElement;
    expect(row.getAttribute("aria-disabled")).toBe("true");
    expect(row.textContent).toBe("/fugue:teamNot available yet");
  });

  it("includes the description in the option's text, so the highlighted row is announced with it", () => {
    const host = mount([{ id: "vendor", label: "Commands", items: [item("compact", "Free up context")] }]);
    expect(host.querySelector('[role="option"]')?.textContent).toBe("/compactFree up context");
  });
});
