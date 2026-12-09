import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import type { VendorSessionVM } from "./composerTypes";
import { queryKeys } from "./queryKeys";
import { patchSessionActivity } from "./sessionActivity";

const session = (sessionId: string, over: Partial<VendorSessionVM> = {}): VendorSessionVM =>
  ({
    sessionId,
    state: "running",
    activity: "",
    activityThinkingTokens: 0,
    subagentParentItemId: "",
    subagentEvents: 0,
    backgroundAgents: 0,
    ...over,
  }) as VendorSessionVM;

describe("patchSessionActivity", () => {
  it("sets the activity of the named session only", () => {
    const list = [session("a"), session("b")];
    const next = patchSessionActivity(list, "b", "requesting", 42);
    expect(next?.map((s) => [s.sessionId, s.activity, s.activityThinkingTokens])).toEqual([
      ["a", "", 0],
      ["b", "requesting", 42],
    ]);
    expect(next?.[0]).toBe(list[0]);
  });

  it("returns the same list for an unknown session, an empty cache or no change", () => {
    const list = [session("a", { activity: "queued" })];
    expect(patchSessionActivity(list, "zzz", "requesting", 1)).toBe(list);
    expect(patchSessionActivity(undefined, "a", "requesting", 1)).toBeUndefined();
    expect(patchSessionActivity(list, "a", "queued", 0)).toBe(list);
  });

  it("updates the cached session list without a read", () => {
    const client = new QueryClient();
    const listSessions = vi.fn();
    client.setQueryData(queryKeys.vendorSessions, [session("a")]);
    for (let i = 1; i <= 5; i++) {
      client.setQueryData<readonly VendorSessionVM[]>(queryKeys.vendorSessions, (old) => patchSessionActivity(old, "a", "requesting", i * 100));
    }
    expect(listSessions).not.toHaveBeenCalled();
    expect(client.getQueryData<readonly VendorSessionVM[]>(queryKeys.vendorSessions)?.[0]).toMatchObject({
      activity: "requesting",
      activityThinkingTokens: 500,
    });
    expect(client.getQueryState(queryKeys.vendorSessions)?.isInvalidated).toBe(false);
  });

  it("patches the count of background agents and leaves the list alone when it is the same", () => {
    const list = [session("a")];
    const next = patchSessionActivity(list, "a", "", 0, "", 0, 2);
    expect(next?.[0]).toMatchObject({ backgroundAgents: 2 });
    expect(patchSessionActivity(next, "a", "", 0, "", 0, 2)).toBe(next);
  });

  it("patches subagentParentItemId and subagentEvents", () => {
    const list = [session("a")];
    const next = patchSessionActivity(list, "a", "running", 0, "task-item-1", 4);
    expect(next?.[0]).toMatchObject({ subagentParentItemId: "task-item-1", subagentEvents: 4 });
    expect(patchSessionActivity(next, "a", "running", 0, "task-item-1", 4)).toBe(next);
  });
});
