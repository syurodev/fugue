// Failure UX RPC actions: detached session Resume/Close and unknown task
// recovery (FUG-149, desktop-app §6, activation §3). Every error is classified
// through `classifyHostError` so raw host/transport text never reaches the UI.

import type { Client } from "@connectrpc/connect";
import type { TaskService } from "../../gen/fugue/tasks/v1/tasks_pb";
import type { VendorService } from "../../gen/fugue/vendors/v1/vendors_pb";
import { classifyHostError, FailureActionError, type TaskRecoveryDecision, type UnknownTaskVM } from "./failureModel";

export interface RecoverTaskInput {
  readonly teamId: string;
  readonly taskId: string;
  readonly decision: TaskRecoveryDecision;
  readonly reason?: string;
}

export interface FailureActions {
  /** Resumes a detached vendor session using the vendor's own resume path. */
  resumeSession(sessionId: string): Promise<void>;
  /** Closes a detached vendor session permanently. */
  closeSession(sessionId: string): Promise<void>;
  /** Applies an explicit recovery decision to an `unknown` team task. */
  recoverTask(input: RecoverTaskInput): Promise<void>;
  /** Lists team tasks currently in the `unknown` state with their diff summary. */
  listUnknownTasks(): Promise<readonly UnknownTaskVM[]>;
}

interface Deps {
  readonly vendors: Client<typeof VendorService>;
  readonly tasks: Client<typeof TaskService>;
  readonly onSessionsChanged?: () => void;
}

export function createFailureActions({ vendors, tasks, onSessionsChanged }: Deps): FailureActions {
  return {
    async resumeSession(sessionId) {
      try {
        await vendors.resumeSession({ commandId: crypto.randomUUID(), sessionId });
        onSessionsChanged?.();
      } catch (error) {
        throw new FailureActionError(classifyHostError(error));
      }
    },
    async closeSession(sessionId) {
      try {
        await vendors.closeSession({ commandId: crypto.randomUUID(), sessionId });
        onSessionsChanged?.();
      } catch (error) {
        throw new FailureActionError(classifyHostError(error));
      }
    },
    async recoverTask({ teamId, taskId, decision, reason = "" }) {
      try {
        await tasks.recoverTask({
          commandId: crypto.randomUUID(),
          teamId,
          taskId,
          decision,
          reason,
        });
      } catch (error) {
        throw new FailureActionError(classifyHostError(error));
      }
    },
    async listUnknownTasks() {
      try {
        const TERMINAL_TEAM_STATES = new Set(["completed", "canceled", "closed", "done"]);
        const { teams } = await tasks.listTeams({});
        const activeTeams = teams.filter((summary) => !TERMINAL_TEAM_STATES.has(summary.state));
        const teamViews = await Promise.all(activeTeams.map((summary) => tasks.getTeam({ teamId: summary.teamId })));
        const unknownRefs: Array<{
          teamId: string;
          node: NonNullable<(typeof teamViews)[number]["team"]>["tasks"][number];
          fallbackView: NonNullable<(typeof teamViews)[number]["team"]>;
        }> = [];
        for (let i = 0; i < activeTeams.length; i++) {
          const team = teamViews[i]?.team;
          const summary = activeTeams[i];
          if (!team || !summary) continue;
          for (const node of team.tasks) {
            if (node.state === "unknown") {
              unknownRefs.push({ teamId: summary.teamId, node, fallbackView: team });
            }
          }
        }
        const details = await Promise.all(unknownRefs.map(({ teamId, node }) => tasks.getTeam({ teamId, diffTaskId: node.taskId })));
        return unknownRefs.map(({ teamId, node, fallbackView }, idx) => {
          const view = details[idx]?.team ?? fallbackView;
          return {
            teamId,
            taskId: node.taskId,
            role: node.catalogRole || node.hierarchyRole || "worker",
            goal: node.goal,
            worktreeState: view.vaultLocked ? "vault_locked" : view.diffText ? "dirty" : "clean",
            diffText: view.diffText,
            diffTruncated: view.diffTruncated,
            failureCode: node.failureCode,
          };
        });
      } catch (error) {
        throw new FailureActionError(classifyHostError(error));
      }
    },
  };
}
