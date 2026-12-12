// View models and failures of the SSH configurations screen (FUG-287). The proto messages stop at the mappers in
// sshActions.ts; the views see these. A configuration never carries a secret or the content of a key file: only
// `hasSecret` and the path of the key.

import { Code, ConnectError } from "@connectrpc/connect";
import { publicCodeOf } from "../rpc/errorDetails";

export type SshAuthVM = "key_file" | "agent" | "password";
export type SshSaveModeVM = "forever" | "until_restart" | "never";
export type SshScopeVM = "global" | "workspace";

export interface SshConfigVM {
  readonly id: string;
  readonly name: string;
  readonly host: string;
  readonly port: number;
  readonly user: string;
  readonly auth: SshAuthVM;
  readonly keyPath: string;
  readonly saveMode: SshSaveModeVM;
  /** The configuration this one jumps through, or "". */
  readonly proxyJumpId: string;
  readonly trustedHostKeys: readonly string[];
  readonly scope: SshScopeVM;
  readonly workspaceId: string;
  readonly hasSecret: boolean;
  /** Epoch milliseconds, 0 when the host sent none. */
  readonly updatedAtMs: number;
}

export interface SshListVM {
  readonly configs: readonly SshConfigVM[];
  /** True while the vault is locked: the host sent only id, name and scope, so the rest of every configuration is empty. */
  readonly detailsWithheld: boolean;
}

/** What `~/.ssh/config` offers; nothing is saved until the user saves the filled form. */
export interface SshImportCandidateVM {
  readonly alias: string;
  readonly host: string;
  readonly port: number;
  readonly user: string;
  readonly keyPath: string;
  readonly proxyJump: string;
}

export interface SshImportIssueVM {
  /** 0 is ~/.ssh/config; 1 and up are included files. */
  readonly file: number;
  readonly line: number;
  readonly reason: string;
}

export interface SshImportVM {
  readonly candidates: readonly SshImportCandidateVM[];
  readonly issues: readonly SshImportIssueVM[];
}

export interface SshConfigUserVM {
  readonly kind: string;
  readonly id: string;
  readonly name: string;
}

export interface SshDeleteVM {
  readonly deleted: boolean;
  /** The users the caller may see. */
  readonly users: readonly SshConfigUserVM[];
  /** Users in other workspaces: counted, never named, and they still need the confirmation. */
  readonly hiddenUsers: number;
}

export type SshStepName = "dns" | "tcp" | "handshake" | "host_key" | "auth" | "jump" | "channel";
export type SshHopVM = "target" | "jump";
export type SshStepStatusVM = "running" | "ok" | "failed";

export interface SshStepVM {
  readonly step: SshStepName;
  readonly hop: SshHopVM;
  readonly status: SshStepStatusVM;
  /** The stable code of a failed step, such as `ssh.host_key_unknown`. */
  readonly errorCode: string;
  /** The SHA256 fingerprint the server presented (the host key errors). */
  readonly fingerprint: string;
  /** The fingerprints on file for the host (host_key_changed). */
  readonly knownFingerprints: readonly string[];
}

export interface SshTestResultVM {
  readonly ok: boolean;
  readonly failed: SshStepVM | null;
  /** Warning codes such as `key_file_mode_wider_than_0600`. */
  readonly warnings: readonly string[];
}

export type SshFailureKind =
  | "not_found"
  | "name_taken"
  | "invalid_config"
  | "import_invalid"
  | "vault_locked"
  | "unavailable"
  | "canceled"
  | "timeout"
  | "busy"
  | "failed";

/** A failed SSH call. It carries a kind and the host's public code, never the host's free text. */
export class SshFailure extends Error {
  readonly kind: SshFailureKind;
  readonly code: string | undefined;
  constructor(kind: SshFailureKind, code?: string) {
    super(kind);
    this.name = "SshFailure";
    this.kind = kind;
    this.code = code;
  }
}

const PUBLIC_CODES: Readonly<Record<string, SshFailureKind>> = {
  "ssh.not_found": "not_found",
  "ssh.name_taken": "name_taken",
  "ssh.invalid_config": "invalid_config",
  "ssh.import_invalid": "import_invalid",
  "host.unavailable": "unavailable",
};

/**
 * The host answers a locked vault with FailedPrecondition and no SSH-specific public code, so the Connect code is
 * what tells it apart. The public codes above win when the host does set one.
 */
export function classifySshError(error: unknown): SshFailure {
  if (error instanceof SshFailure) return error;
  const failure = ConnectError.from(error);
  const code = publicCodeOf(failure);
  const kind = code === undefined ? undefined : PUBLIC_CODES[code];
  if (kind) return new SshFailure(kind, code);
  switch (failure.code) {
    case Code.NotFound:
      return new SshFailure("not_found", code);
    case Code.FailedPrecondition:
      return new SshFailure("vault_locked", code);
    case Code.Canceled:
      return new SshFailure("canceled", code);
    case Code.DeadlineExceeded:
      return new SshFailure("timeout", code);
    case Code.Unavailable:
      return new SshFailure("unavailable", code);
    default:
      return new SshFailure("failed", code);
  }
}

/** The text a view shows for a failure; the host's own message is never used. */
export function sshFailureText(failure: SshFailure): string {
  switch (failure.kind) {
    case "not_found":
      return "This configuration no longer exists.";
    case "name_taken":
      return "Another configuration in this scope already uses that name.";
    case "invalid_config":
      return "The host did not accept these settings. Check the host, port, user, key file and jump host.";
    case "import_invalid":
      return "Fugue could not read ~/.ssh/config.";
    case "vault_locked":
      return "The vault is locked. Unlock it to manage SSH configurations.";
    case "unavailable":
      return "The host is unreachable.";
    case "canceled":
      return "The request was canceled.";
    case "timeout":
      return "The host did not answer in time.";
    case "busy":
      return "Another request is still running.";
    case "failed":
      return "The request failed.";
  }
}
