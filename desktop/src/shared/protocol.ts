// Messages on the MessagePort between a renderer Web Worker and the hostlink
// utility process. The hostlink treats every request as untrusted input: it
// belongs to a renderer that may be compromised (desktop-shell §5).

export type CallKind = "unary" | "stream";

/** Connect error code names, as the connect protocol spells them. */
export const WIRE_CODES = [
  "canceled",
  "unknown",
  "invalid_argument",
  "deadline_exceeded",
  "not_found",
  "already_exists",
  "permission_denied",
  "resource_exhausted",
  "failed_precondition",
  "aborted",
  "out_of_range",
  "unimplemented",
  "internal",
  "unavailable",
  "data_loss",
  "unauthenticated",
] as const;
export type WireCode = (typeof WIRE_CODES)[number];

export type PortRequest =
  | { t: "open"; id: number; path: string; kind: CallKind; body: Uint8Array }
  | { t: "credit"; id: number; bytes: number }
  | { t: "cancel"; id: number };

export type PortResponse =
  | { t: "head"; id: number; status: number }
  | { t: "data"; id: number; buf: Uint8Array }
  | { t: "end"; id: number }
  | { t: "error"; id: number; code: WireCode; message: string };

/** Receive credit a stream starts with, in bytes. */
export const INITIAL_CREDIT_BYTES = 1024 * 1024;
/** Largest single credit grant the hostlink accepts. */
export const MAX_CREDIT_GRANT_BYTES = 64 * 1024 * 1024;
/** A quiet stream's frame goes out at once; later frames wait at most this long. */
export const FLUSH_INTERVAL_MS = 16;
/** Coalesced bytes that force a flush before the interval ends. */
export const FLUSH_BYTES = 64 * 1024;
/** Hard ceiling for bytes the hostlink may hold for all windows together. */
export const MAX_BUFFERED_BYTES = 16 * 1024 * 1024;

const isId = (v: unknown): v is number => typeof v === "number" && Number.isSafeInteger(v) && v > 0;

/**
 * Shape check for one message from a renderer. Returns null for anything that
 * is not exactly a well-formed request; the caller drops those silently.
 */
export function parsePortRequest(raw: unknown): PortRequest | null {
  if (typeof raw !== "object" || raw === null) return null;
  const m = raw as Record<string, unknown>;
  if (!isId(m.id)) return null;
  switch (m.t) {
    case "open":
      if (typeof m.path !== "string" || (m.kind !== "unary" && m.kind !== "stream") || !(m.body instanceof Uint8Array)) return null;
      return { t: "open", id: m.id, path: m.path, kind: m.kind, body: m.body };
    case "credit":
      if (typeof m.bytes !== "number" || !Number.isSafeInteger(m.bytes) || m.bytes <= 0 || m.bytes > MAX_CREDIT_GRANT_BYTES) return null;
      return { t: "credit", id: m.id, bytes: m.bytes };
    case "cancel":
      return { t: "cancel", id: m.id };
    default:
      return null;
  }
}
