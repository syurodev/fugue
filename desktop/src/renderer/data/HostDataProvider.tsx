import { QueryClientProvider } from "@tanstack/react-query";
import { createContext, type ReactNode, useContext, useEffect } from "react";
import type { HostData } from "./hostData";

const HostDataContext = createContext<HostData | null>(null);

/** Provides the data layer to the tree and keeps it fed from the connection manager while mounted. */
export function HostDataProvider({ data, children }: { readonly data: HostData; readonly children: ReactNode }) {
  useEffect(() => data.start(), [data]);
  return (
    <QueryClientProvider client={data.queryClient}>
      <HostDataContext value={data}>{children}</HostDataContext>
    </QueryClientProvider>
  );
}

export function useHostData(): HostData {
  const data = useContext(HostDataContext);
  if (!data) throw new Error("useHostData needs a HostDataProvider above it");
  return data;
}

/** Returns the host data layer when mounted inside `HostDataProvider`, or null in isolated frame/contract previews. */
export function useOptionalHostData(): HostData | null {
  return useContext(HostDataContext);
}
