import { describe, expect, it } from "vitest";
import { messageTime } from "./messageActionsModel";

describe("messageTime", () => {
  it("gives a short clock label and the full date for the tooltip", () => {
    expect(messageTime("2026-12-06T14:32:10Z", "en-US", "UTC")).toEqual({ label: "2:32 PM", full: "Dec 6, 2026, 2:32 PM" });
  });

  it("reads the same instant in another zone", () => {
    expect(messageTime("2026-12-06T14:32:10Z", "en-US", "Asia/Tokyo")?.label).toBe("11:32 PM");
  });

  it("shows no time when the host gave none or something unreadable", () => {
    expect(messageTime("", "en-US", "UTC")).toBeNull();
    expect(messageTime("yesterday", "en-US", "UTC")).toBeNull();
    expect(messageTime("2026-12-06T14:32:10", "en-US", "UTC")).toBeNull();
  });
});
