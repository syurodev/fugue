import { Undo2, X } from "lucide-react";
import { memo, useMemo } from "react";
import { Badge, IconButton, Select, type SelectOption, WriteScopeChips } from "../../../kit";
import { type ProposalWarning, roleProfileLine, type TaskNodeVM, type WorkItemChipVM, type WorkItemSummaryVM } from "../../data";
import { ProposalWorkItemChip } from "./ProposalWorkItemChip";
import { ProposalWorkItemPicker } from "./ProposalWorkItemPicker";

const EMPTY_KEYS = new Set<string>();

export interface NodeProps {
  readonly node: TaskNodeVM;
  readonly depth: number;
  readonly localId: string;
  readonly edited: boolean;
  readonly removed: boolean;
  readonly primary: boolean;
  readonly model: string;
  readonly modelOptions: readonly SelectOption[];
  /** The role's effort; "" is the vendor default. */
  readonly effort: string;
  /** The levels the role's model offers; empty hides the selector. */
  readonly effortOptions: readonly SelectOption[];
  /** Why the effort was reset by a model change; empty shows nothing. */
  readonly effortNote: string;
  /** The mode the member will run in, worded for the card; empty shows nothing (FUG-233). */
  readonly modeLine: string;
  readonly warnings: readonly ProposalWarning[];
  readonly workItemChip: WorkItemChipVM | null;
  /** The repository the task will work in (the user's pick, else the proposal's); "" is the root. */
  readonly repo: string;
  /** The repositories the host listed under a root that is not a repository; null shows the repository as text only (FUG-220). */
  readonly repoChoices: readonly string[] | null;
  readonly workspaceId: string;
  readonly workItems: readonly WorkItemSummaryVM[];
  readonly disabled: boolean;
  readonly onModel: (role: string, model: string) => void;
  readonly onEffort: (role: string, effort: string) => void;
  readonly onToggle: (localId: string) => void;
  readonly onWorkItem: (localId: string, key: string) => void;
  readonly onRepo: (localId: string, repo: string) => void;
}

const WARNING_LABELS: Readonly<Record<ProposalWarning["kind"], string>> = {
  new_role: "New role",
  model_unavailable: "Model unavailable",
  effort_unsupported: "Effort unsupported",
  overlap: "Write scope overlaps",
};

/** One proposed agent. Memoised: editing another node does not draw this one again. */
export const ProposalNode = memo(function ProposalNode({
  node,
  depth,
  localId,
  edited,
  removed,
  primary,
  model,
  modelOptions,
  effort,
  effortOptions,
  effortNote,
  modeLine,
  warnings,
  workItemChip,
  repo,
  repoChoices,
  workspaceId,
  workItems,
  disabled,
  onModel,
  onEffort,
  onToggle,
  onWorkItem,
  onRepo,
}: NodeProps) {
  const repoOptions = useMemo<readonly SelectOption[]>(() => (repoChoices ?? []).map((name) => ({ value: name, label: name })), [repoChoices]);
  const isLead = node.hierarchyRole === "lead";
  const role = isLead ? "Lead" : node.catalogRole || node.hierarchyRole;
  return (
    <li
      data-part="proposal-node"
      data-task={localId}
      data-edited={edited ? "true" : undefined}
      className={`flex flex-col gap-xs rounded-md border border-border p-md ${edited && !removed ? "bg-tone-info-bg" : "bg-fill-soft"}`}
      style={{ marginLeft: `${Math.min(depth, 3) * 12}px` }}
    >
      <div className="flex flex-wrap items-center gap-sm">
        <span className="text-label text-fg">{role}</span>
        <span className="text-caption text-fg-muted">{node.hierarchyRole.replaceAll("_", " ")}</span>
        {edited ? (
          <Badge variant="status" status="info">
            Edited
          </Badge>
        ) : null}
        {warnings.map((w) => (
          <Badge key={`${w.kind}:${w.message}`} variant="status" status="warning" icon={undefined}>
            {WARNING_LABELS[w.kind]}
          </Badge>
        ))}
        {isLead ? null : (
          <span className="ml-auto">
            <IconButton
              size="xs"
              variant="ghost"
              label={removed ? `Undo removal of ${role}` : `Remove ${role}`}
              icon={removed ? <Undo2 className="size-[var(--icon-xs)]" strokeWidth={1.5} /> : <X className="size-[var(--icon-xs)]" strokeWidth={1.5} />}
              disabled={disabled}
              onClick={() => onToggle(localId)}
            />
          </span>
        )}
      </div>
      {removed ? (
        <span className="text-caption text-fg-muted">Will be removed</span>
      ) : (
        <>
          {node.goal ? <p className="m-0 whitespace-pre-wrap text-small text-fg">{node.goal}</p> : null}
          {repoChoices !== null && !isLead ? (
            <div data-part="proposal-node-repo-picker" className="flex flex-wrap items-end gap-md">
              <div className="min-w-[14rem]">
                <Select
                  label="Repository"
                  placeholder="Choose a repository"
                  options={repoOptions}
                  value={repo === "" ? null : repo}
                  disabled={disabled || repoOptions.length === 0}
                  onValueChange={(next) => next !== null && onRepo(localId, next)}
                />
              </div>
              {repo === "" ? (
                <span data-part="proposal-node-repo-hint" className="text-caption text-tone-warning-fg">
                  Choose a repository before approving.
                </span>
              ) : null}
            </div>
          ) : repo !== "" ? (
            <div data-part="proposal-node-repo" className="flex flex-wrap items-center gap-xs">
              <span className="text-caption text-fg-muted">Repository</span>
              <Badge code>{repo}</Badge>
            </div>
          ) : null}
          {node.writeScope.length > 0 ? <WriteScopeChips paths={node.writeScope} /> : null}
          {node.dependsOn.length > 0 ? (
            <span className="text-caption text-fg-muted">{`Depends on: ${node.dependsOn.map((d) => d.split(".").pop()).join(", ")}`}</span>
          ) : null}
          <div data-part="proposal-node-work-item" className="flex flex-wrap items-center gap-xs">
            {workItemChip ? <ProposalWorkItemChip chip={workItemChip} disabled={disabled} onRemove={() => onWorkItem(localId, "")} /> : null}
            <ProposalWorkItemPicker
              workspaceId={workspaceId}
              items={workItems}
              excludeKeys={workItemChip ? new Set([workItemChip.key]) : EMPTY_KEYS}
              mode={workItemChip ? "change" : "add"}
              label={workItemChip ? "Change work item" : "Link work item"}
              triggerAriaLabel={workItemChip ? `Change work item for ${role}` : `Link work item to ${role}`}
              disabled={disabled}
              testId={`task-work-item-picker-${localId}`}
              onSelectKey={(key) => onWorkItem(localId, key)}
            />
          </div>
          {isLead ? null : (
            <div className="flex flex-wrap items-end gap-md">
              {primary ? (
                <div className="min-w-[10rem]">
                  <Select
                    label="Role model"
                    options={modelOptions}
                    value={model}
                    disabled={disabled}
                    onValueChange={(next) => next !== null && onModel(node.catalogRole, next)}
                  />
                </div>
              ) : (
                <span className="text-caption text-fg-muted">{`Role model: ${model || "vendor default"}`}</span>
              )}
              {primary && effortOptions.length > 0 ? (
                <div data-part="proposal-node-effort" className="min-w-[8rem]">
                  <Select
                    label="Role effort"
                    placeholder="Auto"
                    options={effortOptions}
                    value={effort}
                    disabled={disabled}
                    onValueChange={(next) => next !== null && onEffort(node.catalogRole, next)}
                  />
                </div>
              ) : null}
              <span className="text-caption text-fg-muted">{node.accountId ? `Account: ${node.accountId}` : "Account: chosen by the host"}</span>
              <span data-part="proposal-node-profile" className="text-caption text-fg-muted">
                {roleProfileLine(node.vendor, model, effort)}
              </span>
            </div>
          )}
          {isLead || modeLine === "" ? null : (
            <span data-part="proposal-node-mode" className="text-caption text-fg-muted">
              {modeLine}
            </span>
          )}
          {effortNote !== "" ? (
            <span data-part="proposal-node-effort-note" className="text-caption text-fg-muted">
              {effortNote}
            </span>
          ) : null}
          {warnings.map((w) => (
            <span key={`${w.kind}:${w.message}`} className="text-caption text-tone-warning-fg">
              {w.message}
            </span>
          ))}
        </>
      )}
    </li>
  );
});
