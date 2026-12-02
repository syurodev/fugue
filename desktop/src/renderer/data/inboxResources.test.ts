import { create, toBinary } from "@bufbuild/protobuf";
import { Code, ConnectError, createClient } from "@connectrpc/connect";
import { describe, expect, it } from "vitest";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { SecretScopeKind as ProtoScope, SecretMetaSchema, SecretService } from "../../gen/fugue/secrets/v1/secrets_pb";
import { VaultService, VaultStatusSchema } from "../../gen/fugue/vault/v1/vault_pb";
import { Vendor, VendorService, VendorSessionSchema } from "../../gen/fugue/vendors/v1/vendors_pb";
import { connectError } from "../rpc/errorDetails";
import { secretMetaFromProto, secretsForScope, sessionSummaryFromProto, toInboxResourceError, vaultStatusFromProto } from "./inboxResources";
import { startDataLayer } from "./testing/dataHarness";

describe("inboxResources RPCs and view models", () => {
  it("lists secrets from SecretService over the allowlisted worker transport and filters by workspace scope", async () => {
    const layer = await startDataLayer({
      secrets: {
        listSecrets: () => ({
          secrets: [
            create(SecretMetaSchema, { secretId: "sec-g", scopeKind: ProtoScope.GLOBAL, name: "OPENAI_API_KEY", description: "Global key" }),
            create(SecretMetaSchema, { secretId: "sec-w1", scopeKind: ProtoScope.WORKSPACE, scopeId: "ws-1", name: "STAGING_DB" }),
            create(SecretMetaSchema, { secretId: "sec-w2", scopeKind: ProtoScope.WORKSPACE, scopeId: "ws-2", name: "OTHER_DB" }),
          ],
        }),
      },
    });
    await layer.connected();

    const transport = layer.data.transport;
    expect(transport).toBeDefined();
    if (!transport) return;

    const client = createClient(SecretService, transport);
    const res = await client.listSecrets({});
    const vms = res.secrets.map(secretMetaFromProto);

    expect(vms).toEqual([
      { secretId: "sec-g", scopeKind: "global", scopeId: "", name: "OPENAI_API_KEY", description: "Global key" },
      { secretId: "sec-w1", scopeKind: "workspace", scopeId: "ws-1", name: "STAGING_DB", description: "" },
      { secretId: "sec-w2", scopeKind: "workspace", scopeId: "ws-2", name: "OTHER_DB", description: "" },
    ]);
    expect(secretsForScope(vms, "ws-1").map((s) => s.secretId)).toEqual(["sec-g", "sec-w1"]);
    expect(secretsForScope(vms, "").map((s) => s.secretId)).toEqual(["sec-g"]);
  });

  it("reads VaultService.getStatus and maps unlocked vs locked states", async () => {
    let state = "locked";
    const layer = await startDataLayer({
      vault: {
        getStatus: () => ({ status: create(VaultStatusSchema, { state, revision: 1n, incarnation: "inc-A" }) }),
      },
    });
    await layer.connected();

    const transport = layer.data.transport;
    if (!transport) throw new Error("expected transport");

    const client = createClient(VaultService, transport);
    const lockedRes = await client.getStatus({});
    expect(vaultStatusFromProto(lockedRes.status)).toEqual({ state: "locked", unlocked: false });

    state = "unlocked";
    const unlockedRes = await client.getStatus({});
    expect(vaultStatusFromProto(unlockedRes.status)).toEqual({ state: "unlocked", unlocked: true });
    expect(vaultStatusFromProto(undefined)).toEqual({ state: "unknown", unlocked: false });
  });

  it("reads VendorService.listSessions and maps session summaries", async () => {
    const layer = await startDataLayer({
      sessions: [
        create(VendorSessionSchema, {
          sessionId: "sess-1",
          workspaceId: "ws-1",
          vendor: Vendor.CLAUDE,
          model: "claude-sonnet-4",
        }),
        create(VendorSessionSchema, {
          sessionId: "sess-2",
          workspaceId: "ws-2",
          vendor: Vendor.CODEX,
          model: "gpt-5",
        }),
      ],
    });
    await layer.connected();

    const transport = layer.data.transport;
    if (!transport) throw new Error("expected transport");

    const client = createClient(VendorService, transport);
    const res = await client.listSessions({});
    expect(res.sessions.map(sessionSummaryFromProto)).toEqual([
      { sessionId: "sess-1", workspaceId: "ws-1", vendor: "claude", model: "claude-sonnet-4" },
      { sessionId: "sess-2", workspaceId: "ws-2", vendor: "codex", model: "gpt-5" },
    ]);
  });

  it("classifies RPC errors by public error detail code and Connect code without consulting message text", () => {
    const withPublicCode = (code: string, rpcCode: Code, misleadingMessage: string) =>
      connectError(misleadingMessage, rpcCode, [{ type: ErrorDetailSchema.typeName, value: toBinary(ErrorDetailSchema, create(ErrorDetailSchema, { code })) }]);

    expect(toInboxResourceError(withPublicCode("vault.locked", Code.FailedPrecondition, "server unavailable"))).toEqual({
      kind: "permission_denied",
      publicCode: "vault.locked",
    });
    expect(toInboxResourceError(withPublicCode("host.unavailable", Code.Internal, "permission denied"))).toEqual({
      kind: "unavailable",
      publicCode: "host.unavailable",
    });
    expect(toInboxResourceError(withPublicCode("custom.err", Code.Internal, "unimplemented"))).toEqual({
      kind: "failed",
      publicCode: "custom.err",
    });
    expect(toInboxResourceError(new ConnectError("permission denied text", Code.Unimplemented))).toEqual({
      kind: "unimplemented",
    });
    expect(toInboxResourceError(new ConnectError("anything", Code.Unavailable))).toEqual({
      kind: "unavailable",
    });
  });

  it("surfaces RPC errors from FakeHost rather than silently falling back to empty lists", async () => {
    const layer = await startDataLayer({
      secrets: {
        listSecrets: () => {
          throw new ConnectError("not implemented", Code.Unimplemented);
        },
      },
      vault: {
        getStatus: () => {
          throw connectError("vault locked", Code.FailedPrecondition, [
            {
              type: ErrorDetailSchema.typeName,
              value: toBinary(ErrorDetailSchema, create(ErrorDetailSchema, { code: "vault.locked" })),
            },
          ]);
        },
      },
    });
    await layer.connected();

    const secretClient = createClient(SecretService, layer.data.transport);
    await expect(secretClient.listSecrets({})).rejects.toThrow();

    const vaultClient = createClient(VaultService, layer.data.transport);
    try {
      await vaultClient.getStatus({});
      expect.unreachable("expected vault.getStatus to reject");
    } catch (error) {
      expect(toInboxResourceError(error)).toEqual({ kind: "permission_denied", publicCode: "vault.locked" });
    }
  });
});
