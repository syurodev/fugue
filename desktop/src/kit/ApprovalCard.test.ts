import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ApprovalCard, ApprovalFullInput } from "./ApprovalCard";
import { parseApprovalDetail } from "./ApprovalDetail";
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
    expect(open).toContain("Timeout");
    expect(open).toContain("9000");
  });
});

describe("parseApprovalDetail (FUG-199)", () => {
  it("labels a tool input as rows with the command first and env as KEY=value lines", () => {
    const rows = parseApprovalDetail('{"cwd":"/srv","env":{"A":"1","B":"two"},"command":"make deploy"}');
    expect(rows?.map((r) => [r.label, r.value, r.mono])).toEqual([
      ["Command", "make deploy", true],
      ["Working dir", "/srv", true],
      ["Env", "A=1\nB=two", true],
    ]);
  });

  it("pretty-prints nested values, humanises unknown keys and shows scalars as text", () => {
    const rows = parseApprovalDetail('{"old_string":"a","edits":[1],"replace_all":true}');
    expect(rows?.map((r) => [r.label, r.value])).toEqual([
      ["Old string", "a"],
      ["Edits", "[\n  1\n]"],
      ["Replace all", "true"],
    ]);
  });

  it("returns undefined for text that is not a non-empty JSON object", () => {
    for (const raw of ["", "ls -la", "[1,2]", "42", "null", "{}", '{"command":']) {
      expect(parseApprovalDetail(raw), raw).toBeUndefined();
    }
  });

  it("renders the open full input as rows", () => {
    const open = renderToStaticMarkup(createElement(ApprovalFullInput, { input: RAW, open: true, onToggle: () => undefined }));
    expect(open).toContain('data-part="approval-detail-rows"');
    expect(open).toContain("Command");
    expect(open).toContain("git push origin main");
  });
});
