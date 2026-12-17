// View models and failures of the API client module (fugue.apiclient.v1, FUG-351). The proto messages stop at the mappers in
// apiClientActions.ts; the views see these. A secret variable never carries a value: only the name of the secret it points at.

import { Code, ConnectError } from "@connectrpc/connect";
import { publicCodeOf } from "../rpc/errorDetails";
import type { ApiAuthVM } from "./apiRequestTypes";

/** The folder every collection lives in, relative to a workspace root (api-client.mdx §4.1). */
export const API_ROOT_DIR = ".fugue/api";
export const API_REQUEST_SUFFIX = ".request.yaml";

export interface ApiRequestSummaryVM {
  /** Relative to the workspace root, such as `.fugue/api/users/get-user.request.yaml`. */
  readonly path: string;
  readonly id: string;
  readonly name: string;
  readonly protocol: string;
  /** Upper-case HTTP method, "" for a protocol that has none. */
  readonly method: string;
  /** The stamp a conditional write carries. */
  readonly version: string;
}

export interface ApiFolderVM {
  /** The folder's collection file; its directory is the folder. */
  readonly path: string;
  readonly name: string;
  /** What a request below it inherits (api-client.mdx §6): the variables, the auth and the headers, applied from the root down. */
  readonly variables: readonly { readonly name: string; readonly value: string }[];
  readonly auth: ApiAuthVM | null;
  readonly headers: readonly { readonly key: string; readonly value: string; readonly enabled: boolean }[];
}

/** A file the host could not read: its path and nothing else the view shows. */
export interface ApiFileIssueVM {
  readonly path: string;
}

/** Two or more request files that carry the same id. */
export interface ApiDuplicateIdVM {
  readonly id: string;
  readonly paths: readonly string[];
}

export interface ApiCollectionVM {
  readonly folders: readonly ApiFolderVM[];
  readonly requests: readonly ApiRequestSummaryVM[];
  /** Files the host could not read: listed in a notice, never shown as requests. */
  readonly brokenFiles: readonly ApiFileIssueVM[];
  readonly duplicateIds: readonly ApiDuplicateIdVM[];
}

export interface ApiEnvVariableVM {
  readonly name: string;
  readonly secret: boolean;
  /** Empty for a secret variable: the host never sends one back. */
  readonly value: string;
  readonly secretRef: string;
  readonly secretScope: "global" | "workspace";
}

export interface ApiEnvironmentVM {
  /** The file name, which is also the identity: renaming means a new file. */
  readonly name: string;
  readonly label: string;
  /** `#rrggbb` or "". */
  readonly color: string;
  readonly variables: readonly ApiEnvVariableVM[];
  readonly origins: readonly string[];
  readonly warnBeforeProdWrites: boolean;
  readonly version: string;
}

export interface ApiEnvironmentListVM {
  readonly environments: readonly ApiEnvironmentVM[];
  readonly brokenFiles: readonly ApiFileIssueVM[];
}

/** What Save of an environment sends; `version` is "" for a new one. */
export interface SaveEnvironmentInput {
  readonly name: string;
  readonly version: string;
  readonly label: string;
  readonly color: string;
  readonly variables: readonly ApiEnvVariableVM[];
  readonly origins: readonly string[];
  readonly warnBeforeProdWrites: boolean;
}

export type ApiFailureKind =
  | "not_found"
  | "conflict"
  | "invalid"
  | "contains_secret"
  | "vault_locked"
  | "missing_variable"
  | "secret_not_found"
  | "secret_binding_unapproved"
  | "network"
  | "unavailable"
  | "canceled"
  | "timeout"
  | "busy"
  | "failed";

/** A failed API client call. It carries a kind and the host's public code, never the host's free text. */
export class ApiFailure extends Error {
  readonly kind: ApiFailureKind;
  readonly code: string | undefined;
  /** The host's own sentence for the few refusals that name variables or hosts (never a secret value); "" for every other failure. */
  readonly detail: string;
  constructor(kind: ApiFailureKind, code?: string, detail = "") {
    super(kind);
    this.name = "ApiFailure";
    this.kind = kind;
    this.code = code;
    this.detail = detail;
  }
}

const NAMING_KINDS: ReadonlySet<ApiFailureKind> = new Set(["missing_variable", "secret_not_found", "secret_binding_unapproved", "vault_locked"]);

const PUBLIC_CODES: Readonly<Record<string, ApiFailureKind>> = {
  "apiclient.not_found": "not_found",
  "apiclient.conflict": "conflict",
  "apiclient.invalid": "invalid",
  "apiclient.unsupported_schema": "invalid",
  "apiclient.unknown_field": "invalid",
  "apiclient.limit_exceeded": "invalid",
  "apiclient.contains_secret": "contains_secret",
  "apiclient.vault_locked": "vault_locked",
  "apiclient.missing_variable": "missing_variable",
  "apiclient.secret_not_found": "secret_not_found",
  "apiclient.secret_binding_unapproved": "secret_binding_unapproved",
  "apiclient.egress_blocked": "network",
  "apiclient.dns_failed": "network",
  "apiclient.connect_failed": "network",
  "apiclient.tls_failed": "network",
  "apiclient.too_many_redirects": "network",
  "apiclient.decompression_bomb": "network",
  "apiclient.timeout": "timeout",
  "apiclient.canceled": "canceled",
  "host.unavailable": "unavailable",
};

/** The failure a public host code names, for a code that arrives in an exchange `error` event instead of a refused call. */
export function failureOfCode(code: string): ApiFailure {
  return new ApiFailure(PUBLIC_CODES[code] ?? "failed", code);
}

export function classifyApiError(error: unknown): ApiFailure {
  if (error instanceof ApiFailure) return error;
  const failure = ConnectError.from(error);
  const code = publicCodeOf(failure);
  const kind = code === undefined ? undefined : PUBLIC_CODES[code];
  if (kind) return new ApiFailure(kind, code, NAMING_KINDS.has(kind) ? failure.rawMessage : "");
  switch (failure.code) {
    case Code.NotFound:
      return new ApiFailure("not_found", code);
    case Code.Aborted:
    case Code.AlreadyExists:
      return new ApiFailure("conflict", code);
    case Code.InvalidArgument:
      return new ApiFailure("invalid", code);
    case Code.Canceled:
      return new ApiFailure("canceled", code);
    case Code.DeadlineExceeded:
      return new ApiFailure("timeout", code);
    case Code.Unavailable:
      return new ApiFailure("unavailable", code);
    default:
      return new ApiFailure("failed", code);
  }
}

/** The text a view shows for a failure; the host's own message is never used. */
export function apiFailureText(failure: ApiFailure): string {
  switch (failure.kind) {
    case "not_found":
      return "This file no longer exists. The list was read again.";
    case "conflict":
      return "The file changed on disk since it was read. The list was read again; try once more.";
    case "invalid":
      return "The host did not accept this. Check the names and the values.";
    case "contains_secret":
      return "A value looks like a secret. Make the variable secret and pick the secret it uses.";
    case "vault_locked":
      return "The vault is locked. Unlock it to use secret variables.";
    case "missing_variable":
      return "A variable this request uses is not defined in the active environment.";
    case "secret_not_found":
      return "A secret this request uses does not exist.";
    case "secret_binding_unapproved":
      return "A secret in this request needs your approval before it is sent.";
    case "network":
      return networkText(failure.code);
    case "unavailable":
      return "The host is unreachable.";
    case "canceled":
      return "The request was canceled.";
    case "timeout":
      return "The host took too long to answer.";
    case "busy":
      return "Another change is still running.";
    case "failed":
      return "The host could not complete this.";
  }
}

function networkText(code: string | undefined): string {
  switch (code) {
    case "apiclient.egress_blocked":
      return "The host refused to connect to this address.";
    case "apiclient.dns_failed":
      return "The name of the server could not be resolved.";
    case "apiclient.connect_failed":
      return "The connection to the server failed.";
    case "apiclient.tls_failed":
      return "The TLS handshake with the server failed.";
    case "apiclient.too_many_redirects":
      return "The server redirected too many times.";
    case "apiclient.decompression_bomb":
      return "The response expanded past the size limit and was stopped.";
    default:
      return "The request could not be sent.";
  }
}
