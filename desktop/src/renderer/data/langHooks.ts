// The React side of the language servers (FUG-268): which servers the machine has and what the workspace allowed.

import { useQuery } from "@tanstack/react-query";
import type { LanguageServerVM } from "./lang";
import { useLang } from "./localFileHooks";

/** The known language servers of a workspace and its consent; nothing runs until `enabled`, and a page with no host reads none. */
export function useLanguageServers(workspaceId: string, enabled: boolean): readonly LanguageServerVM[] | undefined {
  const lang = useLang();
  const query = useQuery({
    queryKey: ["lang-servers", workspaceId] as const,
    queryFn: () => (lang ? lang.list(workspaceId) : Promise.resolve([])),
    enabled: enabled && lang !== undefined && workspaceId !== "",
    retry: false,
    staleTime: 0,
  });
  return query.data;
}
