// The "…" menu of a workspace in the sidebar (§5.3.1). The workspace's detail
// is read when the menu first opens; its two items stay disabled until that
// read finished, because the dialogs they open need its hash.

import { MoreHorizontal, Settings2, Trash2 } from "lucide-react";
import { useState } from "react";
import { IconButton, Menu, MenuItem, MenuSeparator } from "../../../kit";
import { useWorkspaceDetail } from "../../data";

export interface WorkspaceMenuProps {
  readonly workspaceId: string;
  readonly workspaceName: string;
  readonly onOpenSettings: (workspaceId: string) => void;
  readonly onDelete: (workspaceId: string) => void;
}

export function WorkspaceMenu({ workspaceId, workspaceName, onOpenSettings, onDelete }: WorkspaceMenuProps) {
  const [opened, setOpened] = useState(false);
  const detail = useWorkspaceDetail(workspaceId, opened);
  const ready = detail.data !== undefined;
  return (
    <Menu
      onOpenChange={(open) => open && setOpened(true)}
      align="end"
      trigger={
        <IconButton
          size="xs"
          variant="ghost"
          label={`${workspaceName} actions`}
          icon={<MoreHorizontal className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
        />
      }
    >
      <MenuItem
        disabled={!ready}
        icon={<Settings2 className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
        onClick={() => onOpenSettings(workspaceId)}
      >
        Workspace settings…
      </MenuItem>
      <MenuSeparator />
      <MenuItem
        danger
        disabled={!ready}
        icon={<Trash2 className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
        onClick={() => onDelete(workspaceId)}
      >
        Delete workspace…
      </MenuItem>
    </Menu>
  );
}
