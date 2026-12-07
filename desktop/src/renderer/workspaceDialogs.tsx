// The workspace dialogs and the entry points that open them. HostFrame owns
// one of these; the sidebar sees only the `WorkspaceTools` it hands out. It
// lives beside HostFrame because modules may not import the frame's types.

import { type ReactNode, useCallback, useMemo, useState } from "react";
import { useNewSessionBlock, useUnverifiedMemoryCount } from "./data";
import type { WorkspaceTools } from "./frame/frameData";
import type { WorkspaceItem } from "./frame/types";
import { DeleteWorkspaceDialog } from "./modules/workspace/DeleteWorkspaceDialog";
import { NewWorkspaceDialog } from "./modules/workspace/NewWorkspaceDialog";
import { WorkspaceMenu } from "./modules/workspace/WorkspaceMenu";
import { WorkspaceSettingsDialog } from "./modules/workspace/WorkspaceSettingsDialog";

type Open = { readonly kind: "new" } | { readonly kind: "settings"; readonly id: string } | { readonly kind: "delete"; readonly id: string } | null;

/** The folder chooser the preload offers; undefined in a browser preview, where the list asks for a typed path. */
function pickFolderBridge(): (() => Promise<string | null>) | undefined {
  const bridge = typeof window === "undefined" ? undefined : window.fugue;
  return bridge?.pickFolder ? () => bridge.pickFolder?.() ?? Promise.resolve(null) : undefined;
}

export function useWorkspaceDialogs(): { readonly tools: WorkspaceTools; readonly dialogs: ReactNode } {
  const [open, setOpen] = useState<Open>(null);
  const close = useCallback(() => setOpen(null), []);
  const tools = useMemo<WorkspaceTools>(
    () => ({
      onNewWorkspace: () => setOpen({ kind: "new" }),
      useNewSessionBlock,
      useUnverifiedMemoryCount,
      renderMenu: (workspace: WorkspaceItem, { onOpenMemory }) => (
        <WorkspaceMenu
          workspaceId={workspace.id}
          workspaceName={workspace.name}
          onOpenMemory={onOpenMemory}
          onOpenSettings={(id) => setOpen({ kind: "settings", id })}
          onDelete={(id) => setOpen({ kind: "delete", id })}
        />
      ),
    }),
    [],
  );
  const pickFolder = pickFolderBridge();
  const dialogs = (
    <>
      <NewWorkspaceDialog open={open?.kind === "new"} onOpenChange={(next) => !next && close()} pickFolder={pickFolder} />
      <WorkspaceSettingsDialog
        workspaceId={open?.kind === "settings" ? open.id : ""}
        open={open?.kind === "settings"}
        onOpenChange={(next) => !next && close()}
        pickFolder={pickFolder}
      />
      <DeleteWorkspaceDialog workspaceId={open?.kind === "delete" ? open.id : ""} open={open?.kind === "delete"} onOpenChange={(next) => !next && close()} />
    </>
  );
  return { tools, dialogs };
}
