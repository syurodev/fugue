// The send side of the in-memory API host (FUG-352): Send as a server stream, Cancel and the secret bindings of AC-21. It answers the
// way the real host does at the points the screens depend on: a variable no one defined stops the send before it starts, so does a
// secret whose binding the user has not approved (the refusal names no variable: the host's free text never reaches the renderer), a
// write to a `prod` environment asks first with a token, and a stream ends with `closed` or an `error` event. It never holds a secret value.

import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { Code, ConnectError, type HandlerContext } from "@connectrpc/connect";
import {
  type ApiEnvironment,
  type ApiFolder,
  type ApiKeyValue,
  type ApiRequest,
  ApproveSecretBindingResponseSchema,
  type CancelRequest,
  CancelResponseSchema,
  ListSecretBindingsResponseSchema,
  type SendRequest,
  type SendResponse,
  SendResponseSchema,
} from "../../gen/fugue/apiclient/v1/apiclient_pb";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";

export interface ApiFakeSendRecord {
  /** Every Send, by what it carried: never a header value, never a body. */
  readonly sends: {
    path: string;
    inline: boolean;
    environment: string;
    warningToken: string;
    method: string;
    url: string;
    resolvedUrl: string;
    authType: string;
  }[];
  readonly cancels: string[];
  readonly approvals: { environment: string; variable: string; secretRef: string; scope: string }[];
}

export interface ApiFakeSendControl {
  /** The next stream stays open after `received` until `finishHeld()` or a Cancel. */
  holdNextSend(): void;
  finishHeld(): void;
  /** Every send that uses a secret variable fails as if the vault were locked. */
  lockVault(): void;
  /** The next send answers this status and body text. */
  respondWith(status: number, body: string): void;
  /** Forgets every approved binding. */
  forgetBindings(): void;
}

export interface FakeSendDeps {
  readonly stored: (path: string) => ApiRequest | undefined;
  readonly environment: (name: string) => { readonly environment: ApiEnvironment | undefined } | undefined;
  readonly active: () => string;
  /** The folders above a request file, root first, as the host would load them. */
  readonly folders: (requestPath: string) => readonly ApiFolder[];
  /** Names in the secret store, by scope, so a missing secret is found. */
  readonly secretNames: ReadonlySet<string>;
  readonly approved: readonly string[];
}

const REF = /\{\{\s*([A-Za-z_][\w.-]*)\s*\}\}/g;

function hostError(code: Code, publicCode: string, text = "fake host refusal"): ConnectError {
  return new ConnectError(text, code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);
}

const bindingKey = (env: string, variable: string, ref: string, scope: string) => `${env}\u0000${variable}\u0000${ref}\u0000${scope}`;

function namesIn(text: string): string[] {
  return [...text.matchAll(REF)].map((m) => m[1] ?? "");
}

/** The auth type the host would apply: the request's own unless it inherits, else the nearest folder's. */
function textsAuthType(request: ApiRequest, folders: readonly ApiFolder[]): string {
  const own = request.auth?.type ?? "";
  if (own !== "" && own !== "inherit") return own;
  return [...folders].reverse().find((f) => f.auth && f.auth.type !== "" && f.auth.type !== "inherit")?.auth?.type ?? "none";
}

/** The host compares a label as text; the preview drops control and format characters first so a hostile label still reaches the warn dialog. */
function withoutHiddenCharacters(text: string): string {
  return [...text]
    .filter((c) => {
      const code = c.codePointAt(0) ?? 0;
      return code > 0x1f && !(code >= 0x200b && code <= 0x200f) && !(code >= 0x202a && code <= 0x202e);
    })
    .join("");
}

function textsOf(request: ApiRequest, folders: readonly ApiFolder[]): string[] {
  const inherited = [...folders].reverse().find((f) => f.auth && f.auth.type !== "" && f.auth.type !== "inherit")?.auth;
  const requestAuth = request.auth && request.auth.type !== "" && request.auth.type !== "inherit" ? request.auth : inherited;
  const merged = new Map<string, ApiKeyValue>();
  for (const list of [...folders.map((f) => f.headers), request.target.case === "http" ? request.target.value.headers : []]) {
    for (const h of list) merged.set(h.key.trim().toLowerCase(), h);
  }
  const http = request.target.case === "http" ? request.target.value : undefined;
  const kv = (list: readonly ApiKeyValue[] | undefined) => (list ?? []).filter((k) => k.enabled !== false).flatMap((k) => [k.key, k.value]);
  const auth = requestAuth;
  return [
    http?.url ?? "",
    ...kv(http?.query),
    ...kv([...merged.values()]),
    auth?.token ?? "",
    auth?.username ?? "",
    auth?.password ?? "",
    auth?.apiKeyValue ?? "",
    http?.body?.text ?? "",
  ];
}

export function createFakeSender(deps: FakeSendDeps) {
  const approved = new Set<string>(deps.approved);
  const record: ApiFakeSendRecord = { sends: [], cancels: [], approvals: [] };
  let hold = false;
  let release: (() => void) | null = null;
  let vaultLocked = false;
  let reply: { status: number; body: string } | null = null;
  let exchanges = 0;
  const running = new Map<string, () => void>();

  const control: ApiFakeSendControl = {
    holdNextSend: () => {
      hold = true;
    },
    finishHeld: () => release?.(),
    lockVault: () => {
      vaultLocked = true;
    },
    respondWith: (status, body) => {
      reply = { status, body };
    },
    forgetBindings: () => approved.clear(),
  };

  function effective(msg: SendRequest): ApiRequest {
    const inline = msg.inlineRequest;
    if (inline) return inline;
    const stored = deps.stored(msg.path);
    if (!stored) throw hostError(Code.NotFound, "apiclient.not_found");
    return stored;
  }

  /** The substituted URL: a plain variable gives its value and a secret one stays `{{name}}`. */
  function display(url: string, env: ApiEnvironment | undefined, own: ApiRequest, folders: readonly ApiFolder[]): string {
    return url.replace(REF, (whole, name: string) => scope(env, own, folders).plain.get(name) ?? whole);
  }

  /** The host's order: the environment, then the folders from the root down, then the request. A folder or request variable is never secret. */
  function scope(env: ApiEnvironment | undefined, own: ApiRequest, folders: readonly ApiFolder[]) {
    const plain = new Map((env?.variables ?? []).filter((v) => !v.secret).map((v) => [v.name, v.value]));
    const secret = new Map((env?.variables ?? []).filter((v) => v.secret).map((v) => [v.name, v]));
    for (const list of [...folders.map((f) => f.variables), own.variables]) {
      for (const v of list) {
        plain.set(v.name, v.value);
        secret.delete(v.name);
      }
    }
    return { plain, secret };
  }

  function checkVariables(request: ApiRequest, env: ApiEnvironment | undefined, envName: string, folders: readonly ApiFolder[], requestUrl: string) {
    const { plain, secret } = scope(env, request, folders);
    const used = [...new Set(textsOf(request, folders).flatMap(namesIn))];
    const missing = used.find((n) => !plain.has(n) && !secret.has(n));
    if (missing !== undefined) throw hostError(Code.InvalidArgument, "apiclient.missing_variable", `variable "${missing}" is not defined`);
    const secrets = used.flatMap((n) => secret.get(n) ?? []);
    if (secrets.length === 0) return;
    // AC-21 first: nothing is opened from the vault before the user approved where it goes.
    const unapproved = secrets.filter((v) => !approved.has(bindingKey(envName, v.name, v.secretRef, v.secretScope)));
    if (unapproved.length > 0) {
      const shown = display(requestUrl, env, request, folders);
      let host = "";
      try {
        host = new URL(shown).host;
      } catch {
        host = "";
      }
      const parts = unapproved.map((v) => `${v.name} (ref=${v.secretRef}, scope=${v.secretScope})`).join(", ");
      throw hostError(
        Code.FailedPrecondition,
        "apiclient.secret_binding_unapproved",
        `secret binding approval required for root "" environment "${envName}": ${parts} would be sent to ${host === "" ? "unknown host" : host}`,
      );
    }
    if (vaultLocked) throw hostError(Code.FailedPrecondition, "apiclient.vault_locked");
    if (secrets.some((v) => !deps.secretNames.has(v.secretRef))) throw hostError(Code.NotFound, "apiclient.secret_not_found");
  }

  const message = (exchangeId: string, kind: string, event: MessageInitShape<typeof SendResponseSchema>["event"]): SendResponse =>
    create(SendResponseSchema, { exchangeId, kind, timestampMs: 1n, event });

  async function* send(msg: SendRequest, ctx: HandlerContext): AsyncGenerator<SendResponse> {
    const request = effective(msg);
    const envName = msg.environmentName || deps.active();
    const env = envName === "" ? undefined : deps.environment(envName)?.environment;
    const http = request.target.case === "http" ? request.target.value : undefined;
    const method = (http?.method ?? "GET").toUpperCase();
    const entry = {
      path: msg.path,
      inline: msg.inlineRequest !== undefined,
      environment: envName,
      warningToken: msg.warningConfirmationToken,
      method,
      url: http?.url ?? "",
      resolvedUrl: "",
      authType: "",
    };
    record.sends.push(entry);
    const folders = deps.folders(msg.path);
    checkVariables(request, env, envName, folders, http?.url ?? "");
    const shown = display(http?.url ?? "", env, request, folders);
    entry.resolvedUrl = shown;
    entry.authType = textsAuthType(request, folders);
    const id = `ex-${++exchanges}`;
    const prodWrite =
      withoutHiddenCharacters(env?.envLabel ?? "").toLowerCase() === "prod" &&
      env?.warnBeforeProdWrites !== false &&
      ["POST", "PUT", "PATCH", "DELETE"].includes(method);
    if (prodWrite && msg.warningConfirmationToken !== "fake-confirmation") {
      yield message(id, "warning_required", {
        case: "warningRequired",
        value: {
          method,
          displayUrl: shown,
          envLabel: env?.envLabel ?? "",
          envName,
          confirmationToken: "fake-confirmation",
          warnings: [{ code: "prod_write", message: "writes to prod", canDisable: true }],
        },
      });
      return;
    }
    yield message(id, "started", { case: "started", value: { protocol: "http", method, displayUrl: shown, envName, envLabel: env?.envLabel ?? "" } });
    yield message(id, "connected", { case: "connected", value: { protocolUsed: "HTTP/1.1", insecureTls: http?.settings?.verifyTls === false } });
    yield message(id, "sent", { case: "sent", value: { method, bytesSent: 0n, protocolUsed: "HTTP/1.1" } });
    const answer = reply ?? { status: 200, body: '{"ok":true}' };
    reply = null;
    const held = hold;
    hold = false;
    yield message(id, "received", {
      case: "received",
      value: {
        isHead: true,
        statusCode: answer.status,
        statusText: answer.status === 200 ? "OK" : "",
        headers: [{ key: "Content-Type", value: "application/json" }],
        chunk: new TextEncoder().encode(answer.body),
      },
    });
    if (held) {
      const canceled = await new Promise<boolean>((resolve) => {
        release = () => resolve(false);
        running.set(id, () => resolve(true));
        ctx.signal.addEventListener("abort", () => resolve(true), { once: true });
      });
      running.delete(id);
      release = null;
      if (canceled) {
        yield message(id, "error", { case: "error", value: { code: "apiclient.canceled", phase: "receive", message: "canceled" } });
        return;
      }
    }
    yield message(id, "closed", {
      case: "closed",
      value: { statusCode: answer.status, timings: { totalMs: 12n }, bytesReceived: BigInt(answer.body.length) },
    });
  }

  return {
    control,
    record,
    send,
    cancel: (req: CancelRequest) => {
      record.cancels.push(req.exchangeId);
      const stop = running.get(req.exchangeId);
      stop?.();
      return create(CancelResponseSchema, { canceled: stop !== undefined });
    },
    listBindings: (env: string) =>
      create(ListSecretBindingsResponseSchema, {
        bindings: [...approved]
          .filter((k) => k.startsWith(`${env}\u0000`))
          .map((k) => {
            const [environmentName = "", variableName = "", secretRef = "", secretScope = ""] = k.split("\u0000");
            return { environmentName, variableName, secretRef, secretScope, approvedAtMs: 1n };
          }),
      }),
    approve: (req: { environmentName: string; variableName: string; secretRef: string; secretScope: string }) => {
      record.approvals.push({ environment: req.environmentName, variable: req.variableName, secretRef: req.secretRef, scope: req.secretScope });
      approved.add(bindingKey(req.environmentName, req.variableName, req.secretRef, req.secretScope));
      return create(ApproveSecretBindingResponseSchema, { binding: { ...req, approvedAtMs: 1n } });
    },
  };
}
