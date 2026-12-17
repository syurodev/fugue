// Reading, writing and sending one request (fugue.apiclient.v1, FUG-352). Every call is classified into an ApiFailure. Send is the one
// server-streaming call: it hands each event to the caller as it arrives and settles when the stream ends. Nothing here makes a network
// request of its own: the host sends, the renderer only listens.

import type { Client } from "@connectrpc/connect";
import type { ApiClientService } from "../../gen/fugue/apiclient/v1/apiclient_pb";
import { classifyApiError } from "./apiClientTypes";
import { bindingFromProto, draftFromRequest, exchangeFromProto, requestFromDraft } from "./apiRequestMappers";
import type { ApiRequestDocVM, ApiRequestDraftVM, ApiSecretBindingVM, ApproveBindingInput, ExchangeEnvelopeVM, SendInput } from "./apiRequestTypes";

export interface ApiRequestActions {
  getRequestDoc(workspaceId: string, rootName: string, path: string): Promise<ApiRequestDocVM>;
  /** Writes the draft over the file the stamp names. A file that changed since is a `conflict` failure. */
  saveRequestDoc(workspaceId: string, rootName: string, path: string, baseVersion: string, draft: ApiRequestDraftVM): Promise<ApiRequestDocVM>;
  /** Streams the exchange. Resolves when the stream ends; rejects with an ApiFailure when the host refuses before it starts or the stream breaks. */
  send(input: SendInput, onEvent: (event: ExchangeEnvelopeVM) => void, signal?: AbortSignal): Promise<void>;
  /** True when the host stopped a running exchange. */
  cancel(exchangeId: string): Promise<boolean>;
  listSecretBindings(workspaceId: string, rootName: string, environmentName: string): Promise<readonly ApiSecretBindingVM[]>;
  approveSecretBinding(input: ApproveBindingInput): Promise<ApiSecretBindingVM>;
}

async function plain<T>(call: () => Promise<T>): Promise<T> {
  try {
    return await call();
  } catch (error) {
    throw classifyApiError(error);
  }
}

function docOf(record: { path: string; stamp?: { version: string }; request?: Parameters<typeof draftFromRequest>[0] } | undefined): ApiRequestDocVM {
  if (!record?.request) throw classifyApiError(new Error("empty request response"));
  return { path: record.path, version: record.stamp?.version ?? "", draft: draftFromRequest(record.request) };
}

export function createApiRequestActions(client: Client<typeof ApiClientService>): ApiRequestActions {
  return {
    getRequestDoc: (workspaceId, rootName, path) => plain(async () => docOf((await client.getRequest({ workspaceId, rootName, path })).record)),
    saveRequestDoc: (workspaceId, rootName, path, baseVersion, draft) =>
      plain(async () => docOf((await client.saveRequest({ workspaceId, rootName, path, baseVersion, request: requestFromDraft(draft) })).record)),
    send: (input, onEvent, signal) =>
      plain(async () => {
        // One decoder for the whole stream, so a character split across two chunks is decoded whole.
        const decoder = new TextDecoder("utf-8", { fatal: false });
        const stream = client.send(
          {
            workspaceId: input.workspaceId,
            rootName: input.rootName,
            path: input.path,
            environmentName: input.environmentName,
            warningConfirmationToken: input.warningToken,
            ...(input.draft ? { inlineRequest: requestFromDraft(input.draft) } : {}),
          },
          signal ? { signal } : undefined,
        );
        for await (const message of stream) {
          const event = exchangeFromProto(message, decoder);
          if (event) onEvent(event);
        }
      }),
    cancel: (exchangeId) => plain(async () => (await client.cancel({ exchangeId })).canceled),
    listSecretBindings: (workspaceId, rootName, environmentName) =>
      plain(async () => (await client.listSecretBindings({ workspaceId, rootName, environmentName })).bindings.map(bindingFromProto)),
    approveSecretBinding: (input) =>
      plain(async () => {
        const res = await client.approveSecretBinding({
          workspaceId: input.workspaceId,
          rootName: input.rootName,
          environmentName: input.environmentName,
          variableName: input.binding.variableName,
          secretRef: input.binding.secretRef,
          secretScope: input.binding.secretScope,
        });
        if (!res.binding) throw classifyApiError(new Error("empty binding response"));
        return bindingFromProto(res.binding);
      }),
  };
}
