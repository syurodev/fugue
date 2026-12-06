import { describe, expect, it } from "vitest";
import { failureCodeText } from "./teamText";

describe("failureCodeText", () => {
  it("names the known failure codes in plain English", () => {
    expect(failureCodeText("stopped_by_user")).toBe("Stopped by user");
    expect(failureCodeText("cancelled_by_delegator")).toBe("Cancelled by delegator");
    expect(failureCodeText("tests_failed")).toBe("Tests failed");
    expect(failureCodeText("vendor_error")).toBe("Vendor error");
  });

  it("humanizes an unknown code instead of showing it raw, and keeps empty empty", () => {
    expect(failureCodeText("flaky_vendor")).toBe("Flaky vendor");
    expect(failureCodeText("account_unavailable")).toBe("Account unavailable");
    expect(failureCodeText("")).toBe("");
  });
});
