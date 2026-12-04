// The React side of local images (FUG-156): one image's state for as long as the component shows it.

import { useEffect, useState } from "react";
import { useOptionalHostData } from "./HostDataProvider";
import { type LocalImageState, loadLocalImage, localPathOf } from "./localImage";

const LOADING: LocalImageState = { status: "loading" };
const NO_WORKSPACE: LocalImageState = { status: "refused", reason: "path_not_allowed" };

/**
 * Reads `src` through the host for the workspace and root of the session. The object URL is made when
 * the bytes arrive and revoked when `src` changes or the component goes away.
 */
export function useLocalImage(workspaceId: string, rootName: string, src: string): LocalImageState {
  const localImages = useOptionalHostData()?.localImages;
  const path = localPathOf(src);
  const askable = localImages !== undefined && workspaceId !== "" && path !== null;
  const [state, setState] = useState<LocalImageState>(LOADING);
  useEffect(() => {
    if (!askable || path === null || localImages === undefined) return undefined;
    setState(LOADING);
    const handle = loadLocalImage(() => localImages(workspaceId, rootName, path), {
      create: (blob) => URL.createObjectURL(blob),
      revoke: (url) => URL.revokeObjectURL(url),
    });
    const sync = () => setState(handle.state());
    const stop = handle.subscribe(sync);
    return () => {
      stop();
      handle.dispose();
    };
  }, [localImages, workspaceId, rootName, path, askable]);
  return askable ? state : NO_WORKSPACE;
}
