import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { AccountSchema, QuotaWindowSchema } from "../../gen/fugue/accounts/v1/accounts_pb";
import { Vendor } from "../../gen/fugue/vendors/v1/vendors_pb";
import { accountFromJson, accountFromProto } from "./accountsMappers";
import { applyAccountsSnapshot, applyQuotaAccountChanged, EMPTY_ACCOUNTS } from "./accountsModel";

// FUG-128: an agy window carries the vendor's group and label next to its stable name,
// through the RPC proto, the `quota` topic JSON and the reducers.
describe("quota window group and label (FUG-128)", () => {
  const expected = { name: "g1_b2", utilization: 0.72, resetsAt: "2026-12-12T21:00:00Z", status: "allowed", group: "Gemini Models", label: "5h" };

  it("maps group and label from the proto account", () => {
    const acc = accountFromProto(
      create(AccountSchema, {
        vendor: Vendor.AGY,
        quotaKnown: true,
        windows: [create(QuotaWindowSchema, expected)],
      }),
    );
    expect(acc.windows).toEqual([expected]);
  });

  it("maps group and label from the topic JSON and defaults both to empty for a vendor that does not group", () => {
    const acc = accountFromJson({
      vendor: "agy",
      quota_known: true,
      windows: [
        { name: "g1_b2", utilization: 0.72, resets_at: "2026-12-12T21:00:00Z", status: "allowed", group: "Gemini Models", label: "5h" },
        { name: "five_hour", utilization: 0.1 },
      ],
    });
    expect(acc.windows[0]).toEqual(expected);
    expect(acc.windows[1]).toMatchObject({ name: "five_hour", group: "", label: "" });
  });

  it("keeps group and label through a snapshot and an incremental update", () => {
    const agy = accountFromJson({ vendor: "agy", quota_known: true, windows: [{ ...expected, resets_at: expected.resetsAt }] });
    let state = applyAccountsSnapshot(EMPTY_ACCOUNTS, "inc-1", [agy]);
    expect(state.accounts.agy?.windows[0]).toMatchObject({ group: "Gemini Models", label: "5h" });
    state = applyQuotaAccountChanged(
      state,
      accountFromJson({ vendor: "agy", quota_known: true, windows: [{ name: "g2_b1", group: "Claude and GPT models", label: "7d" }] }),
    );
    expect(state.accounts.agy?.windows).toEqual([{ name: "g2_b1", utilization: 0, resetsAt: "", status: "", group: "Claude and GPT models", label: "7d" }]);
  });
});
