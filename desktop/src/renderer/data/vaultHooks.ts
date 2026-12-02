// Hooks for the vault and the secret store. The `vault` and `secrets` topics
// invalidate these reads (hostData.ts); a mutation never edits the cache by
// hand, it waits for the host's own answer.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useHostData } from "./HostDataProvider";
import { queryKeys } from "./queryKeys";
import type { PutSecretInput, StoredSecretVM, VaultFailure, VaultStateVM } from "./vaultActions";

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

/** Refreshes the vault status after a call that may have changed it. */
function useRefreshVault() {
  const queryClient = useQueryClient();
  return () => void queryClient.invalidateQueries({ queryKey: queryKeys.vaultStatus });
}

export function useVaultSetup() {
  const data = useHostData();
  const refresh = useRefreshVault();
  return useMutation<{ recoveryKey: Uint8Array }, VaultFailure, string>({
    mutationFn: async (passphrase) => ({ recoveryKey: (await data.vault.setup(passphrase)).recoveryKey }),
    onSettled: refresh,
  });
}

export function useVaultUnlock() {
  const data = useHostData();
  const refresh = useRefreshVault();
  return useMutation<VaultStateVM, VaultFailure, { readonly secret: string; readonly recovery: boolean }>({
    mutationFn: ({ secret, recovery }) => (recovery ? data.vault.unlockWithRecovery(secret) : data.vault.unlock(secret)),
    onSettled: refresh,
  });
}

export function useVaultLock() {
  const data = useHostData();
  const refresh = useRefreshVault();
  return useMutation<VaultStateVM, VaultFailure, void>({ mutationFn: () => data.vault.lock(), onSettled: refresh });
}

export function usePutSecret() {
  const data = useHostData();
  const queryClient = useQueryClient();
  return useMutation<StoredSecretVM, VaultFailure, PutSecretInput>({
    mutationFn: (input) => data.vault.putSecret(input),
    onSettled: () => void queryClient.invalidateQueries({ queryKey: queryKeys.secrets }),
  });
}

export function useDeleteSecret() {
  const data = useHostData();
  const queryClient = useQueryClient();
  return useMutation<void, VaultFailure, string>({
    mutationFn: (secretId) => data.vault.deleteSecret(secretId),
    onSettled: () => void queryClient.invalidateQueries({ queryKey: queryKeys.secrets }),
  });
}
