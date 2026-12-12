// Plain data for the team proposal card and the team board (FUG-147): the
// host's team read model, channel lines and the typed failure every team call
// rejects with. No protobuf types leave this layer.

import type { WorkItemStatusCategoryVM } from "./workitemsTypes";

/** A work item a proposal named (TH-12): the normalized key plus the item's data when one exists. `unknownProject` warns on the card. */
export interface WorkItemChipVM {
  readonly key: string;
  /** "jira", "local", or "" when the host has no item for the key yet. */
  readonly kind: WorkItemChipKind;
  readonly statusCategory: WorkItemStatusCategoryVM | "";
  /** Sealed: empty while the vault is locked or no snapshot exists. */
  readonly title: string;
  readonly unknownProject: boolean;
  /** The key cannot be linked when the team is approved (ambiguous, or no single Jira site); the card warns. */
  readonly unresolvable: boolean;
}

export type WorkItemChipKind = "" | "jira" | "local";

export type TeamFailureKind =
  | "vault_locked"
  | "team_not_found"
  | "task_not_found"
  | "team_ended"
  | "post_too_large"
  | "send_rate_limited"
  | "task_not_unknown"
  | "task_not_done"
  | "task_not_running"
  | "task_not_restartable"
  | "revision_conflict"
  | "busy"
  | "unavailable"
  | "failed";

/** A failed team call. `kind` comes from the host's public code and the Connect code only; the host's text is never shown. */
export class TeamFailure extends Error {
  constructor(
    readonly kind: TeamFailureKind,
    readonly publicCode: string | undefined = undefined,
  ) {
    super(kind);
    this.name = "TeamFailure";
  }
}

export interface TeamSummaryVM {
  readonly teamId: string;
  readonly workspaceId: string;
  readonly sessionId: string;
  readonly state: string;
  readonly waitingReason: string;
  readonly taskCount: number;
  readonly runningCount: number;
  readonly askingCount: number;
  readonly failedCount: number;
  readonly lastSeq: number;
  readonly updatedAtMs: number;
}

export interface TeamBudgetVM {
  readonly maxAgents: number;
  readonly maxDurationSeconds: number;
}

/** Token and cost usage of a task or a team. `costMinor` is integer minor units of `currency`; both are empty for a subscription account. */
export interface UsageVM {
  readonly inputTokens: number;
  readonly outputTokens: number;
  readonly cachedTokens: number;
  readonly costMinor: number;
  readonly currency: string;
}

export interface ToolUsageVM {
  readonly name: string;
  readonly kind: string;
  readonly calls: number;
}

/** One tool call of a task: name only, never arguments or output. `durationMs` is 0 while the call is pending or running. */
export interface ToolSpanVM {
  readonly name: string;
  readonly kind: string;
  readonly startedAtMs: number;
  readonly durationMs: number;
  readonly status: string;
}

export interface TaskNodeVM {
  readonly taskId: string;
  readonly parentTaskId: string;
  readonly retryOf: string;
  /** The done task this one follows up; empty when it is not a follow-up. */
  readonly followUpOf: string;
  /** "resumed", "fresh" or empty. */
  readonly followUpMode: string;
  /** A fixed code that says why a follow-up started fresh; empty otherwise. */
  readonly followUpReason: string;
  readonly attempt: number;
  readonly hierarchyRole: string;
  readonly catalogRole: string;
  readonly vendor: string;
  readonly model: string;
  /** The effort the task runs or ran with; empty is the vendor default. */
  readonly effort: string;
  /** The role's permission, "read" or "write" (FUG-233); empty when unknown or once the team is decided. */
  readonly permission: string;
  readonly accountId: string;
  readonly state: string;
  readonly failureCode: string;
  readonly sessionId: string;
  /** Sealed: empty while the vault is locked. */
  readonly goal: string;
  readonly writeScope: readonly string[];
  readonly dependsOn: readonly string[];
  readonly lastChannelSeq: number;
  readonly elapsedMs: number;
  /** Sealed with the goal: empty while the vault is locked. */
  readonly name: string;
  readonly usage: UsageVM | null;
  readonly tools: readonly ToolUsageVM[];
  /** 0 when the task has not started or not ended. */
  readonly startedAtMs: number;
  readonly endedAtMs: number;
  /** The most recent calls, oldest first; `toolCallCount` is every named call, so the difference is how many are not listed. */
  readonly toolSpans: readonly ToolSpanVM[];
  readonly toolCallCount: number;
  /** The item the proposal named for this task (TH-12); null when none or the vault is locked. */
  readonly workItem: WorkItemChipVM | null;
  /** The repository the task works in, relative to the workspace root (Q-119); "" is the root itself, and while the vault is locked. */
  readonly repo: string;
}

export interface TeamViewVM {
  readonly summary: TeamSummaryVM;
  readonly vaultLocked: boolean;
  readonly title: string;
  readonly brief: string;
  readonly budget: TeamBudgetVM | null;
  readonly pendingRequestId: string;
  readonly tasks: readonly TaskNodeVM[];
  readonly diffText: string;
  readonly diffTruncated: boolean;
  readonly totalUsage: UsageVM | null;
  /** The items the proposal named for the team as a whole (TH-12); empty for active teams. */
  readonly workItems: readonly WorkItemChipVM[];
  /** The team's base branch (FUG-229); "" is the lead's own branch. */
  readonly base: string;
  /** Paths copied into every task worktree under .fugue/context/. */
  readonly contextFiles: readonly string[];
  /** The local branches a proposed team may use as its base; empty once the team is decided. */
  readonly baseBranches: readonly string[];
  /** The workspace root is not a repository, so every agent must name one (Q-119, FUG-220); only while the team is proposed. */
  readonly repoRequired: boolean;
  /** The repositories the host found under that root, by name only (FUG-220); empty unless `repoRequired`. */
  readonly repos: readonly string[];
  /** The branch of the lead's workspace root, the default base; "" when unknown. */
  readonly leadBranch: string;
  /** The lead session's approval and native permission modes now, which a member started now inherits (FUG-233); "" when unknown or the team is decided. */
  readonly leadApprovalMode: string;
  readonly leadPermissionMode: string;
}

export interface ChannelLineVM {
  readonly channelSeq: number;
  readonly kind: string;
  readonly senderKind: string;
  readonly senderTaskId: string;
  readonly recipientTaskId: string;
  readonly threadRoot: string;
  readonly attempt: number;
  readonly sourceSeq: number;
  readonly createdAtMs: number;
  /** Sealed: empty while the vault is locked. */
  readonly content: string;
}

export interface PostChannelInput {
  readonly teamId: string;
  readonly threadTaskId: string;
  readonly toTaskId: string;
  readonly text: string;
}

/** What the host does with an unknown task (orchestration §3.1): continue it, keep its diff or cancel it. */
export type RecoverDecision = "resume" | "keep_diff" | "cancel";

/**
 * One user stop or restart of a team task (host-api §5.3). `expectedRevision`
 * is the team revision the caller last read (`summary.lastSeq`); the host
 * refuses a stale one with `revision_conflict` instead of writing.
 */
export interface TaskControlInput {
  readonly teamId: string;
  readonly taskId: string;
  readonly expectedRevision: number;
}

/** A follow-up of a done task (orchestration §5.5). `writeScope` is empty when the old task's scope is kept as it is. */
export interface FollowUpInput {
  readonly teamId: string;
  readonly taskId: string;
  readonly message: string;
  readonly writeScope: readonly string[];
}

export interface FollowUpResultVM {
  readonly task: TaskNodeVM;
  readonly mode: string;
  readonly freshReason: string;
}

export interface PruneResultVM {
  readonly removedWorktrees: number;
  readonly removedBranches: number;
}

/** host-api §5.3: one channel post is at most 4 KiB. */
export const CHANNEL_POST_MAX_BYTES = 4 * 1024;
