import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { VendorSessionSchema } from "../../gen/fugue/vendors/v1/vendors_pb";
import { vendorSessionFromProto } from "./composerMappers";

describe("vendorSessionFromProto (FUG-170)", () => {
  it("carries the close reason and the resumable flag the host computed", () => {
    const vm = vendorSessionFromProto(create(VendorSessionSchema, { sessionId: "s1", state: "closed", closeReason: "vendor_exit", resumable: true }));
    expect(vm.closeReason).toBe("vendor_exit");
    expect(vm.resumable).toBe(true);
  });

  it("reads a host that sets neither as not resumable with no reason", () => {
    const vm = vendorSessionFromProto(create(VendorSessionSchema, { sessionId: "s2", state: "ready" }));
    expect(vm.closeReason).toBe("");
    expect(vm.resumable).toBe(false);
  });
});
