// The wired app frame (HostFrame) over the in-page preview host: real workspaces, sessions and
// layout persistence, with nothing of the Electron shell. Query: `app-host=1`, `theme`, `platform`,
// and `scenario=empty|sessions` for what the host holds. Tests drive the host through
// `window.__fugueFrameHost`.

import { useMemo } from "react";
import { HostDataProvider } from "../data";
import { HostFrame } from "../HostFrame";
import { createPreviewHost, type PreviewHost } from "./previewHost";
import { transcriptScenario } from "./scenarios";

declare global {
  interface Window {
    __fugueFrameHost?: PreviewHost;
  }
}

export function HostFramePreview() {
  const params = new URLSearchParams(window.location.search);
  const theme = params.get("theme") === "dark" ? "dark" : "light";
  const empty = params.get("scenario") === "empty";
  const host = useMemo(() => {
    const created = createPreviewHost({ ...transcriptScenario(false), tagSessions: true, ...(empty ? { sessions: [], noWorkspaces: true } : {}) });
    window.__fugueFrameHost = created;
    return created;
  }, [empty]);
  return (
    <HostDataProvider data={host.data}>
      <HostFrame connected connecting={false} initialTheme={theme} platformOverride="linux" />
    </HostDataProvider>
  );
}
