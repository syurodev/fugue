import { useMemo } from "react";
import { HostDataProvider } from "../data";
import { AppFramePreview } from "../frame/AppFramePreview";
import { createPreviewHost } from "./previewHost";
import { transcriptScenario } from "./scenarios";
import { SUBAGENT_STATES, type SubagentState, subagentScenario } from "./subagentScenario";

/** `?app-frame=1&app-frame-scenario=subagents-<state>` puts a session with subagent runs behind the frame (FUG-258). */
function frameScenario() {
  const name = new URLSearchParams(window.location.search).get("app-frame-scenario") ?? "";
  const state = SUBAGENT_STATES.find((s) => name === `subagents-${s}`) as SubagentState | undefined;
  return state ? subagentScenario(state) : transcriptScenario(false);
}

/** The frame preview with a host behind it, so the session slots in it read a transcript. */
export function AppFrameWithHost() {
  const host = useMemo(() => createPreviewHost(frameScenario()), []);
  return (
    <HostDataProvider data={host.data}>
      <AppFramePreview />
    </HostDataProvider>
  );
}
