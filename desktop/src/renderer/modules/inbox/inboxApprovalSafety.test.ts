import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { TooltipProvider } from "../../../kit";
import type { PendingInteractionVM } from "../../data";
import { InboxCard } from "./InboxCard";
import { confirmButtonVariants, isHighRiskConfirm } from "./inboxHelpers";

function makeVM(overrides: Partial<PendingInteractionVM> = {}): PendingInteractionVM {
  return {
    requestId: "req-1",
    incarnation: "inc-A",
    sessionId: "sess-1",
    tool: "bash",
    kind: "confirm",
    risk: "destructive",
    envTag: "prod",
    summary: "Run database migration",
    detail: "",
    body: "",
    offeredOutcomes: ["allowed_once", "allowed_session", "denied"],
    options: [],
    grantScopeLabel: "",
    questions: [],
    ...overrides,
  };
}

function renderCard(item: PendingInteractionVM): string {
  return renderToStaticMarkup(
    createElement(
      TooltipProvider,
      null,
      createElement(InboxCard, {
        item,
        secrets: [],
        vaultUnlocked: true,
        onSelect: () => undefined,
        onOpenSession: () => undefined,
        onSubmit: () => undefined,
      }),
    ),
  );
}

/** The opening tag of the button whose label is `label`. */
function buttonTag(html: string, label: string): string {
  const at = html.indexOf(`${label}</span></button>`);
  expect(at, `button ${label}`).toBeGreaterThan(-1);
  return html.slice(html.lastIndexOf("<button", at), at);
}

const SOLID_PRIMARY = "bg-action";

describe("Inbox approval CTA safety (FUG-199)", () => {
  it("classes destructive risk and any env tag but dev as high risk", () => {
    expect(isHighRiskConfirm({ risk: "destructive", envTag: "dev" })).toBe(true);
    expect(isHighRiskConfirm({ risk: "read", envTag: "prod" })).toBe(true);
    expect(isHighRiskConfirm({ risk: "write", envTag: "mystery" })).toBe(true);
    expect(isHighRiskConfirm({ risk: "write", envTag: "dev" })).toBe(false);
    expect(isHighRiskConfirm({ risk: "", envTag: "" })).toBe(false);
  });

  it("never makes Allow for session the solid primary button on destructive or prod requests", () => {
    for (const overrides of [
      { risk: "destructive", envTag: "prod" },
      { risk: "destructive", envTag: "" },
      { risk: "write", envTag: "prod" },
    ]) {
      expect(confirmButtonVariants(makeVM(overrides)).allowSession, JSON.stringify(overrides)).not.toBe("primary");
      const html = renderCard(makeVM(overrides));
      expect(buttonTag(html, "Allow for session")).not.toContain(SOLID_PRIMARY);
      expect(buttonTag(html, "Allow once")).not.toContain(SOLID_PRIMARY);
      expect(html).toContain("Deny");
    }
  });

  it("keeps Allow for session as the primary button on a low-risk dev request", () => {
    const html = renderCard(makeVM({ risk: "write", envTag: "dev" }));
    expect(buttonTag(html, "Allow for session")).toContain(SOLID_PRIMARY);
    expect(buttonTag(html, "Allow once")).not.toContain(SOLID_PRIMARY);
  });

  it("folds env tag and risk into one header pill and keeps the kind out of the pills", () => {
    const html = renderCard(makeVM());
    expect(html).toContain("prod · destructive");
    expect(html).toContain('data-part="approval-kind">confirm<');
  });

  it("shows a JSON full detail as labelled rows and raw text when it is not JSON", () => {
    const rows = renderCard(makeVM({ detail: '{"cwd":"/srv/app","env":{"NODE_ENV":"production"},"mode":"x"}' }));
    expect(rows).toContain('data-part="approval-detail-rows"');
    expect(rows).toContain("Working dir");
    expect(rows).toContain("/srv/app");
    expect(rows).toContain("NODE_ENV=production");

    const raw = renderCard(makeVM({ detail: "not json at all {" }));
    expect(raw).not.toContain('data-part="approval-detail-rows"');
    expect(raw).toContain("not json at all {");
  });
});
