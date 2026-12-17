// View models of one request file and of the exchange a send streams (fugue.apiclient.v1, FUG-352). The proto messages stop at
// apiRequestMappers.ts. A credential field holds a `{{variable}}` and nothing else the host would accept; the exchange events carry no
// header or body the host did not already redact, and the host's free-text messages are dropped here, never shown.

declare const restBrand: unique symbol;

/** What the editor does not edit and must write back as it read it: the id, the description, the extract and assert rules, the request's own variables, a body file and a GraphQL body. */
export interface ApiRequestRest {
  readonly [restBrand]: true;
}

export interface ApiKvVM {
  readonly key: string;
  readonly value: string;
  /** An absent flag in the file is on. */
  readonly enabled: boolean;
}

export type ApiAuthType = "inherit" | "none" | "basic" | "bearer" | "api_key";
/** What the editor can set; `unsupported` is a type this version does not edit: the file keeps it as it was. */
export type ApiAuthShown = ApiAuthType | "unsupported";
export const API_AUTH_TYPES: readonly ApiAuthType[] = ["inherit", "none", "basic", "bearer", "api_key"];

export interface ApiAuthVM {
  readonly type: ApiAuthShown;
  /** The type string of the file when `type` is `unsupported`, "" otherwise. */
  readonly rawType: string;
  readonly username: string;
  readonly password: string;
  readonly token: string;
  readonly apiKeyName: string;
  readonly apiKeyValue: string;
  readonly apiKeyIn: "header" | "query";
}

export type ApiBodyKind = "none" | "text" | "json" | "xml" | "form_urlencoded" | "multipart" | "file";
/** What the editor can set; `unsupported` is a kind this version does not edit (GraphQL, or one a newer host knows): the file keeps it as it was. */
export type ApiBodyShown = ApiBodyKind | "unsupported";
export const API_BODY_KINDS: readonly ApiBodyKind[] = ["none", "text", "json", "xml", "form_urlencoded", "multipart", "file"];

export interface ApiMultipartVM {
  readonly name: string;
  readonly value: string;
  /** A path inside the workspace, "" for a text part. */
  readonly filePath: string;
  readonly contentType: string;
  readonly enabled: boolean;
}

export interface ApiBodyVM {
  readonly kind: ApiBodyShown;
  /** The kind string of the file when `kind` is `unsupported`, "" otherwise. */
  readonly rawKind: string;
  readonly text: string;
  readonly form: readonly ApiKvVM[];
  readonly multipart: readonly ApiMultipartVM[];
  /** The file a `file` body sends: a path inside the workspace. */
  readonly filePath: string;
}

export const DEFAULT_TIMEOUT_SECONDS = 30;

/** The editable part of a request file. */
export interface ApiRequestDraftVM {
  readonly name: string;
  readonly method: string;
  readonly url: string;
  readonly query: readonly ApiKvVM[];
  readonly headers: readonly ApiKvVM[];
  readonly auth: ApiAuthVM;
  readonly body: ApiBodyVM;
  /** 0 asks for the host's default. */
  readonly timeoutSeconds: number;
  readonly followRedirects: boolean;
  readonly verifyTls: boolean;
  /** The request's own variables: shown and highlighted, never edited here. */
  readonly ownVariables: readonly { readonly name: string; readonly value: string }[];
  readonly rest: ApiRequestRest;
}

/** A request file as read: what to edit and the stamp a conditional write carries. */
export interface ApiRequestDocVM {
  readonly path: string;
  readonly version: string;
  readonly draft: ApiRequestDraftVM;
}

export interface ApiSecretBindingVM {
  readonly variableName: string;
  readonly secretRef: string;
  readonly secretScope: "global" | "workspace";
}

export interface ApiHeaderVM {
  readonly key: string;
  readonly value: string;
}

export interface ApiWarningVM {
  readonly code: string;
  readonly canDisable: boolean;
}

export interface ApiWarnPromptVM {
  readonly method: string;
  /** The URL with variables replaced; a secret variable is still `{{name}}`. */
  readonly displayUrl: string;
  readonly envName: string;
  readonly envLabel: string;
  readonly warnings: readonly ApiWarningVM[];
  /** Goes back with the next send once the user confirmed. */
  readonly token: string;
}

export type ExchangeEventVM =
  | { readonly kind: "started"; readonly method: string; readonly displayUrl: string; readonly envName: string; readonly envLabel: string }
  | { readonly kind: "connected"; readonly insecureTls: boolean; readonly metadataAddress: boolean }
  | { readonly kind: "sent"; readonly method: string; readonly bytesSent: number }
  | {
      readonly kind: "received";
      readonly isHead: boolean;
      readonly statusCode: number;
      readonly statusText: string;
      readonly headers: readonly ApiHeaderVM[];
      /** The chunk as text, as decoded; a stream of chunks is one text. */
      readonly text: string;
      readonly truncated: boolean;
    }
  | {
      readonly kind: "closed";
      readonly statusCode: number;
      readonly totalMs: number;
      readonly bytesReceived: number;
      readonly bodyTruncated: boolean;
      readonly insecureTls: boolean;
      readonly metadataAddress: boolean;
    }
  | { readonly kind: "error"; readonly code: string; readonly phase: string }
  | { readonly kind: "warning"; readonly code: string }
  | { readonly kind: "warning_required"; readonly prompt: ApiWarnPromptVM };

export interface ExchangeEnvelopeVM {
  readonly exchangeId: string;
  readonly event: ExchangeEventVM;
}

export interface SendInput {
  readonly workspaceId: string;
  readonly rootName: string;
  readonly path: string;
  /** The unsaved edits to send instead of the file; null sends the file. */
  readonly draft: ApiRequestDraftVM | null;
  /** "" lets the host use the workspace's active environment. */
  readonly environmentName: string;
  /** The confirmation the host handed out with a warning the user accepted; "" for a first try. */
  readonly warningToken: string;
}

export interface ApproveBindingInput {
  readonly workspaceId: string;
  readonly rootName: string;
  readonly environmentName: string;
  readonly binding: ApiSecretBindingVM;
}
