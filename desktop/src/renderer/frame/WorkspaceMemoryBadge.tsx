import { Badge, Tooltip } from "../../kit";
import type { WorkspaceTools } from "./frameData";
import type { WorkspaceItem } from "./types";

export interface WorkspaceMemoryBadgeProps {
  readonly workspace: WorkspaceItem;
  readonly useUnverifiedMemoryCount: WorkspaceTools["useUnverifiedMemoryCount"];
  readonly onOpen: () => void;
}

/** The count of memory entries nobody reviewed yet (workspace-memory §10). Nothing shows at 0 or while the count is unknown. */
export function WorkspaceMemoryBadge({ workspace, useUnverifiedMemoryCount, onOpen }: WorkspaceMemoryBadgeProps) {
  const count = useUnverifiedMemoryCount(workspace.id);
  if (!count) return null;
  const label = `${count} unverified memory ${count === 1 ? "entry" : "entries"} in ${workspace.name}`;
  return (
    <Tooltip content={label} side="bottom" align="end">
      <button type="button" aria-label={label} data-testid="workspace-memory-badge" onClick={onOpen} className="kit-focus-ring cursor-pointer rounded-full">
        <Badge variant="status" status="warning" className="px-1.5 py-0 text-caption">
          {count}
        </Badge>
      </button>
    </Tooltip>
  );
}
