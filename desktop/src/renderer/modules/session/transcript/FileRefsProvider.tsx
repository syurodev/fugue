import { type ReactNode, useMemo } from "react";
import { FileRefsContext, type FileRefTarget } from "../../../data";
import { useSlotActions } from "../../../slot";

/**
 * What the file references of a session's transcript need (FUG-261): the session's workspace and root, and the
 * File slot. Opening a file asks the grid to open the File slot beside this one, or to add the file as a tab of the
 * File slot that session already has; the slot never shows files of another session.
 */
export function FileRefsProvider({
  sessionId,
  workspaceId,
  rootName,
  children,
}: {
  readonly sessionId: string;
  readonly workspaceId: string;
  readonly rootName: string;
  readonly children: ReactNode;
}) {
  const actions = useSlotActions();
  const value = useMemo(() => {
    if (sessionId === "" || workspaceId === "") return null;
    return {
      workspaceId,
      rootName,
      open: (target: FileRefTarget) => {
        const pane = {
          kind: "file" as const,
          title: "File",
          sessionId,
          workspaceId,
          files: [{ path: target.path, line: target.line, lineEnd: target.lineEnd, diff: target.diff }],
          activeFile: target.path,
        };
        if (actions.openBeside) actions.openBeside(pane);
        else actions.openInNewSlot(pane);
      },
    };
  }, [actions, sessionId, workspaceId, rootName]);
  return <FileRefsContext value={value}>{children}</FileRefsContext>;
}
