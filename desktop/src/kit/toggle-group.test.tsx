// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it } from "vitest";
import { ToggleGroup, ToggleGroupItem } from "./toggle-group";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function mount(orientation: "horizontal" | "vertical") {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  act(() =>
    root.render(
      createElement(
        ToggleGroup,
        { spacing: 0, variant: "outline", orientation },
        createElement(ToggleGroupItem, { value: "a" }, "A"),
        createElement(ToggleGroupItem, { value: "b" }, "B"),
      ),
    ),
  );
  return { host, unmount: () => act(() => root.unmount()) };
}

describe("ToggleGroup orientation", () => {
  it("emits data-orientation, which the selectors key on, and keeps the joined-corner rules on the items", () => {
    const { host, unmount } = mount("horizontal");
    const group = host.querySelector('[data-slot="toggle-group"]');
    expect(group?.getAttribute("data-orientation")).toBe("horizontal");
    const item = host.querySelector('[data-slot="toggle-group-item"]')?.className ?? "";
    expect(item).toContain("group-data-[orientation=horizontal]/toggle-group:data-[spacing=0]:first:rounded-l-lg");
    expect(item).toContain("group-data-[orientation=horizontal]/toggle-group:data-[spacing=0]:last:rounded-r-lg");
    expect(item).not.toMatch(/group-data-(horizontal|vertical)/);
    unmount();
  });

  it("stacks a vertical group by the same attribute", () => {
    const { host, unmount } = mount("vertical");
    const group = host.querySelector('[data-slot="toggle-group"]');
    expect(group?.getAttribute("data-orientation")).toBe("vertical");
    expect(group?.className).toContain("data-[orientation=vertical]:flex-col");
    unmount();
  });
});
