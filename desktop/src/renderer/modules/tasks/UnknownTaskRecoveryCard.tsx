import { GitBranch } from "lucide-react";
import { Badge, Banner, Button, PanelCard } from "../../../kit";
import { type TaskRecoveryDecision, type UnknownTaskVM, useFailureActions } from "../../data";

export interface UnknownTaskRecoveryCardProps {
  readonly task: UnknownTaskVM;
  readonly disabled?: boolean;
  readonly onRecovered?: (decision: TaskRecoveryDecision) => void;
}

function worktreeLabel(state: string): string {
  switch (state) {
    case "dirty":
      return "Uncommitted diff present";
    case "vault_locked":
      return "Vault locked (diff hidden)";
    default:
      return "Worktree clean";
  }
}

/**
 * Recovery card for a task in the `unknown` state (desktop-app §6, activation §3).
 * Shows worktree state and available diff summary with explicit Continue,
 * Keep diff, and Cancel actions guarded against double-click.
 */
export function UnknownTaskRecoveryCard({ task, disabled = false, onRecovered }: UnknownTaskRecoveryCardProps) {
  const { busy, error, recoverTask } = useFailureActions();
  const vaultLocked = task.worktreeState === "vault_locked";
  const actionsDisabled = disabled || busy || vaultLocked;

  const decide = async (decision: TaskRecoveryDecision) => {
    const ok = await recoverTask({ teamId: task.teamId, taskId: task.taskId, decision });
    if (ok) onRecovered?.(decision);
  };

  return (
    <div data-testid={`unknown-task-card-${task.taskId}`} className="flex flex-col gap-xs">
      <PanelCard>
        <div className="flex flex-col gap-sm">
          <div className="flex flex-wrap items-center justify-between gap-sm">
            <div className="flex items-center gap-sm">
              <GitBranch className="size-[var(--icon-md)] text-icon-muted" strokeWidth={1.5} aria-hidden />
              <span className="text-label text-fg">
                {task.role} · {task.taskId}
              </span>
            </div>
            <div className="flex items-center gap-xs">
              <Badge variant="status" status="warning">
                Unknown
              </Badge>
              <Badge>{worktreeLabel(task.worktreeState)}</Badge>
            </div>
          </div>

          {task.goal ? <div className="text-body text-fg-muted">{task.goal}</div> : null}

          {task.diffText ? (
            <pre
              data-testid={`unknown-task-diff-${task.taskId}`}
              className="max-h-40 overflow-auto rounded-md border border-border-subtle bg-surface-base p-sm font-mono text-small text-fg"
            >
              {task.diffText}
              {task.diffTruncated ? "\n… (diff truncated)" : ""}
            </pre>
          ) : null}

          {vaultLocked ? (
            <div data-testid={`unknown-task-vault-locked-${task.taskId}`} className="text-small text-fg-muted">
              Unlock the vault to inspect the worktree diff before choosing a recovery action.
            </div>
          ) : null}

          <div className="flex flex-wrap items-center gap-xs pt-xxs">
            <Button
              size="sm"
              variant="primary"
              disabled={actionsDisabled}
              data-testid={`unknown-task-continue-${task.taskId}`}
              onClick={() => void decide("continue")}
            >
              Continue
            </Button>
            <Button
              size="sm"
              variant="secondary"
              disabled={actionsDisabled}
              data-testid={`unknown-task-keep-diff-${task.taskId}`}
              onClick={() => void decide("keep_diff")}
            >
              Keep diff
            </Button>
            <Button
              size="sm"
              variant="danger"
              disabled={actionsDisabled}
              data-testid={`unknown-task-cancel-${task.taskId}`}
              onClick={() => void decide("cancel")}
            >
              Cancel
            </Button>
          </div>
        </div>
      </PanelCard>
      {error ? (
        <div data-testid={`unknown-task-error-${task.taskId}`}>
          <Banner kind={error.tone} title={error.title} message={error.message} />
        </div>
      ) : null}
    </div>
  );
}
