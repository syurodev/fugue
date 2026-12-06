// The session slot with work items (`?session-preview=tasks` and `tasks-none`): five
// items linked to the session and one suggestion for the header dropdown (C1), and a
// transcript whose Jira read renders as the task card (C2), for the FUG-80 shots and runs.

import { create } from "@bufbuild/protobuf";
import { TimestampSchema } from "@bufbuild/protobuf/wkt";
import { TranscriptKind as K } from "../../gen/fugue/transcript/v1/transcript_pb";
import {
  CreateLocalWorkItemResponseSchema,
  DismissLinkResponseSchema,
  GetWorkItemResponseSchema,
  LinkWorkItemResponseSchema,
  ListWorkItemsResponseSchema,
  type WorkItem,
  WorkItemKind,
  WorkItemLinkSchema,
  WorkItemPRReaderState,
  WorkItemSchema,
  WorkItemSnapshotSchema,
  WorkItemSnapshotSource,
  WorkItemStatusCategory,
  type WorkItemSummary,
  WorkItemSummarySchema,
} from "../../gen/fugue/workitems/v1/workitems_pb";
import { entry, type PreviewScenario } from "./previewHost";
import { SESSION_ID } from "./scenarios";

const NOW_S = Math.floor(Date.now() / 1000);
const agoS = (seconds: number) => ({ seconds: BigInt(NOW_S - seconds), nanos: 0 });
const minute = 60;
const hour = 3600;

type Category = typeof WorkItemStatusCategory.TODO | typeof WorkItemStatusCategory.IN_PROGRESS | typeof WorkItemStatusCategory.DONE;

interface Spec {
  readonly itemId: string;
  readonly key: string;
  readonly title: string;
  readonly category: Category;
  readonly statusName: string;
  readonly local?: boolean;
  /** Seconds since the link last matched; the dropdown orders by it. */
  readonly linkAgoS?: number;
  readonly suggested?: boolean;
}

const SPECS: readonly Spec[] = [
  {
    itemId: "item-123",
    key: "PROJ-123",
    title: "Fix the retry policy for flaky vendor calls",
    category: WorkItemStatusCategory.IN_PROGRESS,
    statusName: "In Review",
    linkAgoS: 3 * minute,
  },
  {
    itemId: "item-118",
    key: "PROJ-118",
    title: "Webhook hardening for the event fan-out",
    category: WorkItemStatusCategory.IN_PROGRESS,
    statusName: "In Progress",
    linkAgoS: 25 * minute,
  },
  { itemId: "item-41", key: "OPS-41", title: "Rotate the deploy keys", category: WorkItemStatusCategory.TODO, statusName: "To Do", linkAgoS: 2 * hour },
  {
    itemId: "item-97",
    key: "PROJ-97",
    title: "Rate limits for the workbench API",
    category: WorkItemStatusCategory.DONE,
    statusName: "Done",
    linkAgoS: 5 * hour,
  },
  {
    itemId: "item-7",
    key: "PAY-7",
    title: "Split the invoice draft from the send path",
    category: WorkItemStatusCategory.TODO,
    statusName: "",
    local: true,
    linkAgoS: 26 * hour,
  },
  {
    itemId: "item-131",
    key: "PROJ-131",
    title: "Audit the vendor retry budget",
    category: WorkItemStatusCategory.TODO,
    statusName: "To Do",
    linkAgoS: 40 * minute,
    suggested: true,
  },
];

function summaryOf(spec: Spec): WorkItemSummary {
  return create(WorkItemSummarySchema, {
    itemId: spec.itemId,
    kind: spec.local ? WorkItemKind.LOCAL : WorkItemKind.JIRA,
    externalKey: spec.local ? "" : spec.key,
    externalSite: spec.local ? "" : "acme.atlassian.net",
    boardKey: spec.local ? spec.key : "",
    key: spec.key,
    workspaceId: "ws1",
    statusCategory: spec.category,
    revision: 3n,
    createdAt: agoS(72 * hour),
    updatedAt: agoS(spec.linkAgoS ?? hour),
    vaultLocked: false,
    title: spec.title,
    snapshot: spec.local
      ? undefined
      : create(WorkItemSnapshotSchema, {
          source: WorkItemSnapshotSource.TRANSCRIPT,
          statusName: spec.statusName,
          statusCategory: spec.category,
          fetchedAt: agoS(3 * minute),
          title: spec.title,
          assignee: "Sy",
        }),
    pullRequests: [],
  });
}

function detailOf(spec: Spec, linked: boolean): WorkItem {
  const item = create(WorkItemSchema, summaryOf(spec) as never);
  item.roots = ["desktop"];
  item.links = linked
    ? [
        create(WorkItemLinkSchema, {
          linkId: `link-${spec.itemId}`,
          itemId: spec.itemId,
          targetKind: 1,
          targetRef: SESSION_ID,
          source: spec.suggested ? 5 : 2,
          state: spec.suggested ? 2 : 1,
          firstAt: agoS(26 * hour),
          lastAt: agoS(spec.linkAgoS ?? hour),
        }),
      ]
    : [];
  return item;
}

const JIRA_ISSUE = JSON.stringify({
  key: "PROJ-123",
  fields: {
    summary: "Fix the retry policy for flaky vendor calls",
    status: { name: "In Review", statusCategory: { key: "indeterminate" } },
    assignee: { displayName: "Sy" },
  },
});

/** `none` is a session without items: the button reads Link task. */
export function taskLinksScenario(mode: "five" | "none"): PreviewScenario {
  const details = new Map(SPECS.map((spec) => [spec.itemId, detailOf(spec, mode === "five")]));
  const nowIso = (offsetS: number) => new Date(Date.now() - offsetS * 1000).toISOString();
  let nextLocal = 1;
  return {
    entries: [
      entry({
        itemId: "i1",
        turnId: "t1",
        kind: K.USER_MESSAGE,
        sequence: 1n,
        revision: 1n,
        createdAt: nowIso(300),
        updatedAt: nowIso(300),
        view: { text: "Read PROJ-123 and fix the retry policy it describes." },
      }),
      entry({
        itemId: "i2",
        turnId: "t1",
        kind: K.TOOL_CALL,
        sequence: 2n,
        revision: 1n,
        createdAt: nowIso(185),
        updatedAt: nowIso(180),
        metadata: { tool: "mcp__claude_ai_Atlassian__getJiraIssue", status: "succeeded", durationMillis: 410n },
        view: { title: "", input: JSON.stringify({ issueIdOrKey: "PROJ-123" }), text: JIRA_ISSUE },
      }),
      entry({
        itemId: "i3",
        turnId: "t1",
        kind: K.ASSISTANT_MESSAGE,
        sequence: 3n,
        revision: 1n,
        createdAt: nowIso(120),
        updatedAt: nowIso(120),
        metadata: { model: "claude-sonnet-4-6" },
        view: { text: "PROJ-123 asks for a bounded retry budget. I will start with the vendor client." },
      }),
    ],
    openItemIds: [],
    pending: [],
    sessions: [
      { sessionId: SESSION_ID, vendor: 1, state: "idle", workspaceId: "ws1", model: "claude-sonnet-4-6", effort: "high", rootName: "desktop" },
    ] as never,
    workitems: {
      listWorkItems: () =>
        create(ListWorkItemsResponseSchema, {
          items: SPECS.map(summaryOf),
          prReaderState: WorkItemPRReaderState.WORK_ITEM_PR_READER_STATE_OK,
          prReaderHint: "",
        }),
      getWorkItem: (req) =>
        create(GetWorkItemResponseSchema, {
          item: details.get(req.itemId),
          prReaderState: WorkItemPRReaderState.WORK_ITEM_PR_READER_STATE_OK,
          prReaderHint: "",
        }),
      dismissLink: (req) => {
        const link = details.get(req.itemId)?.links.find((candidate) => candidate.targetRef === req.targetRef);
        if (link) link.state = 3;
        return create(DismissLinkResponseSchema, { link });
      },
      linkWorkItem: (req) => {
        const refKey = req.itemRef.case === "url" ? (/\/browse\/([A-Za-z0-9_-]+)/.exec(req.itemRef.value)?.[1]?.toUpperCase() ?? "") : req.itemRef.value;
        const byRef = [...details.values()].find((candidate) => (req.itemRef.case === "itemId" ? candidate.itemId === refKey : candidate.key === refKey));
        const target = byRef ?? [...details.values()][0];
        const existing = target?.links.find((candidate) => candidate.targetRef === req.targetRef);
        if (existing) {
          existing.state = 1;
          existing.lastAt = create(TimestampSchema, { seconds: BigInt(Math.floor(Date.now() / 1000)) });
          return create(LinkWorkItemResponseSchema, { link: existing });
        }
        const created = create(WorkItemLinkSchema, {
          linkId: `link-new-${target?.itemId ?? ""}`,
          itemId: target?.itemId ?? "",
          targetKind: 1,
          targetRef: req.targetRef,
          source: 6,
          state: 1,
          firstAt: agoS(0),
          lastAt: agoS(0),
        });
        target?.links.push(created);
        return create(LinkWorkItemResponseSchema, { link: created });
      },
      createLocalWorkItem: (req) => {
        const spec: Spec = {
          itemId: `item-new-${nextLocal}`,
          key: `LOCAL-${nextLocal}`,
          title: req.title,
          category: WorkItemStatusCategory.TODO,
          statusName: "",
          local: true,
        };
        nextLocal += 1;
        const item = detailOf(spec, false);
        details.set(spec.itemId, item);
        return create(CreateLocalWorkItemResponseSchema, { item });
      },
    },
  };
}
