import { describe, expect, it } from "vitest";
import { pendingFromJson, pendingFromProto } from "./mappers";
import { workerLabel } from "./workerLabel";

const ID = "3f2a9c1e-7b64-4d08-9e15-a0c2b7d4e6f1";

describe("workerLabel", () => {
  it("shows only the first 8 characters and keeps the full id for the tooltip", () => {
    expect(workerLabel(ID)).toEqual({ label: "agy worker 3f2a9c1e", title: `agy worker ${ID}` });
  });

  it("lowers an upper case id", () => {
    expect(workerLabel(ID.toUpperCase())?.label).toBe("agy worker 3f2a9c1e");
  });

  it.each(["", undefined, "not-a-uuid", "3f2a9c1e", `${ID}:call-1`, `x${ID}`, "zf2a9c1e-7b64-4d08-9e15-a0c2b7d4e6f1"])("gives no label for %j", (value) => {
    expect(workerLabel(value)).toBeUndefined();
  });

  it("never renders more than the uuid8 in the label", () => {
    expect(workerLabel(ID)?.label).not.toContain("7b64");
  });
});

describe("worker id mapping", () => {
  it("carries the worker id from the JSON interaction topic and defaults to empty", () => {
    expect(pendingFromJson({ request_id: "r", worker_id: ID }).workerId).toBe(ID);
    expect(pendingFromJson({ request_id: "r" }).workerId).toBe("");
  });

  it("carries the worker id from the proto pending request", () => {
    const r = { requestId: "r", workerId: ID, options: [], questions: [], offeredOutcomes: [] } as unknown as Parameters<typeof pendingFromProto>[0];
    expect(pendingFromProto(r).workerId).toBe(ID);
  });
});
