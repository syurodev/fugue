// The one place that says which cached reads a vault or secret change makes
// stale: the topic router and every vault mutation call these, so the vault
// slot and the inbox cannot drift apart.

import type { QueryClient } from "@tanstack/react-query";
import { queryKeys } from "./queryKeys";

export function invalidateVaultStatus(queryClient: QueryClient): void {
  void queryClient.invalidateQueries({ queryKey: queryKeys.vaultStatus });
  void queryClient.invalidateQueries({ queryKey: queryKeys.inboxVaultStatus });
}

export function invalidateSecrets(queryClient: QueryClient): void {
  void queryClient.invalidateQueries({ queryKey: queryKeys.secrets });
  void queryClient.invalidateQueries({ queryKey: queryKeys.inboxSecrets });
}
