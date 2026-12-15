// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it } from "vitest";
import { Tooltip, TooltipProvider } from "./Tooltip";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mounted: Array<{ root: Root; host: HTMLElement }> = [];
afterEach(() => {
  for (const { root, host } of mounted.splice(0)) {
    act(() => root.unmount());
    host.remove();
  }
});

async function hover(disabled: boolean | undefined): Promise<boolean> {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  mounted.push({ root, host });
  act(() => {
    root.render(
      <TooltipProvider delay={0}>
        <Tooltip content="Kind name" disabled={disabled}>
          <button type="button" data-testid="t">
            x
          </button>
        </Tooltip>
      </TooltipProvider>,
    );
  });
  const trigger = host.querySelector<HTMLElement>('[data-testid="t"]');
  if (!trigger) throw new Error("no trigger");
  await act(async () => {
    trigger.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    trigger.dispatchEvent(new MouseEvent("mouseenter", { bubbles: true }));
    trigger.dispatchEvent(new PointerEvent("pointerenter", { bubbles: true, pointerType: "mouse" }));
    trigger.focus();
    await new Promise((r) => setTimeout(r, 50));
  });
  return document.body.textContent?.includes("Kind name") ?? false;
}

describe("Tooltip disabled", () => {
  it("opens by default and stays closed while disabled", async () => {
    expect(await hover(undefined)).toBe(true);
    expect(await hover(true)).toBe(false);
  });
});
