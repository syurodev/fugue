// Request file <-> draft and exchange event mappers (FUG-352). A request written back keeps every field the editor does not touch, and a
// default is not written out: an untouched request file round-trips to the same text.

import { create } from "@bufbuild/protobuf";
import {
  type ApiAuth,
  ApiAuthSchema,
  type ApiBody,
  ApiBodySchema,
  ApiHttpSettingsSchema,
  ApiHttpTargetSchema,
  type ApiKeyValue,
  ApiKeyValueSchema,
  type ApiMultipartPart,
  ApiMultipartPartSchema,
  type ApiRequest,
  ApiRequestSchema,
  type SendResponse,
} from "../../gen/fugue/apiclient/v1/apiclient_pb";
import {
  API_AUTH_TYPES,
  API_BODY_KINDS,
  type ApiAuthType,
  type ApiAuthVM,
  type ApiBodyKind,
  type ApiBodyVM,
  type ApiKvVM,
  type ApiMultipartVM,
  type ApiRequestDraftVM,
  type ApiRequestRest,
  type ApiSecretBindingVM,
  type ExchangeEnvelopeVM,
  type ExchangeEventVM,
} from "./apiRequestTypes";

const SCHEMA = 1;

export const kvFromProto = (kv: ApiKeyValue): ApiKvVM => ({ key: kv.key, value: kv.value, enabled: kv.enabled ?? true });
const kvToProto = (kv: ApiKvVM): ApiKeyValue => create(ApiKeyValueSchema, { key: kv.key, value: kv.value, ...(kv.enabled ? {} : { enabled: false }) });

function partFromProto(p: ApiMultipartPart): ApiMultipartVM {
  return { name: p.name, value: p.value, filePath: p.filePath, contentType: p.contentType, enabled: p.enabled ?? true };
}

function partToProto(p: ApiMultipartVM): ApiMultipartPart {
  return create(ApiMultipartPartSchema, {
    name: p.name,
    value: p.filePath === "" ? p.value : "",
    filePath: p.filePath,
    contentType: p.contentType,
    ...(p.enabled ? {} : { enabled: false }),
  });
}

function oneOf<T extends string>(allowed: readonly T[], value: string, fallback: T): T {
  return (allowed as readonly string[]).includes(value) ? (value as T) : fallback;
}

export function authFromProto(a: ApiAuth | undefined): ApiAuthVM {
  const raw = a?.type ?? "";
  const known = raw === "" || (API_AUTH_TYPES as readonly string[]).includes(raw);
  return {
    type: known ? oneOf<ApiAuthType>(API_AUTH_TYPES, raw, "inherit") : "unsupported",
    rawType: known ? "" : raw,
    username: a?.username ?? "",
    password: a?.password ?? "",
    token: a?.token ?? "",
    apiKeyName: a?.apiKeyName ?? "",
    apiKeyValue: a?.apiKeyValue ?? "",
    apiKeyIn: a?.apiKeyIn === "query" ? "query" : "header",
  };
}

function authToProto(a: ApiAuthVM, rest: ApiAuth | undefined): ApiAuth {
  // A type this editor does not know is written back exactly as the file had it.
  if (a.type === "unsupported") return rest ?? create(ApiAuthSchema, { type: a.rawType });
  // Only the fields of the chosen type are written: a password left over from another type would sit in the file for nothing.
  const base = { type: a.type };
  switch (a.type) {
    case "basic":
      return create(ApiAuthSchema, { ...base, username: a.username, password: a.password });
    case "bearer":
      return create(ApiAuthSchema, { ...base, token: a.token });
    case "api_key":
      return create(ApiAuthSchema, { ...base, apiKeyName: a.apiKeyName, apiKeyValue: a.apiKeyValue, apiKeyIn: a.apiKeyIn });
    default:
      return create(ApiAuthSchema, base);
  }
}

function bodyFromProto(b: ApiBody | undefined): ApiBodyVM {
  const raw = b?.kind ?? "";
  const known = raw === "" || (API_BODY_KINDS as readonly string[]).includes(raw);
  return {
    kind: known ? oneOf<ApiBodyKind>(API_BODY_KINDS, raw, "none") : "unsupported",
    rawKind: known ? "" : raw,
    text: b?.text ?? "",
    form: (b?.form ?? []).map(kvFromProto),
    multipart: (b?.multipart ?? []).map(partFromProto),
    filePath: b?.filePath ?? "",
  };
}

function bodyToProto(b: ApiBodyVM, rest: ApiBody | undefined): ApiBody {
  if (b.kind === "unsupported" && rest) return rest;
  const base = { bodyFile: rest?.bodyFile ?? "" };
  switch (b.kind) {
    case "text":
    case "json":
    case "xml":
      return create(ApiBodySchema, { ...base, kind: b.kind, text: b.text });
    case "form_urlencoded":
      return create(ApiBodySchema, { ...base, kind: b.kind, form: b.form.map(kvToProto) });
    case "multipart":
      return create(ApiBodySchema, { ...base, kind: b.kind, multipart: b.multipart.map(partToProto) });
    case "file":
      return create(ApiBodySchema, { ...base, kind: b.kind, filePath: b.filePath });
    default:
      return create(ApiBodySchema, { ...base, kind: "none" });
  }
}

/** The request as the editor holds it. The proto stays in `rest`, so what the editor does not show is written back as it was. */
export function draftFromRequest(request: ApiRequest): ApiRequestDraftVM {
  const http = request.target.case === "http" ? request.target.value : undefined;
  return {
    name: request.name,
    method: (http?.method ?? "GET").toUpperCase(),
    url: http?.url ?? "",
    query: (http?.query ?? []).map(kvFromProto),
    headers: (http?.headers ?? []).map(kvFromProto),
    auth: authFromProto(request.auth),
    body: bodyFromProto(http?.body),
    timeoutSeconds: http?.settings?.timeoutSeconds ?? 0,
    followRedirects: http?.settings?.followRedirects ?? true,
    verifyTls: http?.settings?.verifyTls ?? true,
    ownVariables: request.variables.map((v) => ({ name: v.name, value: v.value })),
    rest: request as unknown as ApiRequestRest,
  };
}

export function requestFromDraft(draft: ApiRequestDraftVM): ApiRequest {
  const original = draft.rest as unknown as ApiRequest;
  const http = original.target.case === "http" ? original.target.value : undefined;
  return create(ApiRequestSchema, {
    ...original,
    schema: original.schema || SCHEMA,
    name: draft.name,
    protocol: "http",
    auth: authToProto(draft.auth, original.auth),
    target: {
      case: "http",
      value: create(ApiHttpTargetSchema, {
        method: draft.method,
        url: draft.url,
        query: draft.query.map(kvToProto),
        headers: draft.headers.map(kvToProto),
        body: bodyToProto(draft.body, http?.body),
        settings: create(ApiHttpSettingsSchema, {
          timeoutSeconds: draft.timeoutSeconds,
          ...(draft.followRedirects ? {} : { followRedirects: false }),
          ...(draft.verifyTls ? {} : { verifyTls: false }),
        }),
      }),
    },
  });
}

export function bindingFromProto(b: { variableName: string; secretRef: string; secretScope: string }): ApiSecretBindingVM {
  return { variableName: b.variableName, secretRef: b.secretRef, secretScope: b.secretScope === "workspace" ? "workspace" : "global" };
}

/** One streamed message as the screen sees it; null for a kind this client does not know. A chunk is decoded with the caller's stream decoder. */
export function exchangeFromProto(msg: SendResponse, decoder: TextDecoder): ExchangeEnvelopeVM | null {
  const event = ((): ExchangeEventVM | null => {
    const e = msg.event;
    switch (e.case) {
      case "started":
        return { kind: "started", method: e.value.method, displayUrl: e.value.displayUrl, envName: e.value.envName, envLabel: e.value.envLabel };
      case "connected":
        return { kind: "connected", insecureTls: e.value.insecureTls, metadataAddress: e.value.metadataAddress };
      case "sent":
        return { kind: "sent", method: e.value.method, bytesSent: Number(e.value.bytesSent) };
      case "received":
        return {
          kind: "received",
          isHead: e.value.isHead,
          statusCode: e.value.statusCode,
          statusText: e.value.statusText,
          headers: e.value.headers.map((h) => ({ key: h.key, value: h.value })),
          text: decoder.decode(e.value.chunk, { stream: true }),
          truncated: e.value.truncated,
        };
      case "closed":
        return {
          kind: "closed",
          statusCode: e.value.statusCode,
          totalMs: Number(e.value.timings?.totalMs ?? 0n),
          bytesReceived: Number(e.value.bytesReceived),
          bodyTruncated: e.value.bodyTruncated,
          insecureTls: e.value.insecureTls,
          metadataAddress: e.value.metadataAddress,
        };
      case "error":
        return { kind: "error", code: e.value.code, phase: e.value.phase };
      case "warning":
        return { kind: "warning", code: e.value.code };
      case "warningRequired":
        return {
          kind: "warning_required",
          prompt: {
            method: e.value.method,
            displayUrl: e.value.displayUrl,
            envName: e.value.envName,
            envLabel: e.value.envLabel,
            warnings: e.value.warnings.map((w) => ({ code: w.code, canDisable: w.canDisable })),
            token: e.value.confirmationToken,
          },
        };
      default:
        return null;
    }
  })();
  return event ? { exchangeId: msg.exchangeId, event } : null;
}
