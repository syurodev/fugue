// The file dialog for a multipart part or a file body (FUG-352). It is the dialog the preload offers for key files (one file, a path and
// nothing else; the renderer never reads it). Without that bridge (a browser preview) the path is typed. A file outside the workspace
// root is refused with a message, since the host reads only inside the workspace.

import { useCallback, useState } from "react";
import { useWorkspaceDetail } from "../../../data";
import type { ApiScope } from "../useApiScope";
import type { WorkspacePick } from "./BodyTab";
import { relativeToRoot } from "./model/workspacePath";

export interface WorkspacePicker {
  readonly pick: WorkspacePick | undefined;
  /** Why the last choice was refused, "" when it was not. */
  readonly refusal: string;
}

export function useWorkspacePick(scope: ApiScope): WorkspacePicker {
  const detail = useWorkspaceDetail(scope.workspaceId, scope.workspaceId !== "");
  const [refusal, setRefusal] = useState("");
  const root = detail.data?.roots.find((r) => r.name === scope.rootName)?.path ?? "";
  const bridge = typeof window === "undefined" ? undefined : window.fugue;
  const chooser = bridge?.pickKeyFile;
  const pick = useCallback(async (): Promise<string | null> => {
    setRefusal("");
    const chosen = await chooser?.("home");
    if (!chosen) return null;
    const relative = relativeToRoot(chosen, root);
    if (relative === null) {
      setRefusal("Choose a file inside the workspace folder. The host reads only files there.");
      return null;
    }
    return relative;
  }, [chooser, root]);
  return { pick: chooser && root !== "" ? pick : undefined, refusal };
}
