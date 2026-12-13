// The app frame with the agent-driven screens wired in (FUG-303): it listens to the `ui:<workspace_id>` topic of each
// workspace in the window and hands the frame the newest request to open. HostFrame and the previews use this in
// place of AppFrame; the frame itself knows nothing of the data layer.

import { useMemo } from "react";
import { useAgentUiControls, useAgentUiLatest, useAgentUiWatch } from "../data";
import { AppFrame, type AppFrameProps } from "../frame/AppFrame";

export function AgentAppFrame(props: AppFrameProps) {
  const workspaceIds = useMemo(() => props.data.workspaces.map((w) => w.id), [props.data.workspaces]);
  useAgentUiWatch(workspaceIds);
  const latest = useAgentUiLatest();
  const controls = useAgentUiControls();
  const seq = latest?.seq;
  // Only a new request opens a slot: marking one handled does not.
  // biome-ignore lint/correctness/useExhaustiveDependencies: keyed on the request's number, which changes with every new request
  const requestedAgentScreen = useMemo(
    () =>
      latest
        ? {
            nonce: latest.seq,
            screen: latest.request.screen,
            requestId: latest.request.requestId,
            pane: { kind: latest.def.slot, title: latest.def.title, workspaceId: latest.request.workspaceId },
          }
        : undefined,
    [seq],
  );
  return <AppFrame {...props} requestedAgentScreen={requestedAgentScreen} onAgentScreenDismissed={controls.handled} />;
}
