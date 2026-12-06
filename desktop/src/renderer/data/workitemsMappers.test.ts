import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import {
  SessionPlanSchema,
  WorkItemCombinedCI,
  WorkItemKind,
  WorkItemLinkSchema,
  WorkItemLinkSource,
  WorkItemLinkState,
  WorkItemLinkTargetKind,
  WorkItemNoteSchema,
  WorkItemSchema,
  WorkItemSnapshotSource,
  WorkItemStatusCategory,
  WorkItemStepSchema,
  type WorkItemSummary,
  WorkItemSummarySchema,
} from "../../gen/fugue/workitems/v1/workitems_pb";
import {
  linkSourceFromProto,
  linkStateFromProto,
  linkTargetKindFromProto,
  prReaderStateFromProto,
  workItemFromProto,
  workItemSummaryFromProto,
} from "./workitemsMappers";
import { classifyWorkItemError, WorkItemFailure } from "./workitemsTypes";

const ago = (seconds: number) => ({ seconds: BigInt(seconds), nanos: 0 });

function summaryProto(): WorkItemSummary {
  const base: MessageInitShape<typeof WorkItemSummarySchema> = {
    itemId: "item-1",
    kind: WorkItemKind.JIRA,
    key: "PROJ-12",
    externalKey: "PROJ-12",
    externalSite: "acme.atlassian.net",
    workspaceId: "ws1",
    statusCategory: WorkItemStatusCategory.IN_PROGRESS,
    revision: 7n,
    createdAt: ago(1000),
    updatedAt: ago(60),
    vaultLocked: false,
    title: "Fix the retry policy",
    snapshot: {
      source: WorkItemSnapshotSource.TRANSCRIPT,
      statusName: "In Review",
      statusCategory: WorkItemStatusCategory.IN_PROGRESS,
      fetchedAt: ago(30),
      title: "Fix the retry policy",
      assignee: "Sy",
      fields: { Sprint: "24.6" },
    },
    pullRequests: [
      {
        repo: "syurodev/fugue",
        number: 128,
        url: "https://github.com/syurodev/fugue/pull/128",
        title: "fix: retry policy",
        state: "open",
        draft: false,
        reviewDecision: "APPROVED",
        combinedCi: WorkItemCombinedCI.WORK_ITEM_COMBINED_CI_SUCCESS,
        updatedAt: ago(45),
      },
    ],
  };
  return create(WorkItemSummarySchema, base);
}

describe("work item mappers", () => {
  it("maps a summary with its snapshot and PR CI color", () => {
    const vm = workItemSummaryFromProto(summaryProto());
    expect(vm.key).toBe("PROJ-12");
    expect(vm.statusCategory).toBe("in_progress");
    expect(vm.revision).toBe(7);
    expect(vm.snapshot?.source).toBe("transcript");
    expect(vm.snapshot?.statusName).toBe("In Review");
    expect(vm.snapshot?.fields).toEqual({ Sprint: "24.6" });
    expect(vm.pullRequests[0]?.combinedCI).toBe("success");
    expect(vm.pullRequests[0]?.number).toBe(128);
  });

  it("maps the full item with links, steps, note and session plans", () => {
    const item = create(WorkItemSchema, {
      itemId: "item-1",
      kind: WorkItemKind.JIRA,
      key: "PROJ-12",
      externalKey: "PROJ-12",
      externalSite: "acme.atlassian.net",
      workspaceId: "ws1",
      statusCategory: WorkItemStatusCategory.IN_PROGRESS,
      revision: 7n,
      createdAt: ago(1000),
      updatedAt: ago(60),
      vaultLocked: false,
      title: "Fix the retry policy",
      snapshot: {
        source: WorkItemSnapshotSource.TRANSCRIPT,
        statusName: "In Review",
        statusCategory: WorkItemStatusCategory.IN_PROGRESS,
        fetchedAt: ago(30),
        title: "Fix the retry policy",
        assignee: "Sy",
        fields: { Sprint: "24.6" },
      },
      pullRequests: [],
    });
    item.roots = ["desktop"];
    item.links = [
      create(WorkItemLinkSchema, {
        linkId: "l1",
        itemId: "item-1",
        targetKind: WorkItemLinkTargetKind.PR,
        targetRef: "owner/repo#12",
        source: WorkItemLinkSource.BRANCH,
        state: WorkItemLinkState.LINKED,
        firstAt: ago(90),
        lastAt: ago(10),
      }),
    ];
    item.steps = [create(WorkItemStepSchema, { stepId: "s1", position: 0, done: true, content: "plan" })];
    item.note = create(WorkItemNoteSchema, { revision: 3n, markdown: "note" });
    item.sessionPlans = [
      create(SessionPlanSchema, { sessionId: "sess-1", itemId: "item-1", updatedAt: ago(5), steps: [{ text: "step", status: "completed" }] }),
    ];
    const vm = workItemFromProto(item);
    expect(vm.roots).toEqual(["desktop"]);
    expect(vm.links[0]?.targetKind).toBe("pr");
    expect(vm.links[0]?.source).toBe("branch");
    expect(vm.steps[0]?.content).toBe("plan");
    expect(vm.note?.revision).toBe(3);
    expect(vm.sessionPlans[0]?.steps[0]?.status).toBe("completed");
  });

  it("maps link enums and the gh reader state", () => {
    expect(linkTargetKindFromProto(WorkItemLinkTargetKind.TEAM)).toBe("team");
    expect(linkSourceFromProto(WorkItemLinkSource.MCP_READ)).toBe("mcp_read");
    expect(linkSourceFromProto(WorkItemLinkSource.TEAM_PROPOSAL)).toBe("team_proposal");
    expect(linkStateFromProto(WorkItemLinkState.DISMISSED)).toBe("dismissed");
    expect(prReaderStateFromProto(2)).toBe("gh_missing");
    expect(prReaderStateFromProto(3)).toBe("gh_logged_out");
    expect(prReaderStateFromProto(1)).toBe("ok");
  });

  it("classifies failures by the host's public code and connection state", () => {
    expect(classifyWorkItemError(new WorkItemFailure("revision_conflict", "workitems.revision_conflict")).kind).toBe("revision_conflict");
    expect(new WorkItemFailure("not_found", "workitems.not_found").publicCode).toBe("workitems.not_found");
  });
});
