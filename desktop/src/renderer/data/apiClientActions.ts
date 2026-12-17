// Reads and writes for the API client module (fugue.apiclient.v1, FUG-351): the collection tree, the request files it lists and
// the environments. Every call is classified into an ApiFailure and every answer mapped to a view model. A secret variable
// goes out with its secret's name and never a value; none comes back.

import type { Client } from "@connectrpc/connect";
import type {
  ApiClientService,
  ApiEnvironment,
  ApiEnvironmentRecord,
  ApiRequest,
  ApiRequestRecord,
  ApiRequestSummary,
} from "../../gen/fugue/apiclient/v1/apiclient_pb";
import {
  type ApiCollectionVM,
  type ApiEnvironmentListVM,
  type ApiEnvironmentVM,
  type ApiEnvVariableVM,
  type ApiFolderVM,
  type ApiRequestSummaryVM,
  classifyApiError,
  type SaveEnvironmentInput,
} from "./apiClientTypes";
import { type ApiRequestActions, createApiRequestActions } from "./apiRequestActions";
import { authFromProto, kvFromProto } from "./apiRequestMappers";

const SCHEMA = 1;

export function requestSummaryFromProto(s: ApiRequestSummary): ApiRequestSummaryVM {
  return { path: s.path, id: s.id, name: s.name, protocol: s.protocol, method: s.method.toUpperCase(), version: s.stamp?.version ?? "" };
}

function summaryFromRecord(record: ApiRequestRecord | undefined): ApiRequestSummaryVM {
  if (!record?.request) throw classifyApiError(new Error("empty request response"));
  const target = record.request.target;
  const method = target.case === "http" ? (target.value.method ?? "").toUpperCase() : "";
  return {
    path: record.path,
    id: record.request.id,
    name: record.request.name,
    protocol: record.request.protocol,
    method,
    version: record.stamp?.version ?? "",
  };
}

export function variableFromProto(v: ApiEnvironment["variables"][number]): ApiEnvVariableVM {
  return {
    name: v.name,
    secret: v.secret,
    // The host sends no value for a secret variable; this layer would drop one if it did.
    value: v.secret ? "" : v.value,
    secretRef: v.secret ? v.secretRef : "",
    secretScope: v.secretScope === "workspace" ? "workspace" : "global",
  };
}

export function environmentFromProto(record: ApiEnvironmentRecord): ApiEnvironmentVM {
  const env = record.environment;
  return {
    name: record.name,
    label: env?.envLabel ?? "",
    color: env?.color ?? "",
    variables: (env?.variables ?? []).map(variableFromProto),
    origins: env?.origins ?? [],
    // An absent flag is the design's default: on.
    warnBeforeProdWrites: env?.warnBeforeProdWrites ?? true,
    version: record.stamp?.version ?? "",
  };
}

function folderName(path: string): string {
  return path.split("/").filter(Boolean).at(-1) ?? path;
}

export interface ApiClientActions extends ApiRequestActions {
  list(workspaceId: string, rootName: string): Promise<ApiCollectionVM>;
  /** Writes a new request file at `path`; the host makes the folders above it and gives the request its id. */
  createRequest(workspaceId: string, rootName: string, path: string, name: string): Promise<ApiRequestSummaryVM>;
  /** Changes the request's name and, when `toPath` differs, moves its file so the file name follows the name. */
  rename(workspaceId: string, rootName: string, request: ApiRequestSummaryVM, name: string, toPath: string): Promise<ApiRequestSummaryVM>;
  /** Writes a copy of the request at `toPath` with a new id and the name given. */
  duplicate(workspaceId: string, rootName: string, request: ApiRequestSummaryVM, name: string, toPath: string): Promise<ApiRequestSummaryVM>;
  move(workspaceId: string, rootName: string, request: ApiRequestSummaryVM, toPath: string): Promise<ApiRequestSummaryVM>;
  remove(workspaceId: string, rootName: string, request: ApiRequestSummaryVM): Promise<void>;
  /** The URL text a request file stores, as written (`{{name}}` stays `{{name}}`, a secret variable is never resolved); "" for a request with no HTTP target. */
  getRequestUrl(workspaceId: string, rootName: string, path: string): Promise<string>;
  listEnvironments(workspaceId: string, rootName: string): Promise<ApiEnvironmentListVM>;
  saveEnvironment(workspaceId: string, rootName: string, input: SaveEnvironmentInput): Promise<ApiEnvironmentVM>;
  deleteEnvironment(workspaceId: string, rootName: string, environment: ApiEnvironmentVM): Promise<void>;
  /** "" clears the choice. */
  setActiveEnvironment(workspaceId: string, name: string): Promise<void>;
  getActiveEnvironment(workspaceId: string): Promise<string>;
}

async function plain<T>(call: () => Promise<T>): Promise<T> {
  try {
    return await call();
  } catch (error) {
    throw classifyApiError(error);
  }
}

export function createApiClientActions(client: Client<typeof ApiClientService>): ApiClientActions {
  const readRequest = async (workspaceId: string, rootName: string, path: string): Promise<{ readonly request: ApiRequest; readonly version: string }> => {
    const res = await client.getRequest({ workspaceId, rootName, path });
    if (!res.record?.request) throw classifyApiError(new Error("empty request response"));
    return { request: res.record.request, version: res.record.stamp?.version ?? "" };
  };

  return {
    ...createApiRequestActions(client),
    list: (workspaceId, rootName) =>
      plain(async () => {
        const res = await client.listCollections({ workspaceId, rootName });
        const folders: ApiFolderVM[] = res.folders.map((f) => ({
          path: f.path,
          name: f.folder?.name || folderName(f.path),
          variables: (f.folder?.variables ?? []).map((v) => ({ name: v.name, value: v.value })),
          auth: f.folder?.auth ? authFromProto(f.folder.auth) : null,
          headers: (f.folder?.headers ?? []).map(kvFromProto),
        }));
        return {
          folders,
          requests: res.requests.map(requestSummaryFromProto),
          brokenFiles: res.brokenFiles.map((f) => ({ path: f.path })),
          duplicateIds: res.duplicateIds.map((d) => ({ id: d.id, paths: [...d.paths] })),
        };
      }),
    createRequest: (workspaceId, rootName, path, name) =>
      plain(async () => {
        const res = await client.saveRequest({
          workspaceId,
          rootName,
          path,
          baseVersion: "",
          request: { schema: SCHEMA, name, protocol: "http", target: { case: "http", value: { method: "GET", url: "" } } },
        });
        return summaryFromRecord(res.record);
      }),
    rename: (workspaceId, rootName, request, name, toPath) =>
      plain(async () => {
        const current = await readRequest(workspaceId, rootName, request.path);
        const saved = await client.saveRequest({
          workspaceId,
          rootName,
          path: request.path,
          baseVersion: current.version,
          request: { ...current.request, name },
        });
        if (toPath === request.path) return summaryFromRecord(saved.record);
        const moved = await client.moveRequest({
          workspaceId,
          rootName,
          fromPath: request.path,
          toPath,
          baseVersion: saved.record?.stamp?.version ?? "",
        });
        return summaryFromRecord(moved.record);
      }),
    duplicate: (workspaceId, rootName, request, name, toPath) =>
      plain(async () => {
        const current = await readRequest(workspaceId, rootName, request.path);
        const res = await client.saveRequest({
          workspaceId,
          rootName,
          path: toPath,
          baseVersion: "",
          // An empty id makes the host give the copy its own: history and links follow the id.
          request: { ...current.request, id: "", name },
        });
        return summaryFromRecord(res.record);
      }),
    move: (workspaceId, rootName, request, toPath) =>
      plain(async () => {
        const res = await client.moveRequest({ workspaceId, rootName, fromPath: request.path, toPath, baseVersion: request.version });
        return summaryFromRecord(res.record);
      }),
    getRequestUrl: (workspaceId, rootName, path) =>
      plain(async () => {
        const { request } = await readRequest(workspaceId, rootName, path);
        return request.target.case === "http" ? request.target.value.url : "";
      }),
    remove: (workspaceId, rootName, request) =>
      plain(async () => {
        await client.deleteRequest({ workspaceId, rootName, path: request.path, baseVersion: request.version });
      }),
    listEnvironments: (workspaceId, rootName) =>
      plain(async () => {
        const res = await client.listEnvironments({ workspaceId, rootName });
        return { environments: res.environments.map(environmentFromProto), brokenFiles: res.brokenFiles.map((f) => ({ path: f.path })) };
      }),
    saveEnvironment: (workspaceId, rootName, input) =>
      plain(async () => {
        const res = await client.saveEnvironment({
          workspaceId,
          rootName,
          name: input.name,
          baseVersion: input.version,
          environment: {
            schema: SCHEMA,
            name: input.name,
            envLabel: input.label,
            color: input.color,
            origins: [...input.origins],
            warnBeforeProdWrites: input.warnBeforeProdWrites,
            variables: input.variables.map((v) =>
              v.secret
                ? { name: v.name, secret: true, secretRef: v.secretRef, secretScope: v.secretScope, value: "" }
                : { name: v.name, secret: false, value: v.value, secretRef: "", secretScope: "" },
            ),
          },
        });
        if (!res.record) throw classifyApiError(new Error("empty environment response"));
        return environmentFromProto(res.record);
      }),
    deleteEnvironment: (workspaceId, rootName, environment) =>
      plain(async () => {
        await client.deleteEnvironment({ workspaceId, rootName, name: environment.name, baseVersion: environment.version });
      }),
    setActiveEnvironment: (workspaceId, name) =>
      plain(async () => {
        await client.setActiveEnvironment({ workspaceId, environmentName: name });
      }),
    getActiveEnvironment: (workspaceId) =>
      plain(async () => {
        const res = await client.getActiveEnvironment({ workspaceId });
        return res.environmentName;
      }),
  };
}
