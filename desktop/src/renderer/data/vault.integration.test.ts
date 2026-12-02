import { create } from "@bufbuild/protobuf";
import { timestampFromMs } from "@bufbuild/protobuf/wkt";
import { Code, ConnectError } from "@connectrpc/connect";
import { describe, expect, it, vi } from "vitest";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import {
  type DeleteSecretRequest,
  type PutSecretRequest,
  PutSecretResponseSchema,
  SecretMetaSchema,
  SecretScopeKind,
} from "../../gen/fugue/secrets/v1/secrets_pb";
import { VaultStatusSchema } from "../../gen/fugue/vault/v1/vault_pb";
import { hostError } from "../../testing/fakeHost";
import { until } from "../../testing/harness";
import { queryKeys } from "./queryKeys";
import { eventMessage, snapshotMessage, startDataLayer } from "./testing/dataHarness";
import { createVaultActions, VaultFailure } from "./vaultActions";

const status = (state: string, extra: { retryAfterSeconds?: bigint } = {}) => ({
  status: create(VaultStatusSchema, { state, revision: 1n, incarnation: "inc-A", ...extra }),
});
const text = (bytes: Uint8Array) => new TextDecoder().decode(bytes);
const detail = (code: string, rpc: Code) => hostError("raw host text that must not reach the screen", rpc, code);

describe("vault and secret store over the fake host", () => {
  it("sets up, unlocks, unlocks with the recovery key and locks, sending the secret as bytes and mapping the status", async () => {
    const seen: string[] = [];
    const layer = await startDataLayer({
      vault: {
        setup: (req) => {
          seen.push(`setup:${text(req.passphrase)}`);
          return { status: status("unlocked").status, recoveryKey: new TextEncoder().encode("RECOVERY-KEY-1") };
        },
        unlock: (req) => {
          seen.push(`unlock:${text(req.passphrase)}`);
          return status("unlocked");
        },
        unlockWithRecovery: (req) => {
          seen.push(`recovery:${text(req.recoveryKey)}`);
          return status("unlocked");
        },
        lock: () => status("locked"),
        getStatus: () => status("not_configured"),
      },
    });
    await layer.connected();
    const vault = layer.data.vault;

    expect(await vault.getStatus()).toEqual({ phase: "not_configured", retryAfterSeconds: 0 });
    const setup = await vault.setup("a long passphrase");
    expect(setup.state.phase).toBe("unlocked");
    expect(text(setup.recoveryKey)).toBe("RECOVERY-KEY-1");
    expect((await vault.unlock("a long passphrase")).phase).toBe("unlocked");
    expect((await vault.unlockWithRecovery("RECOVERY-KEY-1")).phase).toBe("unlocked");
    expect((await vault.lock()).phase).toBe("locked");
    expect(seen).toEqual(["setup:a long passphrase", "unlock:a long passphrase", "recovery:RECOVERY-KEY-1"]);
  });

  it("classifies vault failures by public code, keeping the retry delay and dropping the host's text", async () => {
    const layer = await startDataLayer({
      vault: {
        unlock: () => {
          throw detail("vault.invalid_passphrase", Code.PermissionDenied);
        },
        unlockWithRecovery: () => {
          throw new ConnectError("message text that carries 99s and must be ignored", Code.ResourceExhausted, undefined, [
            { desc: ErrorDetailSchema, value: { code: "vault.rate_limited", retryAfterSeconds: 30n } },
          ]);
        },
        setup: () => {
          throw detail("vault.already_configured", Code.FailedPrecondition);
        },
        getStatus: () => {
          throw detail("host.unavailable", Code.Unavailable);
        },
      },
    });
    await layer.connected();
    const vault = layer.data.vault;

    await expect(vault.unlock("wrong wrong")).rejects.toMatchObject({ kind: "invalid_passphrase", message: "invalid_passphrase" });
    await expect(vault.unlockWithRecovery("x")).rejects.toMatchObject({ kind: "rate_limited", retryAfterSeconds: 30 });
    await expect(vault.setup("long enough")).rejects.toMatchObject({ kind: "already_configured" });
    await expect(vault.getStatus()).rejects.toBeInstanceOf(VaultFailure);
    await expect(vault.getStatus()).rejects.toMatchObject({ kind: "unavailable" });
  });

  it("lists secret metadata and sends put and delete with command ids; the host never returns a value", async () => {
    const puts: PutSecretRequest[] = [];
    const deletes: DeleteSecretRequest[] = [];
    const meta = (id: string, scope: SecretScopeKind, name: string) =>
      create(SecretMetaSchema, {
        secretId: id,
        scopeKind: scope,
        scopeId: scope === SecretScopeKind.WORKSPACE ? "ws-1" : "",
        name,
        description: "d",
        updatedAt: timestampFromMs(1_700_000_000_000),
      });
    const layer = await startDataLayer({
      secrets: {
        listSecrets: () => ({ secrets: [meta("g", SecretScopeKind.GLOBAL, "KEY"), meta("w", SecretScopeKind.WORKSPACE, "DB")] }),
        putSecret: (req) => {
          puts.push(req);
          return create(PutSecretResponseSchema, { secret: meta("n", req.scopeKind, req.name) });
        },
        deleteSecret: (req) => {
          deletes.push(req);
          return { deleted: true };
        },
      },
    });
    await layer.connected();
    const vault = layer.data.vault;

    const listed = await vault.listSecrets();
    expect(listed).toEqual([
      { secretId: "g", scopeKind: "global", scopeId: "", name: "KEY", description: "d", updatedAtMs: 1_700_000_000_000 },
      { secretId: "w", scopeKind: "workspace", scopeId: "ws-1", name: "DB", description: "d", updatedAtMs: 1_700_000_000_000 },
    ]);
    expect(JSON.stringify(listed)).not.toContain("value");

    await vault.putSecret({ scopeKind: "workspace", scopeId: "ws-1", name: "DB", description: "d", value: "s3cret-value" });
    await vault.putSecret({ scopeKind: "global", scopeId: "ignored-for-global", name: "KEY", description: "", value: "other" });
    await vault.deleteSecret("w");
    expect(puts.map((p) => [p.scopeKind, p.scopeId, p.name, text(p.value)])).toEqual([
      [SecretScopeKind.WORKSPACE, "ws-1", "DB", "s3cret-value"],
      [SecretScopeKind.GLOBAL, "", "KEY", "other"],
    ]);
    expect(new Set([...puts.map((p) => p.commandId), ...deletes.map((d) => d.commandId)]).size).toBe(3);
    expect(deletes[0]?.secretId).toBe("w");
  });

  it("refuses a secret mutation while the vault is locked by relaying the host's refusal as a typed failure", async () => {
    const layer = await startDataLayer({
      secrets: {
        putSecret: () => {
          throw detail("vault.locked", Code.FailedPrecondition);
        },
      },
    });
    await layer.connected();
    await expect(layer.data.vault.putSecret({ scopeKind: "global", scopeId: "", name: "K", description: "", value: "v" })).rejects.toMatchObject({
      kind: "locked",
    });
  });

  it("zeroes the passphrase, recovery key and secret value bytes once the call settles, on success and failure", async () => {
    const held: Uint8Array[] = [];
    const ok = { status: create(VaultStatusSchema, { state: "unlocked" }), recoveryKey: new Uint8Array() };
    const keep = (bytes: Uint8Array) => {
      held.push(bytes);
    };
    // Stub clients: the bytes the real client would hand to the transport are the ones kept here.
    const actions = createVaultActions({
      vault: {
        setup: async (req: { passphrase: Uint8Array }) => {
          keep(req.passphrase);
          return ok;
        },
        unlock: async (req: { passphrase: Uint8Array }) => {
          keep(req.passphrase);
          throw new Error("boom");
        },
        unlockWithRecovery: async (req: { recoveryKey: Uint8Array }) => {
          keep(req.recoveryKey);
          return ok;
        },
      } as never,
      secrets: {
        putSecret: async (req: { value: Uint8Array }) => {
          keep(req.value);
          throw new Error("boom");
        },
      } as never,
    });
    await actions.setup("passphrase-1");
    await actions.unlockWithRecovery("recovery-1");
    await expect(actions.unlock("passphrase-2")).rejects.toBeInstanceOf(VaultFailure);
    await expect(actions.putSecret({ scopeKind: "global", scopeId: "", name: "K", description: "", value: "value-1" })).rejects.toBeInstanceOf(VaultFailure);
    expect(held).toHaveLength(4);
    for (const bytes of held) expect(bytes.every((b) => b === 0)).toBe(true);
  });

  it("marks the vault and secret reads stale on the first snapshot and on every later event of their topics", async () => {
    const layer = await startDataLayer({}, (request) =>
      request.topic === "vault"
        ? [snapshotMessage(1, "inc-A", new TextEncoder().encode('{"state":"locked"}'))]
        : request.topic === "secrets"
          ? [snapshotMessage(1, "inc-A", new Uint8Array())]
          : [],
    );
    const spy = vi.spyOn(layer.data.queryClient, "invalidateQueries");
    const invalidations = (key: readonly string[]) => spy.mock.calls.filter(([filters]) => JSON.stringify(filters?.queryKey) === JSON.stringify(key)).length;
    await layer.connected();

    await until(() => invalidations(queryKeys.vaultStatus) >= 1 && invalidations(queryKeys.secrets) >= 1);
    const vaultBefore = invalidations(queryKeys.vaultStatus);
    layer.feeds.push("vault", eventMessage(2, "vault.changed", new TextEncoder().encode('{"state":"unlocked"}')));
    await until(() => invalidations(queryKeys.vaultStatus) > vaultBefore);

    const secretsBefore = invalidations(queryKeys.secrets);
    layer.feeds.push("secrets", eventMessage(2, "secret.put", new Uint8Array()));
    await until(() => invalidations(queryKeys.secrets) > secretsBefore);
    // The inbox's own copies follow the same topics.
    expect(invalidations(["inbox", "vault-status"])).toBeGreaterThan(0);
    expect(invalidations(["inbox", "secrets"])).toBeGreaterThan(0);
  });
});
