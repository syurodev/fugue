// Proto → view-model mappers for fugue.workitems.v1. Pure functions only;
// bigint and Timestamp fields come in from protobuf-es and leave as numbers.

import type { WorkItem, WorkItemLink, WorkItemPullRequest, WorkItemSnapshot, WorkItemStep, WorkItemSummary } from "../../gen/fugue/workitems/v1/workitems_pb";
import {
  WorkItemCombinedCI,
  WorkItemKind,
  WorkItemLinkSource,
  WorkItemLinkState,
  WorkItemLinkTargetKind,
  WorkItemListView,
  WorkItemPRReaderState,
  WorkItemSnapshotSource,
  WorkItemStatusCategory,
} from "../../gen/fugue/workitems/v1/workitems_pb";
import type {
  WorkItemCombinedCIVM,
  WorkItemDetailVM,
  WorkItemKindVM,
  WorkItemLinkSourceVM,
  WorkItemLinkStateVM,
  WorkItemLinkTargetKindVM,
  WorkItemListViewVM,
  WorkItemPRReaderStateVM,
  WorkItemSnapshotVM,
  WorkItemStatusCategoryVM,
  WorkItemStepVM,
  WorkItemSummaryVM,
} from "./workitemsTypes";

const tsMs = (t: { readonly seconds: bigint; readonly nanos: number } | undefined): number => (t ? Number(t.seconds) * 1000 + Math.floor(t.nanos / 1e6) : 0);

export function kindFromProto(kind: WorkItemKind): WorkItemKindVM {
  return kind === WorkItemKind.JIRA ? "jira" : "local";
}

export function statusCategoryFromProto(category: WorkItemStatusCategory): WorkItemStatusCategoryVM {
  if (category === WorkItemStatusCategory.IN_PROGRESS) return "in_progress";
  if (category === WorkItemStatusCategory.DONE) return "done";
  return "todo";
}

export function listViewFromProto(view: WorkItemListView): WorkItemListViewVM {
  return view === WorkItemListView.MINE ? "mine" : "all";
}

function snapshotFromProto(snapshot: WorkItemSnapshot | undefined): WorkItemSnapshotVM | null {
  if (!snapshot) return null;
  return {
    source: snapshot.source === WorkItemSnapshotSource.OAUTH ? "oauth" : "transcript",
    statusName: snapshot.statusName,
    statusCategory: statusCategoryFromProto(snapshot.statusCategory),
    fetchedAtMs: tsMs(snapshot.fetchedAt),
    title: snapshot.title,
    assignee: snapshot.assignee,
    fields: { ...snapshot.fields },
  };
}

function ciFromProto(ci: WorkItemCombinedCI): WorkItemCombinedCIVM {
  if (ci === WorkItemCombinedCI.WORK_ITEM_COMBINED_CI_SUCCESS) return "success";
  if (ci === WorkItemCombinedCI.WORK_ITEM_COMBINED_CI_PENDING) return "pending";
  if (ci === WorkItemCombinedCI.WORK_ITEM_COMBINED_CI_FAILURE) return "failure";
  return "none";
}

export function pullRequestFromProto(pr: WorkItemPullRequest): {
  repo: string;
  number: number;
  url: string;
  title: string;
  state: string;
  draft: boolean;
  reviewDecision: string;
  combinedCI: WorkItemCombinedCIVM;
  updatedAtMs: number;
} {
  return {
    repo: pr.repo,
    number: pr.number,
    url: pr.url,
    title: pr.title,
    state: pr.state,
    draft: pr.draft,
    reviewDecision: pr.reviewDecision,
    combinedCI: ciFromProto(pr.combinedCi),
    updatedAtMs: tsMs(pr.updatedAt),
  };
}

/** The fields WorkItemSummary and WorkItem share; protobuf-es messages are structurally compatible here. */
type SummaryShape = Omit<WorkItemSummary, "$typeName" | "$unknown">;
type DetailShape = Omit<WorkItem, "$typeName" | "$unknown">;

function summaryFromProto(s: SummaryShape): WorkItemSummaryVM {
  return {
    itemId: s.itemId,
    kind: kindFromProto(s.kind),
    externalKey: s.externalKey,
    externalSite: s.externalSite,
    boardKey: s.boardKey,
    key: s.key,
    workspaceId: s.workspaceId,
    statusCategory: statusCategoryFromProto(s.statusCategory),
    archivedAtMs: s.archivedAt ? tsMs(s.archivedAt) : null,
    revision: Number(s.revision),
    createdAtMs: tsMs(s.createdAt),
    updatedAtMs: tsMs(s.updatedAt),
    vaultLocked: s.vaultLocked,
    title: s.title,
    snapshot: snapshotFromProto(s.snapshot),
    pullRequests: [...s.pullRequests].map(pullRequestFromProto),
  };
}

/** The list view of a work item. */
export function workItemSummaryFromProto(s: WorkItemSummary): WorkItemSummaryVM {
  return summaryFromProto(s);
}

export function linkTargetKindFromProto(kind: WorkItemLinkTargetKind): WorkItemLinkTargetKindVM {
  switch (kind) {
    case WorkItemLinkTargetKind.SESSION:
      return "session";
    case WorkItemLinkTargetKind.TEAM:
      return "team";
    case WorkItemLinkTargetKind.BRANCH:
      return "branch";
    case WorkItemLinkTargetKind.PR:
      return "pr";
    default:
      return "session";
  }
}

export function linkSourceFromProto(source: WorkItemLinkSource): WorkItemLinkSourceVM {
  switch (source) {
    case WorkItemLinkSource.MCP_READ:
      return "mcp_read";
    case WorkItemLinkSource.BRANCH:
      return "branch";
    case WorkItemLinkSource.PR:
      return "pr";
    case WorkItemLinkSource.MENTION:
      return "mention";
    case WorkItemLinkSource.MANUAL:
      return "manual";
    case WorkItemLinkSource.TEAM_PROPOSAL:
      return "team_proposal";
    case WorkItemLinkSource.TEAM_TASK:
      return "team_task";
    default:
      return "prompt";
  }
}

export function linkStateFromProto(state: WorkItemLinkState): WorkItemLinkStateVM {
  if (state === WorkItemLinkState.SUGGESTED) return "suggested";
  if (state === WorkItemLinkState.DISMISSED) return "dismissed";
  return "linked";
}

function linkFromProto(link: WorkItemLink) {
  return {
    linkId: link.linkId,
    itemId: link.itemId,
    targetKind: linkTargetKindFromProto(link.targetKind),
    targetRef: link.targetRef,
    source: linkSourceFromProto(link.source),
    state: linkStateFromProto(link.state),
    firstAtMs: tsMs(link.firstAt),
    lastAtMs: tsMs(link.lastAt),
  };
}

function stepsFromProto(steps: readonly WorkItemStep[]): WorkItemStepVM[] {
  return steps.map((step) => ({ stepId: step.stepId, position: step.position, done: step.done, content: step.content }));
}

/** The full view of a work item (GetWorkItem and every mutation answer). */
export function workItemFromProto(item: DetailShape): WorkItemDetailVM {
  return {
    ...summaryFromProto(item),
    roots: [...item.roots],
    links: [...item.links].map(linkFromProto),
    steps: stepsFromProto(item.steps),
    note: item.note ? { revision: Number(item.note.revision), markdown: item.note.markdown } : null,
    sessionPlans: [...item.sessionPlans].map((plan) => ({
      sessionId: plan.sessionId,
      itemId: plan.itemId,
      updatedAtMs: tsMs(plan.updatedAt),
      steps: [...plan.steps].map((step) => ({ text: step.text, status: step.status })),
    })),
  };
}

export function prReaderStateFromProto(state: WorkItemPRReaderState): WorkItemPRReaderStateVM {
  if (state === WorkItemPRReaderState.WORK_ITEM_PR_READER_STATE_GH_MISSING) return "gh_missing";
  if (state === WorkItemPRReaderState.WORK_ITEM_PR_READER_STATE_GH_LOGGED_OUT) return "gh_logged_out";
  return "ok";
}
