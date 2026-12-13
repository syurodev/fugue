// The export grant, hostlink side (FUG-306). A save-dialog grant reaches the host in two steps that a renderer cannot take:
//
//  1. The main process, after it showed the save dialog, tells this process to register the chosen path. The hostlink calls
//     RegisterExportGrant itself, on its own connection, so the call never passes through the allowlist a window is held to
//     (the allowlist does not list it) and a window has no message that makes the hostlink send it.
//  2. The host answers with a random token. The ledger below remembers which window the main process chose it for. The window
//     sends ExportResult with only the token; the hostlink lets it through once, and only from that window.
//
// The host binds the token to this connection and spends it once as well; the ledger adds the one thing the host cannot know,
// which window the dialog was shown over.

import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { base64Decode } from "@bufbuild/protobuf/wire";
import { timestampMs } from "@bufbuild/protobuf/wkt";
import {
  ExportResultRequestSchema,
  RegisterExportGrantRequestSchema,
  type RegisterExportGrantResponse,
  RegisterExportGrantResponseSchema,
} from "../gen/fugue/database/v1/query_pb";
import { ErrorDetailSchema } from "../gen/fugue/host/v1/error_detail_pb";

export const REGISTER_EXPORT_GRANT_PATH = "/fugue.database.v1.DatabaseService/RegisterExportGrant";
export const EXPORT_RESULT_PATH = "/fugue.database.v1.DatabaseService/ExportResult";

/** The host keeps a grant for two minutes; the ledger forgets one at the time the host says, and never holds more than this many. */
const MAX_LEDGER_GRANTS = 64;
const GRANT_RESPONSE_MAX_BYTES = 4096;
const GRANT_TIMEOUT_MS = 10_000;

export interface GrantRequest {
  readonly windowId: number;
  readonly sessionId: string;
  readonly workspaceId: string;
  readonly path: string;
  /** Main saw the file exist when the dialog returned: the host may let an export replace it. */
  readonly overwriteAllowed: boolean;
}

export type GrantOutcome =
  | { readonly ok: true; readonly token: string; readonly expiresAtMs: number; readonly exists: boolean }
  | { readonly ok: false; readonly code: string };

/** Tokens the main process registered, each for one window. */
export class ExportGrantLedger {
  private readonly grants = new Map<string, { windowId: number; expiresAtMs: number }>();

  constructor(private readonly now: () => number = Date.now) {}

  add(token: string, windowId: number, expiresAtMs: number): void {
    this.prune();
    if (this.grants.size >= MAX_LEDGER_GRANTS) {
      const oldest = this.grants.keys().next().value;
      if (oldest !== undefined) this.grants.delete(oldest);
    }
    this.grants.set(token, { windowId, expiresAtMs });
  }

  /** A window's windows go away with it: its grants are forgotten. */
  dropWindow(windowId: number): void {
    for (const [token, grant] of this.grants) if (grant.windowId === windowId) this.grants.delete(token);
  }

  /**
   * The guard of an open request: null lets it through. An ExportResult must carry a token this ledger holds for this window; the token is
   * spent here, so a second use never reaches the host. Everything else passes.
   */
  guard(windowId: number, path: string, body: Uint8Array): string | null {
    if (path !== EXPORT_RESULT_PATH) return null;
    let token: string;
    try {
      token = fromBinary(ExportResultRequestSchema, body).grantToken;
    } catch {
      return "export_grant_invalid";
    }
    const grant = this.grants.get(token);
    if (!grant || grant.windowId !== windowId || this.now() >= grant.expiresAtMs) return "export_grant_invalid";
    this.grants.delete(token);
    return null;
  }

  private prune(): void {
    const now = this.now();
    for (const [token, grant] of this.grants) if (now >= grant.expiresAtMs) this.grants.delete(token);
  }
}

/** The calls the registration needs from the connection. */
export interface UnaryCaller {
  callUnary(path: string, body: Uint8Array, timeoutMs: number, maxBytes: number): Promise<{ status: number; body: Uint8Array } | null>;
}

/** The public error code in a Connect error body, or a coarse one when the host sent none. */
export function errorCodeOf(status: number, body: Uint8Array): string {
  try {
    const json: unknown = JSON.parse(new TextDecoder().decode(body));
    if (typeof json === "object" && json !== null) {
      const details = (json as { details?: unknown }).details;
      if (Array.isArray(details)) {
        for (const entry of details.slice(0, 2)) {
          const value = (entry as { value?: unknown } | null)?.value;
          if (typeof value === "string" && value.length < 2048) {
            const code = fromBinary(ErrorDetailSchema, base64Decode(value)).code;
            if (code !== "") return code;
          }
        }
      }
    }
  } catch {
    // An unreadable error body falls through to the status.
  }
  return status === 403 ? "permission_denied" : "unavailable";
}

/** Registers the path with the host and remembers the token for the window. */
export async function registerExportGrant(caller: UnaryCaller, ledger: ExportGrantLedger, req: GrantRequest): Promise<GrantOutcome> {
  const body = toBinary(
    RegisterExportGrantRequestSchema,
    create(RegisterExportGrantRequestSchema, {
      sessionId: req.sessionId,
      workspaceId: req.workspaceId,
      path: req.path,
      overwriteAllowed: req.overwriteAllowed,
    }),
  );
  const answer = await caller.callUnary(REGISTER_EXPORT_GRANT_PATH, body, GRANT_TIMEOUT_MS, GRANT_RESPONSE_MAX_BYTES);
  if (!answer) return { ok: false, code: "unavailable" };
  if (answer.status !== 200) return { ok: false, code: errorCodeOf(answer.status, answer.body) };
  let res: RegisterExportGrantResponse;
  try {
    res = fromBinary(RegisterExportGrantResponseSchema, answer.body);
  } catch {
    return { ok: false, code: "unavailable" };
  }
  const expiresAtMs = res.expiresAt ? timestampMs(res.expiresAt) : 0;
  if (res.token === "" || expiresAtMs === 0) return { ok: false, code: "unavailable" };
  ledger.add(res.token, req.windowId, expiresAtMs);
  return { ok: true, token: res.token, expiresAtMs, exists: res.exists };
}
