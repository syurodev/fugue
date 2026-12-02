// Hooks for the vault and the secret store. The `vault` and `secrets` topics
// invalidate these reads (hostData.ts); a write never edits the cache by hand,
// it waits for the host's own answer.
//
// Writes are not TanStack mutations on purpose: a mutation keeps its variables
// and result in the mutation cache for minutes, and here those are a
// passphrase, a recovery key or a secret value. `useVaultCall` keeps nothing
// but a pending flag.

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useRef, useState } from "react";
import { useHostData } from "./HostDataProvider";
import { queryKeys } from "./queryKeys";
import type { PutSecretInput, StoredSecretVM, VaultStateVM } from "./vaultActions";
import { asVaultFailure, VaultFailure } from "./vaultActions";
import { invalidateSecrets, invalidateVaultStatus } from "./vaultCache";

export interface VaultStatusRead {
  readonly state: VaultStateVM;
  readonly isLoading: boolean;
  /** True when the status could not be read: the views treat it as locked and fail closed. */
  readonly failed: boolean;
  readonly refetch: () => void;
}

const UNKNOWN: VaultStateVM = { phase: "unknown", retryAfterSeconds: 0 };

export function useVaultState(): VaultStatusRead {
  const data = useHostData();
  const q = useQuery({ queryKey: queryKeys.vaultStatus, queryFn: () => data.vault.getStatus(), staleTime: 5000, refetchOnMount: "always" });
  return { state: q.isError ? UNKNOWN : (q.data ?? UNKNOWN), isLoading: q.isPending, failed: q.isError, refetch: () => void q.refetch() };
}

export interface StoredSecretsRead {
  readonly secrets: readonly StoredSecretVM[];
  readonly isLoading: boolean;
  readonly failed: boolean;
  readonly refetch: () => void;
}

export function useStoredSecrets(): StoredSecretsRead {
  const data = useHostData();
  const q = useQuery({ queryKey: queryKeys.secrets, queryFn: () => data.vault.listSecrets(), staleTime: 5000, refetchOnMount: "always" });
  return { secrets: q.data ?? [], isLoading: q.isPending, failed: q.isError, refetch: () => void q.refetch() };
}

export interface VaultCall<A, R> {
  /** Runs the call; a second call while one is pending is refused. Rejects with a `VaultFailure`. */
  readonly mutateAsync: (arg: A) => Promise<R>;
  readonly isPending: boolean;
}

/** One write with a pending flag and a guard against a second call; its argument and result are never stored. */
function useVaultCall<A, R>(call: (arg: A) => Promise<R>, settled: () => void): VaultCall<A, R> {
  const [isPending, setPending] = useState(false);
  const inFlight = useRef(false);
  const mutateAsync = useCallback(
    async (arg: A): Promise<R> => {
      if (inFlight.current) throw new VaultFailure("busy");
      inFlight.current = true;
      setPending(true);
      try {
        return await call(arg);
      } catch (error) {
        throw asVaultFailure(error);
      } finally {
        inFlight.current = false;
        setPending(false);
        settled();
      }
    },
    [call, settled],
  );
  return { mutateAsync, isPending };
}

export function useVaultSetup(): VaultCall<string, { readonly recoveryKey: Uint8Array }> {
  const data = useHostData();
  const queryClient = useQueryClient();
  return useVaultCall(
    useCallback(async (passphrase: string) => ({ recoveryKey: (await data.vault.setup(passphrase)).recoveryKey }), [data]),
    useCallback(() => invalidateVaultStatus(queryClient), [queryClient]),
  );
}

export function useVaultUnlock(): VaultCall<{ readonly secret: string; readonly recovery: boolean }, VaultStateVM> {
  const data = useHostData();
  const queryClient = useQueryClient();
  return useVaultCall(
    useCallback(({ secret, recovery }) => (recovery ? data.vault.unlockWithRecovery(secret) : data.vault.unlock(secret)), [data]),
    useCallback(() => invalidateVaultStatus(queryClient), [queryClient]),
  );
}

export function useVaultLock(): VaultCall<void, VaultStateVM> {
  const data = useHostData();
  const queryClient = useQueryClient();
  return useVaultCall(
    useCallback(() => data.vault.lock(), [data]),
    useCallback(() => invalidateVaultStatus(queryClient), [queryClient]),
  );
}

export function usePutSecret(): VaultCall<PutSecretInput, StoredSecretVM> {
  const data = useHostData();
  const queryClient = useQueryClient();
  return useVaultCall(
    useCallback((input: PutSecretInput) => data.vault.putSecret(input), [data]),
    useCallback(() => invalidateSecrets(queryClient), [queryClient]),
  );
}

export function useDeleteSecret(): VaultCall<string, void> {
  const data = useHostData();
  const queryClient = useQueryClient();
  return useVaultCall(
    useCallback((secretId: string) => data.vault.deleteSecret(secretId), [data]),
    useCallback(() => invalidateSecrets(queryClient), [queryClient]),
  );
}
