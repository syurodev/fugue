import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { TooltipProvider } from "../../kit";
import { WorkspaceNewSessionButton } from "./WorkspaceNewSessionButton";

const WORKSPACE = { id: "ws1", name: "fugue" };

function render(block: string | null): string {
  return renderToStaticMarkup(
    createElement(
      TooltipProvider,
      null,
      createElement(WorkspaceNewSessionButton, { workspace: WORKSPACE, useNewSessionBlock: () => block, onNewSession: () => undefined }),
    ),
  );
}

describe("workspace row quick new session button (FUG-122)", () => {
  it("is an enabled button named after the workspace when the workspace has a root", () => {
    const html = render(null);
    expect(html).toContain('aria-label="New session in fugue"');
    expect(html).toContain('aria-disabled="false"');
  });

  it("is disabled, but still focusable, when the workspace has no root", () => {
    const html = render("fugue has no source folder.");
    expect(html).toContain('aria-label="New session in fugue, unavailable"');
    expect(html).toContain('aria-disabled="true"');
    expect(html).not.toMatch(/\sdisabled(=|\s|>)/);
  });
});
