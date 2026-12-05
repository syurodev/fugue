import { describe, expect, it } from "vitest";
import type { PendingInteractionVM } from "../../../../data";
import { pendingApprovalViewProps } from "./pendingApprovalProps";

function request(overrides: Partial<PendingInteractionVM>): PendingInteractionVM {
  return {
    requestId: "req-1",
    incarnation: "inc-A",
    sessionId: "sess-1",
    tool: "Bash",
    kind: "confirm",
    risk: "",
    envTag: "",
    summary: "Bash: ls",
    detail: "",
    body: "",
    offeredOutcomes: ["answered", "denied"],
    options: [],
    grantScopeLabel: "",
    questions: [],
    ...overrides,
  };
}

describe("pendingApprovalViewProps", () => {
  it("leaves the risk empty instead of falling back to medium", () => {
    expect(pendingApprovalViewProps(request({ risk: "" })).risk).toBeUndefined();
    expect(pendingApprovalViewProps(request({ risk: "unknown" })).risk).toBeUndefined();
    expect(pendingApprovalViewProps(request({ risk: "destructive" })).risk).toBe("high");
  });

  it("shows a Bash command as shell with the raw input behind it", () => {
    const detail = '{"command":"git push origin main","timeout":9000}';
    expect(pendingApprovalViewProps(request({ detail }))).toMatchObject({
      toolName: "Bash",
      commandPreview: "git push origin main",
      fullInput: detail,
      hiddenFieldCount: 1,
      language: "sh",
    });
  });

  it("shows an Edit file path as text and counts the hidden fields", () => {
    const detail = '{"file_path":"/w/a.ts","old_string":"a","new_string":"b"}';
    expect(pendingApprovalViewProps(request({ tool: "Edit", detail }))).toMatchObject({
      toolName: "Edit",
      commandPreview: "/w/a.ts",
      fullInput: detail,
      hiddenFieldCount: 2,
      language: "text",
    });
  });

  it("shows other JSON input whole", () => {
    const detail = '{"pattern":"TODO"}';
    expect(pendingApprovalViewProps(request({ tool: "Grep", detail }))).toMatchObject({
      commandPreview: detail,
      fullInput: undefined,
      hiddenFieldCount: 0,
      language: "json",
    });
  });
});
