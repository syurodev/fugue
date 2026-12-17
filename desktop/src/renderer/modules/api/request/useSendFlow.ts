// Send, Cancel and what stands between them (FUG-352, api-client.mdx §5.1, §5.4, AC-21). The flow owns one exchange at a time: the host's
// events fold into `run`; a `warn` outcome waits for the user's confirmation before anything is sent; a secret the user has not approved
// for this environment opens the approval dialog. The exchange keeps the environment it started with.

import { useCallback, useEffect, useRef, useState } from "react";
import { type ApiFailure, type ApiFolderVM, type ApiRequestDraftVM, type ApiSecretBindingVM, classifyApiError, useHostData } from "../../../data";
import type { ApiScope } from "../useApiScope";
import { parseBindingMessage } from "./model/hostMessages";
import { failed, IDLE, isRunning, type RunState, reduceRun, STARTING } from "./model/sendModel";
import { readable, receivingHosts, usedSecrets, type VariableIndex } from "./model/variables";

/** What the approval dialog shows: the secrets a send would open for the first time, the environment they belong to and who receives them. */
export interface ApprovalRequest {
  readonly environment: string;
  readonly secrets: readonly { readonly variable: string; readonly binding: ApiSecretBindingVM }[];
  readonly hosts: readonly string[];
  /** False when no receiving host could be worked out: Approve is then refused, because the user could not know where the secret goes. */
  readonly hostsKnown: boolean;
  /** The host's own sentence, shown when its secrets or hosts could not be read from it. */
  readonly detail: string;
}

export interface SendFlow {
  readonly run: RunState;
  readonly running: boolean;
  /** The failure of the last attempt, kept apart from `run` so a refusal before any exchange still has a place to show. */
  readonly failure: ApiFailure | null;
  readonly approval: ApprovalRequest | null;
  readonly approving: boolean;
  send(): void;
  cancel(): void;
  /** The user confirmed the warning dialog: send again with the host's token. */
  confirmWarning(): void;
  dismissWarning(): void;
  approve(): Promise<void>;
  dismissApproval(): void;
  /** Opens the dialog again for the last send a secret stopped. */
  reviewApproval(): void;
}

export interface SendFlowInput {
  readonly scope: ApiScope;
  readonly path: string;
  readonly draft: ApiRequestDraftVM | null;
  /** The unsaved edits are what is sent; the saved file is sent when there are none. */
  readonly dirty: boolean;
  readonly environmentName: string;
  readonly index: VariableIndex;
  /** The folders above the request, root first: their auth and headers are part of what is sent. */
  readonly chain: readonly ApiFolderVM[];
}

export function useSendFlow(input: SendFlowInput): SendFlow {
  const { apiClient } = useHostData();
  const [run, setRun] = useState<RunState>(IDLE);
  const [failure, setFailure] = useState<ApiFailure | null>(null);
  const [asked, setAsked] = useState<ApprovalRequest | null>(null);
  const [approvalOpen, setApprovalOpen] = useState(false);
  const [approving, setApproving] = useState(false);
  const approval = approvalOpen ? asked : null;
  const live = useRef({ input, run, approval: asked });
  live.current = { input, run, approval: asked };
  const alive = useRef(true);
  const control = useRef<{ busy: boolean; abort: AbortController | null; exchangeId: string }>({ busy: false, abort: null, exchangeId: "" });

  // Leaving the editor with an exchange running stops it: it would otherwise keep its slot on the host with nobody reading it.
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      const { abort, exchangeId } = control.current;
      if (!abort) return;
      if (exchangeId === "") abort.abort();
      else void apiClient.cancel(exchangeId).catch(() => abort.abort());
    };
  }, [apiClient]);

  const begin = useCallback(
    async (warningToken: string, environmentName: string): Promise<void> => {
      const { scope, path, draft, dirty, index, chain } = live.current.input;
      if (control.current.busy || !draft) return;
      const abort = new AbortController();
      control.current = { busy: true, abort, exchangeId: "" };
      setFailure(null);
      setRun(STARTING);
      try {
        await apiClient.send(
          {
            workspaceId: scope.workspaceId,
            rootName: scope.rootName,
            path,
            draft: dirty ? draft : null,
            environmentName,
            warningToken,
          },
          (envelope) => {
            if (envelope.exchangeId !== "") control.current.exchangeId = envelope.exchangeId;
            if (alive.current) setRun((state) => reduceRun(state, envelope));
          },
          abort.signal,
        );
        if (alive.current)
          setRun((state) =>
            state.phase === "starting" || state.phase === "running" ? failed(state, classifyApiError(new Error("stream ended early"))) : state,
          );
      } catch (error) {
        if (!alive.current) return;
        const refused = classifyApiError(error);
        setFailure(refused);
        setRun((state) => failed(state, refused));
        if (refused.kind === "secret_binding_unapproved") {
          const bindings = await apiClient.listSecretBindings(scope.workspaceId, scope.rootName, environmentName).catch(() => []);
          const request = approvalFor(refused, environmentName, draft, index, chain, bindings);
          if (alive.current && request) {
            setAsked(request);
            setApprovalOpen(true);
          }
        }
      } finally {
        control.current = { busy: false, abort: null, exchangeId: "" };
      }
    },
    [apiClient],
  );

  const cancel = useCallback(() => {
    const { abort, exchangeId } = control.current;
    if (!abort) return;
    // The host stops the exchange and ends the stream with the canceled event. Before its id is known, there is nothing to ask the host: closing the stream does it.
    if (exchangeId === "") abort.abort();
    else void apiClient.cancel(exchangeId).catch(() => abort.abort());
  }, [apiClient]);

  const send = useCallback(() => {
    void begin("", live.current.input.environmentName);
  }, [begin]);

  const confirmWarning = useCallback(() => {
    const prompt = live.current.run.prompt;
    if (!prompt) return;
    setRun((state) => ({ ...state, prompt: null }));
    void begin(prompt.token, prompt.envName);
  }, [begin]);

  const dismissWarning = useCallback(() => setRun(IDLE), []);

  const approve = useCallback(async () => {
    const asked = live.current.approval;
    if (!asked || !asked.hostsKnown) return;
    setApproving(true);
    try {
      const { scope } = live.current.input;
      for (const item of asked.secrets) {
        await apiClient.approveSecretBinding({
          workspaceId: scope.workspaceId,
          rootName: scope.rootName,
          environmentName: asked.environment,
          binding: item.binding,
        });
      }
      setApprovalOpen(false);
      setApproving(false);
      await begin("", asked.environment);
    } catch (error) {
      setFailure(classifyApiError(error));
      setApproving(false);
    }
  }, [apiClient, begin]);

  return {
    run,
    running: isRunning(run),
    failure,
    approval,
    approving,
    send,
    cancel,
    confirmWarning,
    dismissWarning,
    approve,
    dismissApproval: () => setApprovalOpen(false),
    reviewApproval: () => setApprovalOpen(asked !== null),
  };
}

/**
 * What the approval dialog shows. The host's own sentence is the source when it can be read: it names the secrets and the hosts after the
 * folders above the request were applied. Otherwise the request is read here, folders included, and a request this editor cannot read in
 * full, or one with no host to name, is not approvable from here.
 */
function approvalFor(
  refused: ApiFailure,
  environment: string,
  draft: ApiRequestDraftVM,
  index: VariableIndex,
  chain: readonly ApiFolderVM[],
  bindings: readonly ApiSecretBindingVM[],
): ApprovalRequest | null {
  const named = parseBindingMessage(refused.detail);
  if (named) {
    return {
      environment: named.environment || environment,
      secrets: named.secrets.map((s) => ({ variable: s.variable, binding: { variableName: s.variable, secretRef: s.secretRef, secretScope: s.secretScope } })),
      hosts: named.hosts,
      hostsKnown: named.hosts.length > 0,
      detail: "",
    };
  }
  const approved = new Set(bindings.map((b) => `${b.variableName}\u0000${b.secretRef}\u0000${b.secretScope}`));
  const pending = usedSecrets(draft, index, chain)
    .filter((s) => !approved.has(`${s.name}\u0000${s.secretRef}\u0000${s.secretScope}`))
    .map((s) => ({ variable: s.name, binding: { variableName: s.name, secretRef: s.secretRef, secretScope: s.secretScope } }));
  const hosts = receivingHosts(draft.url, index);
  if (pending.length === 0 && readable(draft, chain)) return null;
  return { environment, secrets: pending, hosts, hostsKnown: hosts.length > 0 && readable(draft, chain) && pending.length > 0, detail: refused.detail };
}
