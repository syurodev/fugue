// One connection test of a saved configuration, as a state machine for the test panel (FUG-287).
//
// The rules the host review set:
// - A save mode Never secret is consumed by the first attempt that uses it, even one that fails before
//   authentication (for example on an unknown host key). Nothing is remembered between attempts, so every attempt
//   that reports the secret missing asks again.
// - A revoked key has no trust action at all (`canTrust` is false), and nothing here can trust a key the host did
//   not just report for this configuration or its jump.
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
  /** Hands a save mode Never secret to the next attempt, then tests again. */
  provide(secret: string): void;
  /** Dismisses the outcome without trusting anything. */
  dismiss(): void;
}

export function useSshTest(config: SshConfigVM | undefined, workspaceId: string): SshTestControls {
  const { ssh } = useHostData();
  const [state, setState] = useState<SshTestState>(IDLE);
  const abort = useRef<AbortController | null>(null);
  const live = useRef(true);
  const id = config?.id ?? "";

  // A test of another configuration is not this one's: starting over when the selection changes, and ending the stream on unmount.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `id` is the trigger
  useEffect(() => {
    live.current = true;
    setState(IDLE);
    return () => {
      live.current = false;
      abort.current?.abort();
    };
  }, [id]);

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
    if (!outcome || !canTrust(outcome) || !("fingerprint" in outcome) || state.busy) return;
    // A jump host's key belongs to the jump configuration.
    const target = outcome.hop === "jump" && config?.proxyJumpId ? config.proxyJumpId : id;
    setState((s) => ({ ...s, busy: true }));
    void ssh
      .trustHostKey(target, workspaceId, outcome.fingerprint)
      .then(() => attempt())
      .catch((error: unknown) => {
        if (live.current) setState((s) => ({ ...s, busy: false, failure: classifySshError(error) }));
      });
  }, [state.outcome, state.busy, config?.proxyJumpId, id, workspaceId, ssh, attempt]);

  const provide = useCallback(
    (secret: string) => {
      if (state.busy) return;
      setState((s) => ({ ...s, busy: true }));
      void ssh
        .provideSecret(id, workspaceId, secret)
        .then(() => attempt())
        .catch((error: unknown) => {
          if (live.current) setState((s) => ({ ...s, busy: false, failure: classifySshError(error) }));
        });
    },
    [state.busy, id, workspaceId, ssh, attempt],
  );

  const dismiss = useCallback(() => {
    abort.current?.abort();
    setState(IDLE);
  }, []);

  return { state, run: () => void attempt(), trust, provide, dismiss };
}
