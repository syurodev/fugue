// One connection test of the draft as the form shows it, as a state machine for the test panel (FUG-291). The test runs the
// unsaved draft: nothing is saved. Typed secrets are handed to the call and are not kept here.

import { useCallback, useEffect, useRef, useState } from "react";
import { classifyDbError, type DbConnectionVM, type DbFailure, type DbStepVM, type DbTestResultVM, useHostData } from "../../data";
import { applyDbStep, settleDbSteps } from "./model/databaseTest";

export type TestPhase = "idle" | "running" | "done";

export interface DbTestState {
  readonly phase: TestPhase;
  readonly steps: readonly DbStepVM[];
  readonly result: DbTestResultVM | null;
  /** The call itself failed (the host was unreachable, the vault locked); not a failed step. */
  readonly failure: DbFailure | null;
}

const IDLE: DbTestState = { phase: "idle", steps: [], result: null, failure: null };

export interface DbTestControls {
  readonly state: DbTestState;
  run(connection: DbConnectionVM, secrets: { readonly password: string; readonly keyPassword: string; readonly pendingId: string }): void;
  dismiss(): void;
}

/** `resetKey` changes when the draft does, so a result never describes settings that are no longer on screen. */
export function useDbTest(workspaceId: string, resetKey: string): DbTestControls {
  const { database } = useHostData();
  const [state, setState] = useState<DbTestState>(IDLE);
  const abort = useRef<AbortController | null>(null);
  const live = useRef(true);

  // biome-ignore lint/correctness/useExhaustiveDependencies: `resetKey` is the trigger
  useEffect(() => {
    live.current = true;
    abort.current?.abort();
    setState(IDLE);
    return () => {
      live.current = false;
      abort.current?.abort();
    };
  }, [resetKey]);

  const run = useCallback<DbTestControls["run"]>(
    (connection, secrets) => {
      abort.current?.abort();
      const controller = new AbortController();
      abort.current = controller;
      setState({ phase: "running", steps: [], result: null, failure: null });
      let seen: readonly DbStepVM[] = [];
      void database
        .test(
          connection,
          workspaceId,
          secrets,
          (step) => {
            seen = applyDbStep(seen, step);
            if (live.current && !controller.signal.aborted) setState((s) => ({ ...s, steps: seen }));
          },
          controller.signal,
        )
        .then((result) => {
          if (live.current && !controller.signal.aborted) setState({ phase: "done", steps: settleDbSteps(seen, result), result, failure: null });
        })
        .catch((error: unknown) => {
          if (live.current && !controller.signal.aborted) setState({ phase: "done", steps: seen, result: null, failure: classifyDbError(error) });
        });
    },
    [database, workspaceId],
  );

  const dismiss = useCallback(() => {
    abort.current?.abort();
    setState(IDLE);
  }, []);

  return { state, run, dismiss };
}
