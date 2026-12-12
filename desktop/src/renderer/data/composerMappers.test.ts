import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import {
  AuthenticateSessionMcpResponseSchema,
  CapabilitySchema,
  GetContextUsageResponseSchema,
  GetSessionMcpStatusResponseSchema,
  ListCommandsResponseSchema,
  VendorSessionSchema,
} from "../../gen/fugue/vendors/v1/vendors_pb";
import {
  capabilityFromProto,
  commandsFromProto,
  contextUsageFromProto,
  mcpAuthResultFromProto,
  mcpServersFromProto,
  vendorSessionFromProto,
} from "./composerMappers";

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

describe("vendorSessionFromProto (FUG-215)", () => {
  it("carries the vendor's title, and reads a session with none as untitled", () => {
    expect(vendorSessionFromProto(create(VendorSessionSchema, { sessionId: "s1", title: "Bloom filter false positives" })).title).toBe(
      "Bloom filter false positives",
    );
    expect(vendorSessionFromProto(create(VendorSessionSchema, { sessionId: "s2" })).title).toBe("");
  });
});

describe("commandsFromProto", () => {
  it("flattens the groups, drops a leading slash and keeps the host's order and availability", () => {
    const res = create(ListCommandsResponseSchema, {
      commandsRevision: 9n,
      groups: [
        { name: "vendor", vendorCommands: [{ name: "compact", description: "Free up context" }, { name: "/swarm" }] },
        { name: "fugue", fugueCommands: [{ name: "/fugue:team", available: false, owner: "F11.2" }] },
      ],
    });
    expect(commandsFromProto(res)).toEqual({
      revision: 9,
      vendor: [
        { name: "compact", description: "Free up context" },
        { name: "swarm", description: "" },
      ],
      fugue: [{ name: "fugue:team", available: false }],
    });
  });
});

describe("FUG-197 mappers", () => {
  it("maps capability flags for live controls", () => {
    const cap = capabilityFromProto(
      create(CapabilitySchema, {
        liveModelSwitch: true,
        contextUsage: true,
        liveMcpControl: true,
        backgroundTaskControl: true,
      }),
    );
    expect(cap.liveModelSwitch).toBe(true);
    expect(cap.contextUsage).toBe(true);
    expect(cap.liveMcpControl).toBe(true);
    expect(cap.backgroundTaskControl).toBe(true);
  });

  it("maps subagent parent item id and event count on VendorSession", () => {
    const vm = vendorSessionFromProto(
      create(VendorSessionSchema, {
        sessionId: "s1",
        subagentParentItemId: "item-task-1",
        subagentEvents: 7,
      }),
    );
    expect(vm.subagentParentItemId).toBe("item-task-1");
    expect(vm.subagentEvents).toBe(7);
  });

  it("maps the count of background agents on VendorSession", () => {
    expect(vendorSessionFromProto(create(VendorSessionSchema, { sessionId: "s1", backgroundAgents: 2 })).backgroundAgents).toBe(2);
  });

  it("maps context usage and categories", () => {
    const vm = contextUsageFromProto(
      create(GetContextUsageResponseSchema, {
        model: "claude-sonnet-4-6",
        usedTokens: 84000n,
        windowTokens: 200000n,
        percentage: 42,
        categories: [{ name: "Messages", tokens: 48000n, deferred: false }],
        autoCompactEnabled: true,
        autoCompactAt: 160000n,
      }),
    );
    expect(vm).toEqual({
      model: "claude-sonnet-4-6",
      usedTokens: 84000,
      windowTokens: 200000,
      percentage: 42,
      categories: [{ name: "Messages", tokens: 48000, deferred: false }],
      autoCompactEnabled: true,
      autoCompactAt: 160000,
    });
  });

  it("maps MCP server statuses and auth result", () => {
    const servers = mcpServersFromProto(
      create(GetSessionMcpStatusResponseSchema, {
        servers: [
          { name: "filesystem", status: "connected" },
          { name: "github", status: "needs-auth" },
        ],
      }),
    );
    expect(servers).toEqual([
      { name: "filesystem", status: "connected" },
      { name: "github", status: "needs-auth" },
    ]);
    const auth = mcpAuthResultFromProto(create(AuthenticateSessionMcpResponseSchema, { authUrl: "https://example.com/auth", callbackExpected: true }));
    expect(auth).toEqual({ authUrl: "https://example.com/auth", callbackExpected: true });
  });
});
