// The pure rules of Stop and Restart on a team task (desktop-app §5.2,
// host-api §5.3): which task state shows which control, and nothing else. The
// host re-checks every rule and refuses typed (tasks.task_not_running,
// tasks.task_not_restartable), so the UI only hides what cannot apply.

import type { TaskNodeVM } from "./teamTypes";

/** The active states whose stop transition lands in stopped (orchestration §3.1). */
const STOPPABLE: ReadonlySet<string> = new Set(["starting", "running", "asking", "checking"]);

/** A stopped or failed task can be restarted as a fresh attempt. */
const RESTARTABLE: ReadonlySet<string> = new Set(["stopped", "failed"]);

/** Stop shows on an active task: the agent is working, waiting on the user, or being checked. */
export function canStopTask(node: Pick<TaskNodeVM, "state">): boolean {
  return STOPPABLE.has(node.state);
}

/** Restart shows on a stopped or failed task; anything else needs another path (recover, follow up). */
export function canRestartTask(node: Pick<TaskNodeVM, "state">): boolean {
  return RESTARTABLE.has(node.state);
}

/** A task another attempt was already restarted from; Restart hides so the old node cannot double-restart. */
export function isSuperseded(node: Pick<TaskNodeVM, "taskId">, tasks: readonly Pick<TaskNodeVM, "retryOf">[]): boolean {
  return tasks.some((t) => t.retryOf === node.taskId);
}
