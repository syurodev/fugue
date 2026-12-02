// The vault and secret store reads and writes (FUG-146). Passphrases, recovery
// keys and secret values travel as bytes and are zeroed as soon as the call
// settles; nothing here logs, caches or returns a plaintext secret, and the
// host never sends one back except the recovery key of a setup, once.

import { type Client, Code, ConnectError } from "@connectrpc/connect";
import { SecretScopeKind as ProtoScope, type SecretMeta, type SecretService } from "../../gen/fugue/secrets/v1/secrets_pb";
import type { VaultService, VaultStatus } from "../../gen/fugue/vault/v1/vault_pb";
import { publicCodeOf, retryAfterSecondsOf } from "../rpc/errorDetails";
import type { SecretScopeKind } from "./inboxResources";

/** The host's vault states; `unknown` is what the client holds when it could not read one. */
export type VaultPhase = "not_configured" | "locked" | "unlocked" | "unknown";

export interface VaultStateVM {
  readonly phase: VaultPhase;
  readonly retryAfterSeconds: number;
}

export interface StoredSecretVM {
  readonly secretId: string;
  readonly scopeKind: SecretScopeKind;
  readonly scopeId: string;
  readonly name: string;
  readonly description: string;
  /** Epoch milliseconds, 0 when the host sent none. */
  readonly updatedAtMs: number;
}

export interface PutSecretInput {
  readonly scopeKind: SecretScopeKind;
  readonly scopeId: string;
  readonly name: string;
  readonly description: string;
  readonly value: string;
}

export type VaultFailureKind = "invalid_passphrase" | "rate_limited" | "not_configured" | "already_configured" | "locked" | "unavailable" | "busy" | "failed";

/** A failed vault or secret call. Carries a kind and a delay, never the host's free text. */
export class VaultFailure extends Error {
  readonly kind: VaultFailureKind;
  readonly retryAfterSeconds: number;
  constructor(kind: VaultFailureKind, retryAfterSeconds = 0) {
    super(kind);
    this.name = "VaultFailure";
    this.kind = kind;
    this.retryAfterSeconds = retryAfterSeconds;
  }
}

const PHASES: ReadonlySet<string> = new Set(["not_configured", "locked", "unlocked"]);

export function vaultStateFromProto(status: VaultStatus | undefined): VaultStateVM {
  const state = status?.state ?? "";
  return { phase: PHASES.has(state) ? (state as VaultPhase) : "unknown", retryAfterSeconds: Number(status?.retryAfterSeconds ?? 0n) };
}

export function storedSecretFromProto(meta: SecretMeta): StoredSecretVM {
  const at = meta.updatedAt;
  return {
    secretId: meta.secretId,
    scopeKind: meta.scopeKind === ProtoScope.WORKSPACE ? "workspace" : "global",
    scopeId: meta.scopeId,
    name: meta.name,
    description: meta.description,
    updatedAtMs: at ? Number(at.seconds) * 1000 + Math.floor(at.nanos / 1e6) : 0,
  };
}

/** Classifies a failure by the host's public code and Connect code only. */
export function classifyVaultError(error: unknown): VaultFailure {
  const failure = ConnectError.from(error);
  switch (publicCodeOf(failure)) {
    case "vault.invalid_passphrase":
      return new VaultFailure("invalid_passphrase");
    case "vault.rate_limited":
      return new VaultFailure("rate_limited", retryAfterSecondsOf(failure));
    case "vault.not_configured":
      return new VaultFailure("not_configured");
    case "vault.already_configured":
      return new VaultFailure("already_configured");
    case "vault.locked":
      return new VaultFailure("locked");
    case "host.unavailable":
      return new VaultFailure("unavailable");
  }
  if (failure.code === Code.Unavailable || failure.code === Code.DeadlineExceeded) return new VaultFailure("unavailable");
  return new VaultFailure("failed");
}

/** Anything thrown into a vault screen becomes a typed failure; a foreign error reads as `failed`. */
export function asVaultFailure(error: unknown): VaultFailure {
  return error instanceof VaultFailure ? error : new VaultFailure("failed");
}

const encoder = new TextEncoder();

/** Runs `call` with the text as bytes and zeroes the bytes whatever happens. */
async function withBytes<T>(text: string, call: (bytes: Uint8Array<ArrayBuffer>) => Promise<T>): Promise<T> {
  const bytes = encoder.encode(text);
  try {
    return await call(bytes);
  } catch (error) {
    throw classifyVaultError(error);
  } finally {
    bytes.fill(0);
  }
}

async function plain<T>(call: () => Promise<T>): Promise<T> {
  try {
    return await call();
  } catch (error) {
    throw classifyVaultError(error);
  }
}

export interface VaultActions {
  getStatus(): Promise<VaultStateVM>;
  /** Creates the vault. The recovery key comes back as bytes the caller zeroes after the user confirmed it. */
  setup(passphrase: string): Promise<{ readonly state: VaultStateVM; readonly recoveryKey: Uint8Array }>;
  unlock(passphrase: string): Promise<VaultStateVM>;
  unlockWithRecovery(recoveryKey: string): Promise<VaultStateVM>;
  lock(): Promise<VaultStateVM>;
  listSecrets(): Promise<readonly StoredSecretVM[]>;
  putSecret(input: PutSecretInput): Promise<StoredSecretVM>;
  deleteSecret(secretId: string): Promise<void>;
}

interface Deps {
  readonly vault: Client<typeof VaultService>;
  readonly secrets: Client<typeof SecretService>;
}

export function createVaultActions({ vault, secrets }: Deps): VaultActions {
  return {
    getStatus: () => plain(async () => vaultStateFromProto((await vault.getStatus({})).status)),
    setup: (passphrase) =>
      withBytes(passphrase, async (bytes) => {
        const res = await vault.setup({ passphrase: bytes });
        return { state: vaultStateFromProto(res.status), recoveryKey: res.recoveryKey };
      }),
    unlock: (passphrase) => withBytes(passphrase, async (bytes) => vaultStateFromProto((await vault.unlock({ passphrase: bytes })).status)),
    unlockWithRecovery: (key) => withBytes(key, async (bytes) => vaultStateFromProto((await vault.unlockWithRecovery({ recoveryKey: bytes })).status)),
    lock: () => plain(async () => vaultStateFromProto((await vault.lock({})).status)),
    listSecrets: () => plain(async () => (await secrets.listSecrets({})).secrets.map(storedSecretFromProto)),
    putSecret: (input) =>
      withBytes(input.value, async (bytes) => {
        const res = await secrets.putSecret({
          commandId: crypto.randomUUID(),
          scopeKind: input.scopeKind === "workspace" ? ProtoScope.WORKSPACE : ProtoScope.GLOBAL,
          scopeId: input.scopeKind === "workspace" ? input.scopeId : "",
          name: input.name,
          description: input.description,
          value: bytes,
        });
        if (!res.secret) throw new VaultFailure("failed");
        return storedSecretFromProto(res.secret);
      }),
    async deleteSecret(secretId) {
      await plain(() => secrets.deleteSecret({ commandId: crypto.randomUUID(), secretId }));
    },
  };
}
