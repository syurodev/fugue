// SSL defaults and rules of a connection draft (FUG-291, database.mdx §3).

import type { DbSslModeVM } from "../../../data";
import { ENGINES } from "../engines/registry";
import type { DbEngineRegistry, DbEngineSpec } from "../engines/types";

const LOOPBACK_V4 = /^127(?:\.\d{1,3}){3}$/;

/** True for localhost, 127.0.0.0/8 and ::1: the only hosts where an unencrypted connection stays on the machine. */
export function isLoopbackHost(host: string): boolean {
  const h = host
    .trim()
    .toLowerCase()
    .replace(/^\[|\]$/g, "");
  return h === "localhost" || h === "::1" || LOOPBACK_V4.test(h);
}

/**
 * The SSL mode a connection starts with: `require` for a host that is not loopback, `disable` for one that is. A
 * connection through an SSH tunnel is never loopback: the tunnel ends at the real host.
 */
export function defaultSslMode(host: string, usesSsh: boolean): DbSslModeVM {
  return usesSsh || !isLoopbackHost(host) ? "require" : "disable";
}

/** `mode`, or the nearest the engine offers: an engine with no SSL section keeps "disable", which is what the host is sent. */
export function sslFor(spec: DbEngineSpec, mode: DbSslModeVM): DbSslModeVM {
  if (spec.sslModes.length === 0) return "disable";
  return spec.sslModes.includes(mode) ? mode : (spec.sslModes.find((m) => m === "require") ?? (spec.sslModes[0] as DbSslModeVM));
}

export const SSL_RANK: Readonly<Record<DbSslModeVM, number>> = { disable: 0, require: 1, verify_ca: 2, verify_full: 3 };

/** True when the mode is weaker than the default for the host the draft names. */
export function sslBelowDefault(
  d: { readonly engine: string; readonly sslMode: DbSslModeVM; readonly host: string; readonly sshConfigId: string },
  engines: DbEngineRegistry = ENGINES,
): boolean {
  return engines.get(d.engine).sslModes.length > 0 && d.sslMode === "disable" && defaultSslMode(d.host, d.sshConfigId !== "") === "require";
}
