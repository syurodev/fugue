// Reads and writes for SSH configurations (fugue.ssh.v1, FUG-287). Every call is classified into an SshFailure and
// every answer is mapped to a view model, so a view never sees a proto message. A passphrase or password travels
// as bytes and is zeroed as soon as the call settles; nothing here logs, caches or returns one. Test streams its
// steps to a callback and ends with the result; a failed step is a result, not a failure.

import type { Client } from "@connectrpc/connect";
import {
  SshAuth as ProtoAuth,
  SshHop as ProtoHop,
  SshSaveMode as ProtoSaveMode,
  SshScopeKind as ProtoScope,
  SshStep as ProtoStep,
  SshStepStatus as ProtoStepStatus,
  type SshConfig,
  type SshConfigService,
  type SshTestStep,
} from "../../gen/fugue/ssh/v1/ssh_pb";
import {
  classifySshError,
  type SshAuthVM,
  type SshConfigVM,
  type SshDeleteVM,
  type SshHopVM,
  type SshImportVM,
  type SshListVM,
  type SshSaveModeVM,
  type SshScopeVM,
  type SshStepName,
  type SshStepStatusVM,
  type SshStepVM,
  type SshTestResultVM,
} from "./sshTypes";

const AUTH_FROM: Readonly<Partial<Record<ProtoAuth, SshAuthVM>>> = {
  [ProtoAuth.KEY_FILE]: "key_file",
  [ProtoAuth.AGENT]: "agent",
  [ProtoAuth.PASSWORD]: "password",
};
const AUTH_TO: Readonly<Record<SshAuthVM, ProtoAuth>> = { key_file: ProtoAuth.KEY_FILE, agent: ProtoAuth.AGENT, password: ProtoAuth.PASSWORD };

const SAVE_FROM: Readonly<Partial<Record<ProtoSaveMode, SshSaveModeVM>>> = {
  [ProtoSaveMode.FOREVER]: "forever",
  [ProtoSaveMode.UNTIL_RESTART]: "until_restart",
  [ProtoSaveMode.NEVER]: "never",
};
const SAVE_TO: Readonly<Record<SshSaveModeVM, ProtoSaveMode>> = {
  forever: ProtoSaveMode.FOREVER,
  until_restart: ProtoSaveMode.UNTIL_RESTART,
  never: ProtoSaveMode.NEVER,
};

const STEP_FROM: Readonly<Partial<Record<ProtoStep, SshStepName>>> = {
  [ProtoStep.DNS]: "dns",
  [ProtoStep.TCP]: "tcp",
  [ProtoStep.HANDSHAKE]: "handshake",
  [ProtoStep.HOST_KEY]: "host_key",
  [ProtoStep.AUTH]: "auth",
  [ProtoStep.JUMP]: "jump",
  [ProtoStep.CHANNEL]: "channel",
};
const STATUS_FROM: Readonly<Partial<Record<ProtoStepStatus, SshStepStatusVM>>> = {
  [ProtoStepStatus.RUNNING]: "running",
  [ProtoStepStatus.OK]: "ok",
  [ProtoStepStatus.FAILED]: "failed",
};

export function sshConfigFromProto(c: SshConfig): SshConfigVM {
  const at = c.updatedAt;
  const scope: SshScopeVM = c.scopeKind === ProtoScope.WORKSPACE ? "workspace" : "global";
  return {
    id: c.id,
    name: c.name,
    host: c.host,
    port: c.port,
    user: c.user,
    // A locked vault sends no auth: a key file is the form's default and nothing is shown from it.
    auth: AUTH_FROM[c.auth] ?? "key_file",
    keyPath: c.keyPath,
    saveMode: SAVE_FROM[c.saveMode] ?? "forever",
    proxyJumpId: c.proxyJumpId,
    trustedHostKeys: c.trustedHostKeys,
    scope,
    workspaceId: c.workspaceId,
    hasSecret: c.hasSecret,
    updatedAtMs: at ? Number(at.seconds) * 1000 + Math.floor(at.nanos / 1e6) : 0,
  };
}

export function sshStepFromProto(s: SshTestStep): SshStepVM | null {
  const step = STEP_FROM[s.step];
  const status = STATUS_FROM[s.status];
  if (!step || !status) return null;
  const hop: SshHopVM = s.hop === ProtoHop.JUMP ? "jump" : "target";
  return { step, hop, status, errorCode: s.errorCode, fingerprint: s.fingerprint, knownFingerprints: s.knownFingerprints };
}

/** What Save sends. `secret` is the passphrase or password, empty for none; it is never stored by this layer. */
export interface SaveSshInput {
  /** Empty creates a configuration. */
  readonly id: string;
  readonly name: string;
  readonly host: string;
  readonly port: number;
  readonly user: string;
  readonly auth: SshAuthVM;
  readonly keyPath: string;
  readonly saveMode: SshSaveModeVM;
  readonly proxyJumpId: string;
  readonly scope: SshScopeVM;
  readonly workspaceId: string;
  readonly secret: string;
  readonly clearSecret: boolean;
}

export interface SshActions {
  list(workspaceId: string): Promise<SshListVM>;
  save(input: SaveSshInput): Promise<SshConfigVM>;
  /** Without `confirm` a configuration with users is kept and the users come back. */
  remove(id: string, workspaceId: string, confirm: boolean): Promise<SshDeleteVM>;
  duplicate(id: string, workspaceId: string): Promise<SshConfigVM>;
  importCandidates(): Promise<SshImportVM>;
  /** Runs one test; `onStep` hears each step change as it happens. Resolves with the result; rejects with an SshFailure. */
  test(id: string, workspaceId: string, onStep: (step: SshStepVM) => void, signal?: AbortSignal): Promise<SshTestResultVM>;
  trustHostKey(id: string, workspaceId: string, fingerprint: string): Promise<SshConfigVM>;
  /** Hands the passphrase or password of a save mode "never" configuration to its next attempt, which consumes it. */
  provideSecret(id: string, workspaceId: string, secret: string): Promise<void>;
}

const encoder = new TextEncoder();

/** Runs `call` with the text as bytes and zeroes the bytes whatever happens. */
async function withBytes<T>(text: string, call: (bytes: Uint8Array<ArrayBuffer>) => Promise<T>): Promise<T> {
  const bytes = encoder.encode(text);
  try {
    return await call(bytes);
  } catch (error) {
    throw classifySshError(error);
  } finally {
    bytes.fill(0);
  }
}

async function plain<T>(call: () => Promise<T>): Promise<T> {
  try {
    return await call();
  } catch (error) {
    throw classifySshError(error);
  }
}

export function createSshActions(client: Client<typeof SshConfigService>): SshActions {
  return {
    list: (workspaceId) =>
      plain(async () => {
        const res = await client.list({ workspaceId });
        return { configs: res.configs.map(sshConfigFromProto), detailsWithheld: res.detailsWithheld };
      }),
    save: (input) =>
      withBytes(input.secret, async (secret) => {
        const res = await client.save({
          config: {
            id: input.id,
            name: input.name,
            host: input.host,
            port: input.port,
            user: input.user,
            auth: AUTH_TO[input.auth],
            keyPath: input.auth === "key_file" ? input.keyPath : "",
            saveMode: SAVE_TO[input.saveMode],
            proxyJumpId: input.proxyJumpId,
            scopeKind: input.scope === "workspace" ? ProtoScope.WORKSPACE : ProtoScope.GLOBAL,
            workspaceId: input.scope === "workspace" ? input.workspaceId : "",
          },
          secret,
          clearSecret: input.clearSecret,
        });
        if (!res.config) throw classifySshError(new Error("empty save response"));
        return sshConfigFromProto(res.config);
      }),
    remove: (id, workspaceId, confirm) =>
      plain(async () => {
        const res = await client.delete({ id, workspaceId, confirm });
        return { deleted: res.deleted, users: res.users.map((u) => ({ kind: u.kind, id: u.id, name: u.name })), hiddenUsers: res.hiddenUsers };
      }),
    duplicate: (id, workspaceId) =>
      plain(async () => {
        const res = await client.duplicate({ id, workspaceId });
        if (!res.config) throw classifySshError(new Error("empty duplicate response"));
        return sshConfigFromProto(res.config);
      }),
    importCandidates: () =>
      plain(async () => {
        const res = await client.importCandidates({});
        return {
          candidates: res.candidates.map((c) => ({ alias: c.alias, host: c.host, port: c.port, user: c.user, keyPath: c.keyPath, proxyJump: c.proxyJump })),
          issues: res.issues.map((i) => ({ file: i.file, line: i.line, reason: i.reason })),
        };
      }),
    test: (id, workspaceId, onStep, signal) =>
      plain(async () => {
        let result: SshTestResultVM | null = null;
        for await (const event of client.test({ id, workspaceId }, signal ? { signal } : undefined)) {
          if (event.event.case === "step") {
            const step = sshStepFromProto(event.event.value);
            if (step) onStep(step);
          } else if (event.event.case === "result") {
            const r = event.event.value;
            result = { ok: r.ok, failed: r.failed ? sshStepFromProto(r.failed) : null, warnings: r.warnings };
          }
        }
        // A stream that ended without its result died on the way: that is a failed call, not a passed test.
        if (!result) throw classifySshError(new Error("test ended without a result"));
        return result;
      }),
    trustHostKey: (id, workspaceId, fingerprint) =>
      plain(async () => {
        const res = await client.trustHostKey({ id, workspaceId, fingerprint });
        if (!res.config) throw classifySshError(new Error("empty trust response"));
        return sshConfigFromProto(res.config);
      }),
    provideSecret: (id, workspaceId, secret) =>
      withBytes(secret, async (bytes) => {
        await client.provideSecret({ id, workspaceId, secret: bytes });
      }),
  };
}
