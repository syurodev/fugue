import { useMemo } from "react";
import { Badge, Select, type SelectOption } from "../../../kit";

export interface ProposalBaseProps {
  /** The base the team will start from; "" is the lead's own branch. */
  readonly base: string;
  readonly edited: boolean;
  readonly leadBranch: string;
  /** The repository's local branches; empty hides the selector and shows the base as text. */
  readonly branches: readonly string[];
  readonly contextFiles: readonly string[];
  readonly disabled: boolean;
  readonly onBase: (base: string) => void;
}

/** The lead's own branch, the default, is the empty value. */
function leadLabel(leadBranch: string): string {
  return leadBranch ? `Lead's branch (${leadBranch})` : "Lead's branch";
}

/**
 * The team's base branch and the lead's context files (FUG-229). The owner
 * picks the base from the repository's local branches before approving; the
 * context files are shown as proposed. Names are untrusted text, drawn as text.
 */
export function ProposalBase({ base, edited, leadBranch, branches, contextFiles, disabled, onBase }: ProposalBaseProps) {
  const options = useMemo<readonly SelectOption[]>(() => {
    const names = base !== "" && !branches.includes(base) ? [base, ...branches] : branches;
    return [{ value: "", label: leadLabel(leadBranch) }, ...names.map((name) => ({ value: name, label: name }))];
  }, [base, branches, leadBranch]);
  if (branches.length === 0 && base === "" && contextFiles.length === 0) return null;
  return (
    <div data-part="proposal-base" className="flex flex-col gap-sm rounded-md border border-border p-md">
      <div className="flex flex-wrap items-end gap-md">
        {branches.length > 0 ? (
          <div className="min-w-[14rem]">
            <Select label="Base branch" options={options} value={base} disabled={disabled} onValueChange={(next) => next !== null && onBase(next)} />
          </div>
        ) : (
          <div className="flex flex-wrap items-center gap-xs">
            <span className="text-caption text-fg-muted">Base branch</span>
            <Badge code>{base || leadLabel(leadBranch)}</Badge>
          </div>
        )}
        {edited ? (
          <Badge variant="status" status="info">
            Edited
          </Badge>
        ) : null}
        <span className="text-caption text-fg-muted">The team branch starts from this branch's head, and the final merge targets it.</span>
      </div>
      {contextFiles.length > 0 ? (
        <div data-part="proposal-context-files" className="flex flex-wrap items-center gap-xs">
          <span className="text-caption text-fg-muted">Context files (copied into each task worktree)</span>
          {contextFiles.map((file) => (
            <Badge key={file} code>
              {file}
            </Badge>
          ))}
        </div>
      ) : null}
    </div>
  );
}
