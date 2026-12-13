// The checklist of a connection test (FUG-291, database.mdx §5): which steps a connection runs, how the steps the host
// reports are folded in, and what a failed step asks of the user. The host reports a step when it ends, ok or failed, so a
// step still to come is a pending row here.

import type { DbStepName, DbStepVM, DbTestResultVM } from "../../../data";
import type { DbEngineSpec } from "../engines/types";
import type { DbDraft } from "./databaseModel";

export const DB_STEP_LABEL: Readonly<Record<DbStepName, string>> = {
  tunnel: "SSH tunnel",
  tcp: "Reach the server",
  ssl: "SSL handshake",
  auth: "Sign in",
  database: "Open the database",
  query: "Run SELECT 1",
};

/** The steps the connection as the form shows it will run, in the host's order. */
export function expectedDbSteps(d: Pick<DbDraft, "sshConfigId" | "sslMode" | "auth">, spec: DbEngineSpec): DbStepName[] {
  const steps: DbStepName[] = [];
  if (d.sshConfigId !== "") steps.push("tunnel");
  steps.push("tcp");
  if (spec.sslModes.length > 0 && d.sslMode !== "disable") steps.push("ssl");
  steps.push("auth", "database", "query");
  return steps;
}

/** Adds a reported step to the ones seen; a later report of the same step replaces the earlier one. */
export function applyDbStep(steps: readonly DbStepVM[], step: DbStepVM): DbStepVM[] {
  return [...steps.filter((s) => s.step !== step.step), step];
}

/** Makes the steps agree with the result: a failed step the result names is shown even if its event was lost. */
export function settleDbSteps(steps: readonly DbStepVM[], result: DbTestResultVM): DbStepVM[] {
  return result.failed ? applyDbStep(steps, result.failed) : [...steps];
}

export type DbTestAdvice =
  | { readonly kind: "tunnel_host_key_unknown" }
  | { readonly kind: "tunnel_host_key_changed" }
  | { readonly kind: "tunnel_host_key_revoked" }
  | { readonly kind: "tunnel_secret_needed" }
  | { readonly kind: "tunnel_auth_failed" }
  | { readonly kind: "none" };

/** What a tunnel failure asks of the user: the SSH service's code says where the fix is, in the SSH configurations screen. */
export function adviceOf(step: DbStepVM): DbTestAdvice {
  if (step.step !== "tunnel") return { kind: "none" };
  switch (step.tunnelErrorCode) {
    case "ssh.host_key_unknown":
      return { kind: "tunnel_host_key_unknown" };
    case "ssh.host_key_changed":
      return { kind: "tunnel_host_key_changed" };
    case "ssh.host_key_revoked":
      return { kind: "tunnel_host_key_revoked" };
    case "ssh.secret_required":
      return { kind: "tunnel_secret_needed" };
    case "ssh.auth_failed":
      return { kind: "tunnel_auth_failed" };
    default:
      return { kind: "none" };
  }
}

export const ADVICE_TEXT: Readonly<Record<Exclude<DbTestAdvice["kind"], "none">, string>> = {
  tunnel_host_key_unknown: "The SSH server's host key is not trusted yet. Open SSH configurations, test that configuration and trust its fingerprint.",
  tunnel_host_key_changed: "The SSH server's host key changed since it was trusted. Review it in SSH configurations before you trust the new one.",
  tunnel_host_key_revoked: "The SSH server's host key was revoked and can never be trusted. Do not connect through this server.",
  tunnel_secret_needed: "The SSH configuration does not keep its password or passphrase. Open SSH configurations and test it there: that asks for the secret.",
  tunnel_auth_failed: "The SSH server refused the sign-in. Check the user and the key in SSH configurations.",
};

const FAILED_STEP_TEXT: Readonly<Record<string, string>> = {
  "database.auth_failed": "The server refused the user or the password.",
  "database.db_not_found": "The server has no database with that name.",
  "database.tls_failed": "The TLS handshake failed. Check the SSL mode and the certificate files.",
  "database.timeout": "The server did not answer in time.",
  "database.tunnel_failed": "The SSH tunnel could not be opened.",
  "database.unreachable": "The server could not be reached. Check the host and the port.",
};

/** The sentence for a failed step's code; the host's code is a stable name, never free text. */
export const failedStepText = (step: DbStepVM): string => FAILED_STEP_TEXT[step.errorCode] ?? "This step failed.";
