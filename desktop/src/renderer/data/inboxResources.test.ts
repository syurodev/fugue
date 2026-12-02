import { create } from "@bufbuild/protobuf";
import { createClient } from "@connectrpc/connect";
import { describe, expect, it } from "vitest";
import { SecretScopeKind as ProtoScope, SecretMetaSchema, SecretService } from "../../gen/fugue/secrets/v1/secrets_pb";
import { VaultService, VaultStatusSchema } from "../../gen/fugue/vault/v1/vault_pb";
import { Vendor, VendorService, VendorSessionSchema } from "../../gen/fugue/vendors/v1/vendors_pb";
import { secretMetaFromProto, secretsForScope, sessionSummaryFromProto, vaultStatusFromProto } from "./inboxResources";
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
});
