// The host attaches an ErrorDetail (the public error code, and a few numbers)
// to every Connect error. The hostlink relays the response bytes untouched, so
// the detail arrives in the error body; this module lifts it onto the
// ConnectError so callers read it with `findDetails(ErrorDetailSchema)`.
//
// The body belongs to the host but crosses a process boundary and is treated
// as untrusted: only the one detail type is kept, each is size-bounded, must
// be valid base64 and must decode as an ErrorDetail. Anything else is dropped,
// and the error is delivered without a detail.

import { fromBinary } from "@bufbuild/protobuf";
import { base64Decode } from "@bufbuild/protobuf/wire";
import { type Code, ConnectError } from "@connectrpc/connect";
import { type ErrorDetail, ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";

/** An ErrorDetail holds a code, a short version list and a few numbers: far below this. */
export const MAX_ERROR_DETAIL_BYTES = 1024;
/** Details kept per error. The host attaches one. */
export const MAX_ERROR_DETAILS = 2;

const DETAIL_TYPE = ErrorDetailSchema.typeName;

/** A detail as it crosses the worker boundary: the type name and the encoded message. */
export interface WireDetail {
  readonly type: string;
  readonly value: Uint8Array;
}

function accept(type: unknown, value: Uint8Array): WireDetail | null {
  if (type !== DETAIL_TYPE || value.byteLength === 0 || value.byteLength > MAX_ERROR_DETAIL_BYTES) return null;
  try {
    fromBinary(ErrorDetailSchema, value);
  } catch {
    return null;
  }
  return { type: DETAIL_TYPE, value };
}

/** The details of a Connect JSON error body (`details: [{type, value}]`), validated. */
export function detailsFromJson(raw: unknown): WireDetail[] {
  if (!Array.isArray(raw)) return [];
  const out: WireDetail[] = [];
  for (const entry of raw.slice(0, MAX_ERROR_DETAILS)) {
    if (typeof entry !== "object" || entry === null) continue;
    const { type, value } = entry as { type?: unknown; value?: unknown };
    // Base64 inflates by a third; the bound keeps the decoder away from huge strings.
    if (typeof value !== "string" || value.length > Math.ceil((MAX_ERROR_DETAIL_BYTES * 4) / 3) + 4) continue;
    let bytes: Uint8Array;
    try {
      bytes = base64Decode(value);
    } catch {
      continue;
    }
    const detail = accept(type, bytes);
    if (detail) out.push(detail);
  }
  return out;
}

/** The details a ConnectError carries that are fit to cross the worker boundary. */
export function detailsOf(error: ConnectError): WireDetail[] {
  const out: WireDetail[] = [];
  for (const detail of error.details.slice(0, MAX_ERROR_DETAILS)) {
    if ("value" in detail && detail.value instanceof Uint8Array && "type" in detail) {
      const kept = accept(detail.type, detail.value);
      if (kept) out.push(kept);
    }
  }
  return out;
}

/** A ConnectError carrying the validated details. */
export function connectError(message: string, code: Code, details: readonly WireDetail[] = []): ConnectError {
  const error = new ConnectError(message, code);
  for (const detail of details) {
    const kept = accept(detail.type, detail.value);
    if (kept) error.details.push(kept);
  }
  return error;
}

/** The structured retry delay of the host's ErrorDetail, 0 when it carries none. */
export function retryAfterSecondsOf(error: unknown): number {
  if (!(error instanceof ConnectError)) return 0;
  return Number(error.findDetails(ErrorDetailSchema)[0]?.retryAfterSeconds ?? 0n);
}

/** The host's public error code (for example `interaction.already_answered`) when the error carries one. */
export function publicCodeOf(error: unknown): string | undefined {
  if (!(error instanceof ConnectError)) return undefined;
  const found: ErrorDetail | undefined = error.findDetails(ErrorDetailSchema)[0];
  return found?.code || undefined;
}
