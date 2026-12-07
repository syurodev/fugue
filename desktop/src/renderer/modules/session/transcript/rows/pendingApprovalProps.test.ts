import { describe, expect, it } from "vitest";
import type { PendingInteractionVM } from "../../../../data";
import { approvalQuickActions, pendingApprovalViewProps } from "./pendingApprovalProps";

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

describe("approvalQuickActions", () => {
  const native = ["allowed_once", "allowed_session", "denied"];

  it("dispatches the outcomes a native confirm offers", () => {
    const actions = approvalQuickActions(request({ offeredOutcomes: native }));
    expect(actions.allowOnce).toEqual({ outcome: "allowed_once" });
    expect(actions.allowSession).toEqual({ outcome: "allowed_session" });
    expect(actions.deny).toEqual({ outcome: "denied" });
  });

  it("offers only what the request offers", () => {
    const actions = approvalQuickActions(request({ offeredOutcomes: ["allowed_once"] }));
    expect(actions.allowOnce).toEqual({ outcome: "allowed_once" });
    expect(actions.allowSession).toBeUndefined();
    expect(actions.deny).toBeUndefined();
  });

  it("answers a relayed vendor approval with its allow option", () => {
    const actions = approvalQuickActions(request({ offeredOutcomes: ["answered", "denied"], options: [{ id: "allow", label: "Allow" }] as never }));
    expect(actions.allowOnce).toEqual({ outcome: "answered", optionId: "allow" });
    expect(actions.allowSession).toBeUndefined();
  });

  it("never makes Allow for session primary on a destructive or prod request", () => {
    for (const risky of [{ risk: "destructive" }, { risk: "external" }, { envTag: "prod" }, { envTag: "unknown-tag" }]) {
      const actions = approvalQuickActions(request({ offeredOutcomes: native, ...risky }));
      expect(actions.allowSessionVariant).toBe("bordered");
      expect(actions.allowOnceVariant).toBe("secondary");
    }
  });

  it("lets Allow for session lead only on a calm request that offers it", () => {
    expect(approvalQuickActions(request({ offeredOutcomes: native, risk: "write", envTag: "dev" })).allowSessionVariant).toBe("primary");
    expect(approvalQuickActions(request({ offeredOutcomes: ["allowed_once", "denied"], risk: "write" })).allowOnceVariant).toBe("primary");
  });
});

describe("pendingApprovalViewProps worker label (FUG-184)", () => {
  const id = "3f2a9c1e-7b64-4d08-9e15-a0c2b7d4e6f1";

  it("labels a relayed request raised by a vendor worker with the uuid8 only", () => {
    expect(pendingApprovalViewProps(request({ workerId: id })).worker).toEqual({ label: "agy worker 3f2a9c1e", title: `agy worker ${id}` });
  });

  it("has no label for a coordinator request or a malformed id", () => {
    expect(pendingApprovalViewProps(request({ workerId: "" })).worker).toBeUndefined();
    expect(pendingApprovalViewProps(request({ workerId: "not-a-uuid" })).worker).toBeUndefined();
  });
});
