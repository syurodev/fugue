import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ApprovalCard, ApprovalFullInput } from "./ApprovalCard";
import { TooltipProvider } from "./Tooltip";

const RAW = '{"command":"git push origin main","timeout":9000}';

function render(props: Parameters<typeof ApprovalCard>[0]) {
  return renderToStaticMarkup(createElement(TooltipProvider, null, createElement(ApprovalCard, props)));
}

describe("ApprovalCard relayed vendor approval", () => {
  it("shows the vendor tool badge and the clean preview, with the raw input behind Show full", () => {
    const html = render({ toolName: "Bash", summary: "Bash: git push origin main", commandPreview: "git push origin main", fullInput: RAW });
    expect(html).toContain("Bash");
    expect(html).toContain("git push origin main");
    expect(html).toContain("Show full");
    expect(html).not.toContain("timeout");
  });

  it("does not invent a risk badge when the request carries none", () => {
    const html = render({ toolName: "Bash", summary: "s", commandPreview: "ls" });
    expect(html).not.toContain("risk");
  });

  it("names the fields the preview hides on the toggle", () => {
    const toggle = (hiddenFieldCount: number) =>
      renderToStaticMarkup(createElement(ApprovalFullInput, { input: RAW, open: false, onToggle: () => undefined, hiddenFieldCount }));
    expect(toggle(0)).toContain("Show full<");
    expect(toggle(1)).toContain("Show full (+1 field)");
    expect(toggle(2)).toContain("Show full (+2 fields)");
  });

  it("reveals the complete raw input when opened", () => {
    const closed = renderToStaticMarkup(createElement(ApprovalFullInput, { input: RAW, open: false, onToggle: () => undefined }));
    const open = renderToStaticMarkup(createElement(ApprovalFullInput, { input: RAW, open: true, onToggle: () => undefined }));
    expect(closed).not.toContain("timeout");
    expect(open).toContain("Hide full");
    expect(open).toContain("timeout");
  });
});
