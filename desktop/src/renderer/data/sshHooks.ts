// Hooks for the SSH configurations screen and the picker (FUG-287). The host has no SSH topic, so the list is
// read when a view mounts and again after every write (sshCache) and every vault change. Writes are not TanStack
// mutations on purpose: a mutation keeps its variables in the mutation cache, and Save carries a passphrase.
// `useSshCall` keeps a pending flag and nothing else.

import { useQuery } from "@tanstack/react-query";
import { useCallback, useRef, useState } from "react";
import { useHostData } from "./HostDataProvider";
import { queryKeys } from "./queryKeys";
import type { SshActions } from "./sshActions";
import { classifySshError, SshFailure, type SshImportVM, type SshListVM } from "./sshTypes";

export interface SshListRead {
  readonly data: SshListVM | undefined;
  readonly isLoading: boolean;
  readonly error: SshFailure | null;
  readonly refetch: () => void;
}

/** The global configurations and the workspace's own. */
export function useSshConfigs(workspaceId: string): SshListRead {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.sshConfigs(workspaceId),
    queryFn: () => data.ssh.list(workspaceId),
    staleTime: 5_000,
    refetchOnMount: "always",
  });
  return { data: q.data, isLoading: q.isPending, error: q.error ? classifySshError(q.error) : null, refetch: () => void q.refetch() };
}

/** What `~/.ssh/config` offers; read only while the import dialog is open, and again every time it opens. */
export function useSshImport(enabled: boolean): {
  readonly data: SshImportVM | undefined;
  readonly isLoading: boolean;
  readonly error: SshFailure | null;
  readonly refetch: () => void;
} {
  const data = useHostData();
  const q = useQuery({ queryKey: queryKeys.sshImport, queryFn: () => data.ssh.importCandidates(), enabled, staleTime: 0, gcTime: 0 });
  return { data: q.data, isLoading: q.isPending && enabled, error: q.error ? classifySshError(q.error) : null, refetch: () => void q.refetch() };
}

export interface SshCall<A, R> {
  /** Runs the call; a second call while one is pending is refused. Rejects with an `SshFailure`. */
  readonly run: (arg: A) => Promise<R>;
  readonly isPending: boolean;
}

/** One call with a pending flag and a guard against a second one; its argument and result are not stored. */
export function useSshCall<A, R>(call: (actions: SshActions, arg: A) => Promise<R>): SshCall<A, R> {
  const data = useHostData();
  const [isPending, setPending] = useState(false);
  const inFlight = useRef(false);
  const run = useCallback(
    async (arg: A): Promise<R> => {
      if (inFlight.current) throw new SshFailure("busy");
      inFlight.current = true;
      setPending(true);
      try {
        return await call(data.ssh, arg);
      } catch (error) {
        throw classifySshError(error);
      } finally {
        inFlight.current = false;
        setPending(false);
      }
    },
    [call, data],
  );
  return { run, isPending };
}
