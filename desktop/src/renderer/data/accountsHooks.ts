// Thin React hooks over HostData for the Accounts & Quota slot.

import { useQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { useStore } from "zustand";
import { type AccountVM, accountsList, type LoginEntryVM, needsAttentionCount, newestCheckMs } from "./accountsModel";
import { useHostData } from "./HostDataProvider";
import { queryKeys } from "./queryKeys";

export interface UseAccountsResult {
  readonly accounts: readonly AccountVM[];
  readonly hasSnapshot: boolean;
  readonly logins: Readonly<Record<string, LoginEntryVM>>;
  readonly refreshing: boolean;
  readonly checking: Readonly<Record<string, boolean>>;
  readonly listError: string | null;
  readonly newestCheckAtMs: number | null;
  readonly attentionCount: number;
  readonly isLoading: boolean;
  readonly refreshAll: () => void;
  readonly retryVendor: (vendor: string) => void;
  readonly startLogin: (vendor: string) => void;
  readonly cancelLogin: (vendor: string) => void;
  readonly submitLoginCode: (vendor: string, loginId: string, code: string) => Promise<boolean>;
  readonly dismissLogin: (vendor: string) => void;
}

/**
 * Reads vendor accounts, quota windows, and login progress from the shared
 * live store, seeded by `ListAccounts` and updated live by the `quota` and
 * `login` topics.
 */
export function useAccounts(): UseAccountsResult {
  const data = useHostData();
  const query = useQuery({
    queryKey: queryKeys.accounts,
    queryFn: async () => {
      await data.accounts.listAccounts();
      return true;
    },
    staleTime: Number.POSITIVE_INFINITY,
  });

  const state = useStore(data.store, (s) => s.accounts);
  const accounts = useMemo(() => accountsList(state), [state]);
  const newestCheckAtMs = useMemo(() => newestCheckMs(state), [state]);
  const attentionCount = useMemo(() => needsAttentionCount(state), [state]);
  const actions = useMemo(
    () => ({
      refreshAll: () => void data.accounts.checkAccounts(),
      retryVendor: (vendor: string) => void data.accounts.checkAccounts([vendor]),
      startLogin: (vendor: string) => void data.accounts.startLogin(vendor),
      cancelLogin: (vendor: string) => void data.accounts.cancelLogin(vendor),
      submitLoginCode: (vendor: string, loginId: string, code: string) => data.accounts.submitLoginCode(vendor, loginId, code),
      dismissLogin: (vendor: string) => data.accounts.dismissLogin(vendor),
    }),
    [data],
  );

  return {
    accounts,
    hasSnapshot: state.hasSnapshot,
    logins: state.logins,
    refreshing: state.refreshing,
    checking: state.checking,
    listError: state.listError,
    newestCheckAtMs,
    attentionCount,
    isLoading: query.isPending && !state.hasSnapshot && state.listError === null,
    ...actions,
  };
}
