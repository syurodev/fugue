import { FolderGit2, ShieldCheck } from "lucide-react";
import { Chip, Menu, MenuGroup, MenuGroupLabel, MenuRadioGroup, MenuRadioItem } from "../../../../kit";
import type { PermissionModeOptionVM, WorkspaceSummaryVM, WorkspaceVM } from "../../../data";
import { ChipButton } from "./ChipButton";
import { AUTO_APPROVES_TOOLTIP, type PermissionChipState, usableRoots } from "./draftModel";
import { READ_ONLY_CHIP_TOOLTIP } from "./ModelChip";

export interface WorkspaceChipProps {
  readonly workspaces: readonly WorkspaceSummaryVM[];
  readonly workspace: WorkspaceVM | undefined;
  readonly rootName: string;
  /** Opened from a workspace in the sidebar: only the root can change. */
  readonly workspaceLocked: boolean;
  readonly readOnly: boolean;
  readonly onWorkspace: (id: string) => void;
  readonly onRoot: (name: string) => void;
}

/** `ws › root`, or `ws` when the workspace has one usable root. A menu with a Workspace part and a Root part. */
export function WorkspaceChip({ workspaces, workspace, rootName, workspaceLocked, readOnly, onWorkspace, onRoot }: WorkspaceChipProps) {
  const roots = usableRoots(workspace);
  const name = workspace?.name ?? "Workspace";
  const icon = <FolderGit2 className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />;
  const label = name;
  const suffix = roots.length > 1 && rootName ? `› ${rootName}` : undefined;
  if (readOnly || (workspaceLocked && roots.length <= 1)) {
    return <Chip readOnly icon={icon} label={label} suffix={suffix} title={readOnly ? READ_ONLY_CHIP_TOOLTIP : "Workspace"} />;
  }
  return (
    <Menu side="top" trigger={<ChipButton icon={icon} label={label} suffix={suffix} title="Workspace and root" />}>
      {workspaceLocked ? null : (
        <MenuGroup>
          <MenuGroupLabel>Workspace</MenuGroupLabel>
          <MenuRadioGroup value={workspace?.id ?? ""} onValueChange={(v) => onWorkspace(String(v))}>
            {workspaces.map((w) => (
              <MenuRadioItem key={w.id} value={w.id} closeOnClick>
                {w.name}
              </MenuRadioItem>
            ))}
          </MenuRadioGroup>
        </MenuGroup>
      )}
      {roots.length > 1 ? (
        <MenuGroup>
          <MenuGroupLabel>{`Root in ${name}`}</MenuGroupLabel>
          <MenuRadioGroup value={rootName} onValueChange={(v) => onRoot(String(v))}>
            {roots.map((r) => (
              <MenuRadioItem key={r} value={r} closeOnClick>
                {r}
              </MenuRadioItem>
            ))}
          </MenuRadioGroup>
        </MenuGroup>
      ) : null}
    </Menu>
  );
}

export interface PermissionChipProps {
  readonly state: PermissionChipState;
  readonly options: readonly PermissionModeOptionVM[];
  /** The mode to check in the menu. */
  readonly selected: string;
  readonly onSelect: (mode: string) => void;
}

/** The permission mode chip, right after the model chip: the vendor's own mode names, a warning tone for auto-approve. */
export function PermissionChip({ state, options, selected, onSelect }: PermissionChipProps) {
  const icon = <ShieldCheck className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />;
  const chip = (
    <ChipButton icon={icon} label={state.label} warning={state.autoApproves} title={state.tooltip} className={state.pending ? "opacity-70" : undefined} />
  );
  if (state.readOnly || options.length === 0) return <Chip icon={icon} label={state.label} warning={state.autoApproves} readOnly title={state.tooltip} />;
  return (
    <Menu side="top" trigger={chip}>
      <MenuGroup>
        <MenuGroupLabel>Permission mode</MenuGroupLabel>
        <MenuRadioGroup value={selected} onValueChange={(v) => onSelect(String(v))}>
          {options.map((o) => (
            <MenuRadioItem
              key={o.id}
              value={o.id}
              closeOnClick
              title={o.autoApproves ? AUTO_APPROVES_TOOLTIP : undefined}
              className={o.autoApproves ? "text-status-warning" : undefined}
            >
              {o.label}
            </MenuRadioItem>
          ))}
        </MenuRadioGroup>
      </MenuGroup>
    </Menu>
  );
}
