// The variables a request can use and what the screen says about them (api-client.mdx §5.4, §6, AC-21). Everything here is computed from the
// active environment's variables as the host lists them, which carry no secret value: a secret variable is a name and the secret it
// uses, so a preview can only ever show `{{name}}` for it. The host resolves a name in this order and so does this file: the
// environment, then the folders from the root down to the request's own, then the request (internal/apiclient/resolver.go buildVarScope).

import { type TemplateDescription, templateRefs } from "../../../../../kit";
import type { ApiAuthVM, ApiEnvironmentVM, ApiFolderVM, ApiKvVM, ApiRequestDraftVM } from "../../../../data";

export interface VariableInfo {
  readonly secret: boolean;
  /** "" for a secret variable. */
  readonly value: string;
  readonly secretRef: string;
  readonly secretScope: "global" | "workspace";
}

export interface VariableIndex {
  readonly environment: string;
  readonly variables: ReadonlyMap<string, VariableInfo>;
}

export const NO_VARIABLES: VariableIndex = { environment: "", variables: new Map() };

/** The folders a request file sits under, root first: the ones whose directory is the request's directory or one above it. */
export function folderChain(folders: readonly ApiFolderVM[], requestPath: string): ApiFolderVM[] {
  const dir = (file: string) => file.slice(0, Math.max(0, file.lastIndexOf("/")));
  const requestDir = dir(requestPath);
  return folders
    .filter((f) => {
      const d = dir(f.path);
      return requestDir === d || requestDir.startsWith(`${d}/`);
    })
    .sort((a, b) => dir(a.path).length - dir(b.path).length);
}

/** The variables of the active environment, under the folders' and the request's own: the nearer one wins, as the host resolves it. A folder or request variable is never secret. */
export function indexOf(
  environment: ApiEnvironmentVM | undefined,
  own: readonly { readonly name: string; readonly value: string }[] = [],
  chain: readonly ApiFolderVM[] = [],
): VariableIndex {
  const variables = new Map<string, VariableInfo>();
  for (const v of environment?.variables ?? []) {
    // A secret never carries a value into the index, whatever the list held.
    variables.set(v.name, { secret: v.secret, value: v.secret ? "" : v.value, secretRef: v.secret ? v.secretRef : "", secretScope: v.secretScope });
  }
  for (const folder of chain) for (const v of folder.variables) variables.set(v.name, { secret: false, value: v.value, secretRef: "", secretScope: "global" });
  for (const v of own) variables.set(v.name, { secret: false, value: v.value, secretRef: "", secretScope: "global" });
  return { environment: environment?.name ?? "", variables };
}

/** How a reference is drawn and what its hover says: a value, a lock with the name only, or that nothing defines it. */
export function describeVariable(index: VariableIndex, name: string): TemplateDescription {
  const found = index.variables.get(name);
  if (found?.secret) return { tone: "secret", hover: name };
  if (found) return { tone: "plain", hover: found.value === "" ? `${name} is empty` : `${name} = ${found.value}` };
  return { tone: "missing", hover: index.environment === "" ? `${name}: no environment is chosen` : `${name} is not defined in ${index.environment}` };
}

const enabledText = (list: readonly { readonly key: string; readonly value: string; readonly enabled: boolean }[]): string[] =>
  list.filter((kv) => kv.enabled).flatMap((kv) => [kv.key, kv.value]);

/** The auth the host sends with: the request's own, or when it inherits the nearest folder's that is not itself inherit. */
export function effectiveAuth(draft: ApiRequestDraftVM, chain: readonly ApiFolderVM[]): ApiAuthVM | null {
  if (draft.auth.type !== "inherit") return draft.auth;
  for (let i = chain.length - 1; i >= 0; i--) {
    const auth = chain[i]?.auth;
    if (auth && auth.type !== "inherit") return auth;
  }
  return null;
}

/** The headers the host sends: the folders' from the root down, a request header replacing one of the same name. */
function effectiveHeaders(draft: ApiRequestDraftVM, chain: readonly ApiFolderVM[]): readonly ApiKvVM[] {
  const merged = new Map<string, ApiKvVM>();
  for (const list of [...chain.map((f) => f.headers), draft.headers]) for (const h of list) merged.set(h.key.trim().toLowerCase(), h);
  return [...merged.values()];
}

/** False when a part of the request is one this editor cannot read (a GraphQL body, an auth type from a newer host): which secrets it uses is then not known here. */
export function readable(draft: ApiRequestDraftVM, chain: readonly ApiFolderVM[]): boolean {
  return draft.body.kind !== "unsupported" && effectiveAuth(draft, chain)?.type !== "unsupported";
}

function authText(auth: ApiAuthVM | null): string[] {
  if (!auth) return [];
  switch (auth.type) {
    case "basic":
      return [auth.username, auth.password];
    case "bearer":
      return [auth.token];
    case "api_key":
      return [auth.apiKeyName, auth.apiKeyValue];
    default:
      return [];
  }
}

function bodyText(draft: ApiRequestDraftVM): string[] {
  const { body } = draft;
  switch (body.kind) {
    case "text":
    case "json":
    case "xml":
      return [body.text];
    case "form_urlencoded":
      return enabledText(body.form);
    case "multipart":
      return body.multipart.filter((p) => p.enabled).flatMap((p) => [p.name, p.value, p.filePath]);
    case "file":
      return [body.filePath];
    default:
      return [];
  }
}

/** Every variable the request refers to, in order of first use. A disabled row or a field of another auth type is not sent, so it counts for nothing. */
export function usedVariables(draft: ApiRequestDraftVM, chain: readonly ApiFolderVM[] = []): string[] {
  const texts = [
    draft.url,
    ...enabledText(draft.query),
    ...enabledText(effectiveHeaders(draft, chain)),
    ...authText(effectiveAuth(draft, chain)),
    ...bodyText(draft),
  ];
  const names = new Set<string>();
  for (const text of texts) for (const ref of templateRefs(text)) names.add(ref.name);
  return [...names];
}

/** The names the request uses that neither its own variables nor the environment define (the index holds both). */
export function undefinedVariables(draft: ApiRequestDraftVM, index: VariableIndex, chain: readonly ApiFolderVM[] = []): string[] {
  return usedVariables(draft, chain).filter((n) => !index.variables.has(n));
}

/** The secret variables the request uses, with the secret each one points at. */
export function usedSecrets(
  draft: ApiRequestDraftVM,
  index: VariableIndex,
  chain: readonly ApiFolderVM[] = [],
): { readonly name: string; readonly secretRef: string; readonly secretScope: "global" | "workspace" }[] {
  return usedVariables(draft, chain).flatMap((name) => {
    const info = index.variables.get(name);
    return info?.secret ? [{ name, secretRef: info.secretRef, secretScope: info.secretScope }] : [];
  });
}

/** `url` with every non-secret variable replaced; a secret or undefined one stays `{{name}}`, as the host's display does. */
export function substituteUrl(url: string, index: VariableIndex): string {
  let out = "";
  let last = 0;
  for (const ref of templateRefs(url)) {
    const info = index.variables.get(ref.name);
    out += url.slice(last, ref.from) + (info && !info.secret ? info.value : url.slice(ref.from, ref.to));
    last = ref.to;
  }
  return out + url.slice(last);
}

/** The hosts that would receive a secret: the host of the substituted URL. Redirects are not followed here, and a URL that does not parse has none. */
export function receivingHosts(url: string, index: VariableIndex): string[] {
  try {
    const host = new URL(substituteUrl(url, index)).host;
    return host === "" ? [] : [host];
  } catch {
    return [];
  }
}
