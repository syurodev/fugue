// Maps the team protobuf messages and the `team:<id>` topic payloads to the
// view models, and classifies failures by the host's public code. Topic
// payloads cross a process boundary: every field is checked, never cast.

import { Code, ConnectError } from "@connectrpc/connect";
import type { ChannelLine, TaskNode, TeamSummary, TeamView, TeamWorkItem, UsageMetrics } from "../../gen/fugue/tasks/v1/tasks_pb";
import { WorkItemKind } from "../../gen/fugue/workitems/v1/workitems_pb";
import { publicCodeOf } from "../rpc/errorDetails";
import { type ChannelLineVM, type TaskNodeVM, TeamFailure, type TeamSummaryVM, type TeamViewVM, type UsageVM, type WorkItemChipVM } from "./teamTypes";
import { statusCategoryFromProto } from "./workitemsMappers";

const tsMs = (t: { readonly seconds: bigint; readonly nanos: number } | undefined): number => (t ? Number(t.seconds) * 1000 + Math.floor(t.nanos / 1e6) : 0);

/** One TH-12 chip of a team read; null when the message is absent or keyless. */
export function workItemChipFromProto(w: TeamWorkItem | undefined): WorkItemChipVM | null {
  if (!w || w.key === "") return null;
  return {
    key: w.key,
    kind: w.kind === WorkItemKind.JIRA ? "jira" : w.kind === WorkItemKind.LOCAL ? "local" : "",
    statusCategory: statusCategoryFromProto(w.statusCategory),
    title: w.title,
    unknownProject: w.unknownProject,
    unresolvable: w.unresolvable,
  };
}

export function summaryFromProto(s: TeamSummary): TeamSummaryVM {
  return {
    teamId: s.teamId,
    workspaceId: s.workspaceId,
    sessionId: s.sessionId,
    state: s.state,
    waitingReason: s.waitingReason,
    taskCount: s.taskCount,
    runningCount: s.runningCount,
    askingCount: s.askingCount,
    failedCount: s.failedCount,
    lastSeq: Number(s.lastSeq),
    updatedAtMs: tsMs(s.updatedAt),
  };
}

export function usageFromProto(u: UsageMetrics | undefined): UsageVM | null {
  if (!u) return null;
  return {
    inputTokens: Number(u.inputTokens),
    outputTokens: Number(u.outputTokens),
    cachedTokens: Number(u.cachedTokens),
    costMinor: Number(u.costMinor),
    currency: u.currency,
  };
}

export function taskFromProto(n: TaskNode): TaskNodeVM {
  return {
    taskId: n.taskId,
    parentTaskId: n.parentTaskId,
    retryOf: n.retryOf,
    followUpOf: n.followUpOf,
    followUpMode: n.followUpMode,
    followUpReason: n.followUpReason,
    attempt: n.attempt,
    hierarchyRole: n.hierarchyRole,
    catalogRole: n.catalogRole,
    vendor: n.vendor,
    model: n.model,
    effort: n.effort,
    permission: n.permission,
    accountId: n.accountId,
    state: n.state,
    failureCode: n.failureCode,
    sessionId: n.sessionId,
    goal: n.goal,
    writeScope: [...n.writeScope],
    dependsOn: [...n.dependsOn],
    lastChannelSeq: Number(n.lastChannelSeq),
    elapsedMs: Number(n.elapsedMs),
    name: n.name,
    usage: usageFromProto(n.usage),
    tools: n.tools.map((t) => ({ name: t.name, kind: t.kind, calls: t.calls })),
    startedAtMs: tsMs(n.startedAt),
    endedAtMs: tsMs(n.endedAt),
    toolSpans: n.toolSpans.map((s) => ({ name: s.name, kind: s.kind, startedAtMs: tsMs(s.startedAt), durationMs: Number(s.durationMs), status: s.status })),
    toolCallCount: n.toolCallCount,
    workItem: workItemChipFromProto(n.workItem),
    repo: n.repo,
  };
}

const EMPTY_SUMMARY: TeamSummaryVM = {
  teamId: "",
  workspaceId: "",
  sessionId: "",
  state: "",
  waitingReason: "",
  taskCount: 0,
  runningCount: 0,
  askingCount: 0,
  failedCount: 0,
  lastSeq: 0,
  updatedAtMs: 0,
};

export function viewFromProto(v: TeamView): TeamViewVM {
  return {
    summary: v.summary ? summaryFromProto(v.summary) : EMPTY_SUMMARY,
    vaultLocked: v.vaultLocked,
    title: v.title,
    brief: v.brief,
    budget: v.budget ? { maxAgents: v.budget.maxAgents, maxDurationSeconds: Number(v.budget.maxDurationSeconds) } : null,
    pendingRequestId: v.pendingRequestId,
    tasks: v.tasks.map(taskFromProto),
    diffText: v.diffText,
    diffTruncated: v.diffTruncated,
    totalUsage: usageFromProto(v.totalUsage),
    workItems: v.workItems.map(workItemChipFromProto).filter((w): w is WorkItemChipVM => w !== null),
    base: v.base,
    contextFiles: [...v.contextFiles],
    baseBranches: [...v.baseBranches],
    repoRequired: v.repoRequired,
    repos: [...v.repos],
    leadBranch: v.leadBranch,
    leadApprovalMode: v.leadApprovalMode,
    leadPermissionMode: v.leadPermissionMode,
  };
}

export function lineFromProto(l: ChannelLine): ChannelLineVM {
  return {
    channelSeq: Number(l.channelSeq),
    kind: l.kind,
    senderKind: l.senderKind,
    senderTaskId: l.senderTaskId,
    recipientTaskId: l.recipientTaskId,
    threadRoot: l.threadRootTaskId,
    attempt: l.attempt,
    sourceSeq: Number(l.sourceSeq),
    createdAtMs: tsMs(l.createdAt),
    content: l.content,
  };
}

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const str = (v: unknown): string => (typeof v === "string" ? v : "");
const int = (v: unknown): number => (typeof v === "number" && Number.isFinite(v) ? Math.trunc(v) : 0);

/** One channel line of a topic payload (host: channelLineWire), or null when it is not one. */
export function lineFromWire(raw: unknown): ChannelLineVM | null {
  if (!isRecord(raw)) return null;
  const channelSeq = int(raw.channel_seq);
  if (channelSeq <= 0) return null;
  return {
    channelSeq,
    kind: str(raw.kind),
    senderKind: str(raw.sender_kind),
    senderTaskId: str(raw.sender_task_id),
    recipientTaskId: str(raw.recipient_task_id),
    threadRoot: str(raw.thread_root_task_id),
    attempt: 0,
    sourceSeq: int(raw.source_seq),
    createdAtMs: int(raw.created_at),
    content: str(raw.content),
  };
}

/** The `lines` of a topic snapshot; a malformed line is skipped, a payload that is not an object gives none. */
export function linesFromSnapshot(raw: unknown): readonly ChannelLineVM[] {
  if (!isRecord(raw) || !Array.isArray(raw.lines)) return [];
  const lines: ChannelLineVM[] = [];
  for (const entry of raw.lines) {
    const line = lineFromWire(entry);
    if (line) lines.push(line);
  }
  return lines;
}

const PUBLIC_CODES: Readonly<Record<string, TeamFailure["kind"]>> = {
  "vault.locked": "vault_locked",
  "tasks.team_not_found": "team_not_found",
  "tasks.task_not_found": "task_not_found",
  "tasks.team_ended": "team_ended",
  "tasks.post_too_large": "post_too_large",
  "tasks.send_rate_limited": "send_rate_limited",
  "tasks.task_not_unknown": "task_not_unknown",
  "tasks.task_not_done": "task_not_done",
  "tasks.task_not_running": "task_not_running",
  "tasks.task_not_restartable": "task_not_restartable",
  "tasks.revision_conflict": "revision_conflict",
  "host.unavailable": "unavailable",
};

/** Classifies a failure by the host's public code and Connect code only; the message text is never read. */
export function classifyTeamError(error: unknown): TeamFailure {
  if (error instanceof TeamFailure) return error;
  const failure = ConnectError.from(error);
  const code = publicCodeOf(failure);
  const kind = code === undefined ? undefined : PUBLIC_CODES[code];
  if (kind) return new TeamFailure(kind, code);
  if (failure.code === Code.Unavailable || failure.code === Code.DeadlineExceeded) return new TeamFailure("unavailable", code);
  return new TeamFailure("failed", code);
}
