// The team reads and writes (fugue.tasks.v1.TaskService). Every failure is a
// `TeamFailure`; a post carries one command id for its whole life, so a retry
// after a lost answer never posts twice.

import type { Client } from "@connectrpc/connect";
import type { TaskService } from "../../gen/fugue/tasks/v1/tasks_pb";
import { classifyTeamError, lineFromProto, summaryFromProto, taskFromProto, viewFromProto } from "./teamMappers";
import type {
  ChannelLineVM,
  FollowUpInput,
  FollowUpResultVM,
  PostChannelInput,
  PruneResultVM,
  RecoverDecision,
  TaskControlInput,
  TaskNodeVM,
  TeamSummaryVM,
  TeamViewVM,
} from "./teamTypes";

export const CHANNEL_PAGE_LIMIT = 100;

export interface TeamActions {
  listTeams(): Promise<readonly TeamSummaryVM[]>;
  /** One team; `diffTaskId` asks for that task's diff (or the whole team's) in `diffText`. */
  getTeam(teamId: string, diffTaskId?: string): Promise<TeamViewVM>;
  /** A page of the channel, newest first in the host and oldest first here. `before` 0 reads the newest. */
  pageChannel(teamId: string, before: number): Promise<readonly ChannelLineVM[]>;
  /** Posts one user message and returns its `#n`. `commandId` makes a retry safe. */
  postChannelMessage(input: PostChannelInput, commandId: string): Promise<number>;
  recoverTask(teamId: string, taskId: string, decision: RecoverDecision, commandId: string): Promise<TaskNodeVM>;
  /** Follows up a done task with a new one under it. `commandId` makes a retry safe. */
  followUpTask(input: FollowUpInput, commandId: string): Promise<FollowUpResultVM>;
  /** Stops one active task; the worktree and diff are kept. `commandId` makes a retry safe. */
  stopTask(input: TaskControlInput, commandId: string): Promise<TaskNodeVM>;
  /** Restarts a stopped or failed task as a fresh queued attempt. `commandId` makes a retry safe. */
  restartTask(input: TaskControlInput, commandId: string): Promise<TaskNodeVM>;
  pruneWorktrees(): Promise<PruneResultVM>;
}

async function guarded<T>(call: () => Promise<T>): Promise<T> {
  try {
    return await call();
  } catch (error) {
    throw classifyTeamError(error);
  }
}

export function createTeamActions(client: Client<typeof TaskService>): TeamActions {
  return {
    listTeams: () => guarded(async () => (await client.listTeams({})).teams.map(summaryFromProto)),

    getTeam: (teamId, diffTaskId = "") =>
      guarded(async () => {
        const res = await client.getTeam({ teamId, diffTaskId });
        if (!res.team) throw classifyTeamError(new Error("empty team"));
        return viewFromProto(res.team);
      }),

    pageChannel: (teamId, before) =>
      guarded(async () => {
        const res = await client.pageChannel({ teamId, threadTaskId: "", before: BigInt(before), since: 0n, limit: CHANNEL_PAGE_LIMIT });
        return res.lines.map(lineFromProto).sort((a, b) => a.channelSeq - b.channelSeq);
      }),

    postChannelMessage: (input, commandId) =>
      guarded(async () => {
        const res = await client.postChannelMessage({
          commandId,
          teamId: input.teamId,
          threadTaskId: input.threadTaskId,
          toTaskId: input.toTaskId,
          text: input.text,
        });
        return Number(res.channelSeq);
      }),

    recoverTask: (teamId, taskId, decision, commandId) =>
      guarded(async () => {
        const res = await client.recoverTask({ commandId, teamId, taskId, decision, reason: "" });
        if (!res.task) throw classifyTeamError(new Error("empty task"));
        return taskFromProto(res.task);
      }),

    followUpTask: (input, commandId) =>
      guarded(async () => {
        const res = await client.followUpTask({
          commandId,
          teamId: input.teamId,
          taskId: input.taskId,
          message: input.message,
          writeScope: [...input.writeScope],
          deliverable: "",
        });
        if (!res.task) throw classifyTeamError(new Error("empty task"));
        return { task: taskFromProto(res.task), mode: res.followUpMode, freshReason: res.freshReason };
      }),

    stopTask: (input, commandId) =>
      guarded(async () => {
        const res = await client.stopTask({
          commandId,
          teamId: input.teamId,
          taskId: input.taskId,
          expectedRevision: BigInt(input.expectedRevision),
          reason: "",
        });
        if (!res.task) throw classifyTeamError(new Error("empty task"));
        return taskFromProto(res.task);
      }),

    restartTask: (input, commandId) =>
      guarded(async () => {
        const res = await client.restartTask({
          commandId,
          teamId: input.teamId,
          taskId: input.taskId,
          expectedRevision: BigInt(input.expectedRevision),
          reason: "",
        });
        if (!res.task) throw classifyTeamError(new Error("empty task"));
        return taskFromProto(res.task);
      }),

    pruneWorktrees: () =>
      guarded(async () => {
        const res = await client.pruneWorktrees({ retentionSeconds: 0n });
        return { removedWorktrees: res.removedWorktrees.length, removedBranches: res.removedBranches.length };
      }),
  };
}
