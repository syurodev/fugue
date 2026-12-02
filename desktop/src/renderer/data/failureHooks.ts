// React hooks for Failure UX actions and unknown-task reads (FUG-149).

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useRef, useState } from "react";
import type { RecoverTaskInput } from "./failureActions";
import { type ClassifiedFailure, classifyHostError, type UnknownTaskVM } from "./failureModel";
import { useHostData } from "./HostDataProvider";
import { queryKeys } from "./queryKeys";

export interface UseUnknownTasksResult {
  readonly tasks: readonly UnknownTaskVM[];
  readonly isLoading: boolean;
  readonly error: ClassifiedFailure | null;
  readonly refetch: () => void;
}

export function useUnknownTasks(enabled = true): UseUnknownTasksResult {
  const { failure } = useHostData();
  const q = useQuery({
    queryKey: queryKeys.unknownTasks,
    queryFn: () => failure.listUnknownTasks(),
    enabled,
    staleTime: 10_000,
  });
  return {
    tasks: q.data ?? [],
    isLoading: q.isLoading,
    error: q.error ? classifyHostError(q.error) : null,
    refetch: () => void q.refetch(),
  };
}

export interface UseFailureActionState {
  readonly busy: boolean;
  readonly error: ClassifiedFailure | null;
  readonly clearError: () => void;
  readonly resumeSession: (sessionId: string) => Promise<boolean>;
  readonly closeSession: (sessionId: string) => Promise<boolean>;
  readonly recoverTask: (input: RecoverTaskInput) => Promise<boolean>;
}

/**
 * Guards detached-session Resume/Close and unknown-task RecoverTask against
 * double-click via an `inFlight` ref and surfaces only classified failures.
 */
export function useFailureActions(): UseFailureActionState {
  const { failure } = useHostData();
  const queryClient = useQueryClient();
  const inFlight = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ClassifiedFailure | null>(null);

  const run = useCallback(
    async (op: () => Promise<void>, invalidateKey?: readonly unknown[]): Promise<boolean> => {
      if (inFlight.current) return false;
      inFlight.current = true;
      setBusy(true);
      setError(null);
      try {
        await op();
        if (invalidateKey) {
          void queryClient.invalidateQueries({ queryKey: invalidateKey });
        }
        return true;
      } catch (err) {
        setError(classifyHostError(err));
        return false;
      } finally {
        inFlight.current = false;
        setBusy(false);
      }
    },
    [queryClient],
  );

  const resumeSession = useCallback((sessionId: string) => run(() => failure.resumeSession(sessionId), queryKeys.vendorSessions), [failure, run]);
  const closeSession = useCallback((sessionId: string) => run(() => failure.closeSession(sessionId), queryKeys.vendorSessions), [failure, run]);
  const recoverTask = useCallback((input: RecoverTaskInput) => run(() => failure.recoverTask(input), queryKeys.unknownTasks), [failure, run]);
  const clearError = useCallback(() => setError(null), []);

  return { busy, error, clearError, resumeSession, closeSession, recoverTask };
}
