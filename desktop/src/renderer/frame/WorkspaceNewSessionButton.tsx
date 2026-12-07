import { Plus } from "lucide-react";
import { IconButton, Tooltip } from "../../kit";
import type { WorkspaceTools } from "./frameData";
import type { WorkspaceItem } from "./types";

export interface WorkspaceNewSessionButtonProps {
  readonly workspace: WorkspaceItem;
  readonly useNewSessionBlock: WorkspaceTools["useNewSessionBlock"] | undefined;
  readonly onNewSession: (workspaceId: string) => void;
}

// Collapsed, not hidden: it stays in the tab order and opens on row hover or focus, so the name keeps the width.
const REVEAL =
  "w-0 min-w-0 overflow-hidden opacity-0 focus-visible:w-[var(--control-xs)] focus-visible:min-w-[var(--hit-min)] focus-visible:opacity-100 group-focus-within/ws:w-[var(--control-xs)] group-focus-within/ws:min-w-[var(--hit-min)] group-focus-within/ws:opacity-100 group-hover/ws:w-[var(--control-xs)] group-hover/ws:min-w-[var(--hit-min)] group-hover/ws:opacity-100";

/** Without a host to read roots from (previews) nothing blocks. */
const NEVER_BLOCKED = () => null;

/**
 * The quick "New session" button of a workspace row: opens a draft chat locked to the workspace, no RPC.
 * Disabled while the workspace has no root; it stays focusable then, so the tooltip gives the reason to
 * keyboard users and the pointer alike (a natively disabled button never shows one).
 */
export function WorkspaceNewSessionButton({ workspace, useNewSessionBlock = NEVER_BLOCKED, onNewSession }: WorkspaceNewSessionButtonProps) {
  const reason = useNewSessionBlock(workspace.id);
  const label = `New session in ${workspace.name}`;
  return (
    <Tooltip content={reason ?? label} side="bottom" align="end">
      <IconButton
        size="xs"
        variant="ghost"
        label={reason ? `${label}, unavailable` : label}
        disabled={reason !== null}
        focusableWhenDisabled
        className={REVEAL}
        onClick={() => onNewSession(workspace.id)}
        icon={<Plus className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
      />
    </Tooltip>
  );
}
