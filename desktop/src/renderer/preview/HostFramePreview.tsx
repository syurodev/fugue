// The wired app frame (HostFrame) over the in-page preview host: real workspaces, sessions and
// layout persistence, with nothing of the Electron shell. Query: `app-host=1`, `theme`, `platform`,
// `scenario=empty|rootless|fold|tree|titles|files|sessions` for what the host holds, and `vault=locked|not_configured` for the vault it starts with. Tests drive the host through
// `window.__fugueFrameHost`.

import { create } from "@bufbuild/protobuf";
import { useMemo } from "react";
import { GetWorkspaceResponseSchema } from "../../gen/fugue/workspace/v1/workspace_pb";
import { HostDataProvider } from "../data";
import { HostFrame } from "../HostFrame";
import { filesWorkspace } from "./filesScenario";
import { createPreviewHost, type PreviewHost } from "./previewHost";
import { TITLED_SESSIONS, transcriptScenario } from "./scenarios";
import { foldSessions } from "./sidebarFoldScenario";
import { treeSessions } from "./sidebarTreeScenario";

declare global {
  interface Window {
    __fugueFrameHost?: PreviewHost;
  }
}

export function HostFramePreview() {
  const params = new URLSearchParams(window.location.search);
  const theme = params.get("theme") === "dark" ? "dark" : "light";
  const empty = params.get("scenario") === "empty";
  // Sessions the vendors titled, for the sidebar rows and the session header (FUG-215).
  const titled = params.get("scenario") === "titles";
  // base-doc has no source folder: its quick "New session" button is disabled.
  const rootless = params.get("scenario") === "rootless";
  // One workspace with 3 open and 25 closed sessions, one closed by an error (FUG-216).
  const fold = params.get("scenario") === "fold";
  // One workspace with a team of a lead and three members, a lone session and a second branch (FUG-230).
  const tree = params.get("scenario") === "tree";
  // Roots with a small tree, an ignored folder and a read-only root (FUG-267).
  const files = params.get("scenario") === "files";
  const vaultParam = params.get("vault");
  const vault = vaultParam === "locked" || vaultParam === "not_configured" ? vaultParam : undefined;
  const host = useMemo(() => {
    const created = createPreviewHost({
      ...transcriptScenario(false),
      tagSessions: true,
      ...(vault ? { vault } : {}),
      ...(fold ? { sessions: foldSessions() } : {}),
      ...(tree ? { sessions: treeSessions() } : {}),
      ...(files ? { workspace: filesWorkspace() } : {}),
      ...(empty ? { sessions: [], noWorkspaces: true } : {}),
      ...(titled ? { sessions: TITLED_SESSIONS as never } : {}),
      ...(rootless
        ? {
            workspace: {
              getWorkspace: (req) =>
                create(GetWorkspaceResponseSchema, {
                  workspace: {
                    id: req.id,
                    name: req.id === "ws1" ? "fugue" : "base-doc",
                    roots: req.id === "ws1" ? [{ name: "desktop", path: "/w/desktop", access: "rw" }] : [],
                  },
                }),
            },
          }
        : {}),
    });
    window.__fugueFrameHost = created;
    return created;
  }, [empty, titled, rootless, fold, tree, files, vault]);
  return (
    <HostDataProvider data={host.data}>
      <HostFrame connected connecting={false} initialTheme={theme} platformOverride="linux" />
    </HostDataProvider>
  );
}
