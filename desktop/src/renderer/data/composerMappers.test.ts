import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { ListCommandsResponseSchema, VendorSessionSchema } from "../../gen/fugue/vendors/v1/vendors_pb";
import { commandsFromProto, vendorSessionFromProto } from "./composerMappers";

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

describe("vendorSessionFromProto (FUG-167)", () => {
  it("carries the live activity and the thinking tokens as a number", () => {
    const vm = vendorSessionFromProto(create(VendorSessionSchema, { sessionId: "s1", state: "running", activity: "requesting", activityThinkingTokens: 256n }));
    expect(vm.activity).toBe("requesting");
    expect(vm.activityThinkingTokens).toBe(256);
  });

  it("reads a session with no live turn as idle", () => {
    const vm = vendorSessionFromProto(create(VendorSessionSchema, { sessionId: "s2", state: "ready" }));
    expect(vm.activity).toBe("");
    expect(vm.activityThinkingTokens).toBe(0);
  });
});

describe("commandsFromProto", () => {
  it("flattens the groups, drops a leading slash and keeps the host's order, availability and owner", () => {
    const res = create(ListCommandsResponseSchema, {
      commandsRevision: 9n,
      groups: [
        { name: "vendor", vendorCommands: [{ name: "compact" }, { name: "/swarm" }] },
        { name: "fugue", fugueCommands: [{ name: "/fugue:team", available: false, owner: "F11.2" }] },
      ],
    });
    expect(commandsFromProto(res)).toEqual({
      revision: 9,
      vendor: ["compact", "swarm"],
      fugue: [{ name: "fugue:team", available: false, owner: "F11.2" }],
    });
  });
});
