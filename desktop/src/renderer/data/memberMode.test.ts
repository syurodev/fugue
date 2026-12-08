import { describe, expect, it } from "vitest";
import { memberMode, memberModeLine } from "./memberMode";

const CLAUDE_MODES = ["default", "acceptEdits", "plan", "auto", "dontAsk"];
const base = { permission: "write", leadApproval: "auto", leadPermission: "auto", vendorModes: CLAUDE_MODES };

describe("memberMode (FUG-233)", () => {
  it("gives a write member the lead's approval and native mode", () => {
    expect(memberMode(base)).toEqual({ approval: "auto", native: "auto", source: "inherited" });
    expect(memberMode({ ...base, leadApproval: "ask", leadPermission: "default" })).toEqual({ approval: "ask", native: "default", source: "inherited" });
    expect(memberMode({ ...base, leadApproval: "full" }).approval).toBe("full");
  });

  it("keeps a read member in plan whatever the lead runs", () => {
    expect(memberMode({ ...base, permission: "read" })).toEqual({ approval: "plan", native: "", source: "read-only" });
    expect(memberMode({ ...base, permission: "" }).approval).toBe("plan");
  });

  it("falls back to the role default when the lead's mode is unknown", () => {
    expect(memberMode({ ...base, leadApproval: "", leadPermission: "" })).toEqual({ approval: "ask", native: "", source: "default" });
  });

  it("does not make a writer plan because the lead plans", () => {
    expect(memberMode({ ...base, leadApproval: "plan", leadPermission: "plan" })).toEqual({ approval: "ask", native: "", source: "default" });
    expect(memberMode({ ...base, leadPermission: "plan" }).native).toBe("");
  });

  it("drops a native mode the member's vendor does not allow, or whose vendor is not known yet", () => {
    expect(memberMode({ ...base, leadPermission: "on-request/workspace-write" }).native).toBe("");
    expect(memberMode({ ...base, vendorModes: [] }).native).toBe("");
  });

  it("words the line for the card", () => {
    expect(memberModeLine(memberMode(base))).toBe("Mode: Auto (from the lead)");
    expect(memberModeLine(memberMode({ ...base, permission: "read" }))).toBe("Mode: Plan (read-only) (a read role never writes)");
    expect(memberModeLine(memberMode({ ...base, leadApproval: "" }))).toBe("Mode: Ask (the role's default)");
  });
});
