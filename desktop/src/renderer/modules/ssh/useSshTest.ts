// One connection test of a saved configuration, as a state machine for the test panel (FUG-287).
//
// The rules the host review set:
// - A save mode Never secret is consumed by the first attempt that uses it, even one that fails before
//   authentication (for example on an unknown host key). Nothing is remembered between attempts, so every attempt
//   that reports the secret missing asks again.
// - A revoked key has no trust action at all (`canTrust` is false), and nothing here can trust a key the host did
//   not just report for this configuration or its jump. A jump host's key is trusted for the jump configuration, and its
//   secret is handed over by the jump configuration's id: the host takes both by the id of the hop's configuration.
// - Nothing secret is logged or kept: the secret passes through `provide` and is gone.

import { useCallback, useEffect, useRef, useState } from "react";
import {
  applyStep,
  canTrust,
  classifySshError,
  outcomeOf,
  type SshConfigVM,
  type SshFailure,
  type SshStepVM,
  settleSteps,
  type TestOutcome,
  trustTargetId,
  useHostData,
} from "../../data";

export type TestPhase = "idle" | "running" | "done";

export interface SshTestState {
  readonly phase: TestPhase;
  readonly steps: readonly SshStepVM[];
  readonly outcome: TestOutcome | null;
  /** The call itself failed (the host was unreachable, the vault locked); not a failed step. */
  readonly failure: SshFailure | null;
  /** Trust or provide is in flight. */
  readonly busy: boolean;
}

const IDLE: SshTestState = { phase: "idle", steps: [], outcome: null, failure: null, busy: false };

export interface SshTestControls {
  readonly state: SshTestState;
  run(): void;
  /** Trusts the fingerprint of the current host key outcome, then tests again. */
  trust(): void;
  /** Hands save mode Never secrets (by the id of the configuration each is for) to the next attempt, then tests again. */
  provide(secrets: readonly { readonly configId: string; readonly secret: string }[]): void;
  /** Dismisses the outcome without trusting anything. */
  dismiss(): void;
}

/**
 * `saveNonce` counts the successful saves of the form: replacing only the secret changes nothing the settings key can see
 * (`hasSecret` stays true), yet the old result no longer describes what is saved.
 */
export function useSshTest(config: SshConfigVM | undefined, workspaceId: string, saveNonce = 0): SshTestControls {
  const { ssh } = useHostData();
  const [state, setState] = useState<SshTestState>(IDLE);
  const abort = useRef<AbortController | null>(null);
  const live = useRef(true);
  const id = config?.id ?? "";
  // A test belongs to one saved version of one configuration, so a save starts it over. `updatedAtMs` is not the key: trusting a
  // host key moves it too, and the attempt that follows a trust must not be cut off by the list reading that change.
  const version = config
    ? JSON.stringify([
        config.id,
        config.name,
        config.host,
        config.port,
        config.user,
        config.auth,
        config.keyPath,
        config.saveMode,
        config.proxyJumpId,
        config.hasSecret,
        saveNonce,
      ])
    : "";

  // Starting over when the selection or the saved version changes, and ending the stream on unmount.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `version` is the trigger
  useEffect(() => {
    live.current = true;
    abort.current?.abort();
    setState(IDLE);
    return () => {
      live.current = false;
      abort.current?.abort();
    };
  }, [version]);

  const attempt = useCallback(async () => {
    if (id === "") return;
    abort.current?.abort();
    const controller = new AbortController();
    abort.current = controller;
    setState({ phase: "running", steps: [], outcome: null, failure: null, busy: false });
    let seen: readonly SshStepVM[] = [];
    try {
      const result = await ssh.test(
        id,
        workspaceId,
        (step) => {
          seen = applyStep(seen, step);
          if (live.current && !controller.signal.aborted) setState((s) => ({ ...s, steps: seen }));
        },
        controller.signal,
      );
      if (!live.current || controller.signal.aborted) return;
      setState({ phase: "done", steps: settleSteps(seen, result), outcome: outcomeOf(result), failure: null, busy: false });
    } catch (error) {
      if (!live.current || controller.signal.aborted) return;
      setState({ phase: "done", steps: seen, outcome: null, failure: classifySshError(error), busy: false });
    }
  }, [ssh, id, workspaceId]);

  const trust = useCallback(() => {
    const outcome = state.outcome;
    if (!config || !outcome || !canTrust(outcome) || !("fingerprint" in outcome) || state.busy) return;
    setState((s) => ({ ...s, busy: true }));
    void ssh
      .trustHostKey(trustTargetId(config, outcome.hop), workspaceId, outcome.fingerprint)
      .then(() => {
        if (live.current) void attempt();
      })
      .catch((error: unknown) => {
        if (live.current) setState((s) => ({ ...s, busy: false, failure: classifySshError(error) }));
      });
  }, [state.outcome, state.busy, config, workspaceId, ssh, attempt]);

  const provide = useCallback(
    (secrets: readonly { readonly configId: string; readonly secret: string }[]) => {
      if (state.busy) return;
      setState((s) => ({ ...s, busy: true }));
      void (async () => {
        // In order, and each by its own configuration's id. An empty one (a key without a passphrase) is not sent.
        for (const { configId, secret } of secrets) {
          if (secret !== "") await ssh.provideSecret(configId, workspaceId, secret);
        }
      })()
        .then(() => {
          if (live.current) void attempt();
        })
        .catch((error: unknown) => {
          if (live.current) setState((s) => ({ ...s, busy: false, failure: classifySshError(error) }));
        });
    },
    [state.busy, workspaceId, ssh, attempt],
  );

  const dismiss = useCallback(() => {
    abort.current?.abort();
    setState(IDLE);
  }, []);

  return { state, run: () => void attempt(), trust, provide, dismiss };
}
