import { describe, expect, it } from "vitest";
import { DraftSendError } from "../../../data";
import { failureText } from "./failureText";

const error = (code: string): DraftSendError => new DraftSendError(code, "raw host detail", undefined);

describe("failureText (FUG-191)", () => {
  it("maps each workspace start refusal to its own fix", () => {
    expect(failureText(error("workspace.not_found"))).toBe("This workspace no longer exists. Pick another workspace in the Workspace chip, then send again.");
    expect(failureText(error("workspace.config_invalid"))).toBe("This workspace's configuration is invalid. Fix it in Workspace settings, then send again.");
    expect(failureText(error("workspace.root_invalid"))).toBe(
      "The selected source folder is not part of this workspace. Pick one of its folders in the Workspace chip, then send again.",
    );
    expect(failureText(error("workspace.root_missing"))).toBe(
      "The selected source folder is missing on disk. Add a source folder in Workspace settings, then send again.",
    );
  });

  it("maps the vendor's profile and mode refusals to their own fix", () => {
    expect(failureText(error("vendor.invalid_profile"))).toBe(
      "The vendor rejected this draft's model or effort. Pick them again in the Model chip, then send again.",
    );
    expect(failureText(error("vendor.invalid_mode"))).toBe(
      "This permission mode is not allowed for the vendor. Pick another in the Permission chip, then send again.",
    );
  });

  it("keeps the connection wording only for a host that is not reachable", () => {
    expect(failureText(error("host.unavailable"))).toBe("The host is not reachable.");
  });

  it("does not blame the connection when an unmapped refusal comes back", () => {
    const text = failureText(error("vendor.unsupported"));
    expect(text).toBe("The host refused this request. Check the draft's settings, then try again.");
    expect(text).not.toContain("connection");
  });
});
