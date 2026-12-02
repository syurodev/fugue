import { useMemo } from "react";
import { HostDataProvider } from "../data";
import { AppFramePreview } from "../frame/AppFramePreview";
import { createPreviewHost } from "./previewHost";
import { transcriptScenario } from "./scenarios";

/** The frame preview with a host behind it, so the session slots in it read a transcript. */
export function AppFrameWithHost() {
  const host = useMemo(() => createPreviewHost(transcriptScenario(false)), []);
  return (
    <HostDataProvider data={host.data}>
      <AppFramePreview />
    </HostDataProvider>
  );
}
