// The task hub preview (`?workitems-preview=1`): the frame with the work
// items list open, fed by an in-memory WorkItemService, for the TH-E08 shots
// and the TH-E10 keyboard run. `scene=detail` opens a detail pane beside it.

import { create } from "@bufbuild/protobuf";
import { useMemo } from "react";
import { Vendor, VendorSessionSchema } from "../../gen/fugue/vendors/v1/vendors_pb";
import {
  DismissLinkResponseSchema,
  GetWorkItemResponseSchema,
  ListWorkItemsResponseSchema,
  RefreshWorkItemsResponseSchema,
  SessionPlanSchema,
  SetLocalStatusResponseSchema,
  SetWorkItemRootsResponseSchema,
  UpdateNoteResponseSchema,
  UpdateStepsResponseSchema,
  type WorkItem,
  WorkItemCombinedCI,
  WorkItemKind,
  WorkItemLinkSchema,
  WorkItemListView,
  WorkItemNoteSchema,
  WorkItemPRReaderState,
  WorkItemSchema,
  WorkItemSnapshotSchema,
  WorkItemSnapshotSource,
  WorkItemStatusCategory,
  WorkItemStepSchema,
  type WorkItemSummary,
  WorkItemSummarySchema,
} from "../../gen/fugue/workitems/v1/workitems_pb";
import type { ThemeMode } from "../../kit";
import { HostDataProvider } from "../data";
import { AppFrame } from "../frame/AppFrame";
import type { FrameData } from "../frame/frameData";
import { SAMPLE_SESSIONS, SAMPLE_WORKSPACES } from "../frame/sampleData";
import { createPreviewHost, type PreviewScenario } from "./previewHost";

const NOW_S = Math.floor(Date.now() / 1000);
const agoS = (seconds: number) => ({ seconds: BigInt(NOW_S - seconds), nanos: 0 });
const minute = 60;
const hour = 3600;

type Category = typeof WorkItemStatusCategory.TODO | typeof WorkItemStatusCategory.IN_PROGRESS | typeof WorkItemStatusCategory.DONE;

interface ItemSpec {
  readonly itemId: string;
  readonly key: string;
  readonly title: string;
  readonly category: Category;
  readonly workspaceId: string;
  readonly kind?: "jira" | "local";
  readonly site?: string;
  /** Hours since the snapshot was read; absent for a snapshotless local item. */
  readonly readHoursAgo?: number;
  readonly checklist?: readonly { readonly content: string; readonly done: boolean }[];
  readonly pr?: { readonly repo: string; readonly number: number; readonly title: string; readonly ci: WorkItemCombinedCI };
  readonly runningSession?: string;
  readonly note?: string;
}

const SPECS: readonly ItemSpec[] = [
  {
    itemId: "item-118",
    key: "PROJ-118",
    title: "Webhook hardening for the event fan-out",
    category: WorkItemStatusCategory.IN_PROGRESS,
    workspaceId: "ws1",
    site: "acme.atlassian.net",
    readHoursAgo: 30,
    checklist: [
      { content: "verify HMAC signatures", done: true },
      { content: "add replay window", done: true },
      { content: "pin the secret rotation", done: false },
    ],
    pr: { repo: "syurodev/fugue", number: 131, title: "feat: webhook hardening", ci: WorkItemCombinedCI.WORK_ITEM_COMBINED_CI_PENDING },
    runningSession: "sess-running",
  },
  {
    itemId: "item-123",
    key: "PROJ-123",
    title: "Fix the retry policy for flaky vendor calls",
    category: WorkItemStatusCategory.TODO,
    workspaceId: "ws1",
    site: "acme.atlassian.net",
    readHoursAgo: 0.2,
    checklist: [{ content: "reproduce the storm", done: false }],
    pr: { repo: "syurodev/fugue", number: 128, title: "fix: retry policy", ci: WorkItemCombinedCI.WORK_ITEM_COMBINED_CI_SUCCESS },
  },
  {
    itemId: "item-41",
    key: "OPS-41",
    title: "Rotate the deploy keys",
    category: WorkItemStatusCategory.TODO,
    workspaceId: "ws2",
    site: "acme.atlassian.net",
    readHoursAgo: 3,
  },
  {
    itemId: "item-97",
    key: "PROJ-97",
    title: "Rate limits for the workbench API",
    category: WorkItemStatusCategory.DONE,
    workspaceId: "ws1",
    site: "acme.atlassian.net",
    readHoursAgo: 5,
    checklist: [
      { content: "budget table", done: true },
      { content: "enforce per token", done: true },
    ],
    pr: { repo: "syurodev/fugue", number: 119, title: "feat: rate limits", ci: WorkItemCombinedCI.WORK_ITEM_COMBINED_CI_FAILURE },
  },
  {
    itemId: "item-7",
    key: "PAY-7",
    title: "Split the invoice draft from the send path",
    category: WorkItemStatusCategory.IN_PROGRESS,
    workspaceId: "ws2",
    kind: "local",
    readHoursAgo: undefined,
    checklist: [{ content: "draft the shape", done: true }],
  },
  {
    itemId: "item-88",
    key: "OPS-88",
    title: "Index the audit journal by workspace",
    category: WorkItemStatusCategory.DONE,
    workspaceId: "ws2",
    site: "acme.atlassian.net",
    readHoursAgo: 26,
    note: "Owner asked to keep the retention note here until the archive job lands.",
  },
];

function summaryOf(spec: ItemSpec): WorkItemSummary {
  const local = spec.kind === "local";
  return create(WorkItemSummarySchema, {
    itemId: spec.itemId,
    kind: local ? WorkItemKind.LOCAL : WorkItemKind.JIRA,
    externalKey: local ? "" : spec.key,
    externalSite: local ? "" : (spec.site ?? ""),
    boardKey: local ? spec.key : "",
    key: spec.key,
    workspaceId: spec.workspaceId,
    statusCategory: spec.category,
    revision: 3n,
    createdAt: agoS(72 * hour),
    updatedAt: agoS(2 * minute + (spec.itemId.length % 5) * 631),
    vaultLocked: false,
    title: spec.title,
    snapshot:
      spec.readHoursAgo === undefined
        ? undefined
        : create(WorkItemSnapshotSchema, {
            source: WorkItemSnapshotSource.TRANSCRIPT,
            statusName: spec.category === WorkItemStatusCategory.DONE ? "Done" : spec.category === WorkItemStatusCategory.IN_PROGRESS ? "In Review" : "To Do",
            statusCategory: spec.category,
            fetchedAt: agoS(Math.round(spec.readHoursAgo * hour)),
            title: spec.title,
            assignee: "Sy",
            fields: { Sprint: "24.6" },
          }),
    pullRequests: spec.pr
      ? [
          {
            repo: spec.pr.repo,
            number: spec.pr.number,
            url: `https://github.com/${spec.pr.repo}/pull/${spec.pr.number}`,
            title: spec.pr.title,
            state: "OPEN",
            draft: false,
            reviewDecision: "APPROVED",
            combinedCi: spec.pr.ci,
            updatedAt: agoS(40 * minute),
          },
        ]
      : [],
  });
}

const ITEMS: WorkItemSummary[] = SPECS.map(summaryOf);

function detailOf(spec: ItemSpec): WorkItem {
  const item = create(WorkItemSchema, summaryOf(spec) as never);
  item.roots = [spec.workspaceId === "ws1" ? "desktop" : "core"];
  item.links = [
    ...(spec.runningSession
      ? [
          create(WorkItemLinkSchema, {
            linkId: `link-${spec.itemId}`,
            itemId: spec.itemId,
            targetKind: 1,
            targetRef: spec.runningSession,
            source: 1,
            state: 1,
            firstAt: agoS(26 * hour),
            lastAt: agoS(30 * minute),
          }),
        ]
      : []),
    ...(spec.itemId === "item-118"
      ? [
          create(WorkItemLinkSchema, {
            linkId: "link-118-branch",
            itemId: spec.itemId,
            targetKind: 3,
            targetRef: "desktop:feat/PROJ-118-webhook-hardening",
            source: 3,
            state: 1,
            firstAt: agoS(26 * hour),
            lastAt: agoS(20 * minute),
          }),
          create(WorkItemLinkSchema, {
            linkId: "link-118-suggest",
            itemId: spec.itemId,
            targetKind: 1,
            targetRef: "sess-idle",
            source: 5,
            state: 2,
            firstAt: agoS(2 * hour),
            lastAt: agoS(2 * hour),
          }),
        ]
      : []),
  ];
  item.steps = (spec.checklist ?? []).map((step, index) =>
    create(WorkItemStepSchema, { stepId: `${spec.itemId}-s${index}`, position: index, done: step.done, content: step.content }),
  );
  item.note = spec.note === undefined ? undefined : create(WorkItemNoteSchema, { revision: 2n, markdown: spec.note });
  item.sessionPlans =
    spec.runningSession === undefined
      ? []
      : [
          create(SessionPlanSchema, {
            sessionId: spec.runningSession,
            itemId: spec.itemId,
            updatedAt: agoS(10 * minute),
            steps: [
              { text: "harden the HMAC check", status: "completed" },
              { text: "write the replay window", status: "in_progress" },
              { text: "run the e2e suite", status: "pending" },
            ],
          }),
        ];
  return item;
}

const DETAILS = new Map(SPECS.map((spec) => [spec.itemId, detailOf(spec)]));

function workitemsScenario(): PreviewScenario {
  return {
    entries: [],
    pending: [],
    sessions: [
      create(VendorSessionSchema, {
        sessionId: "sess-running",
        workspaceId: "ws1",
        vendor: Vendor.CLAUDE,
        model: "Claude Sonnet 4",
        state: "running",
        updatedAt: new Date().toISOString(),
      }),
    ],
    openItemIds: [],
    workitems: {
      listWorkItems: (req) => {
        let items = ITEMS;
        if (req.view === WorkItemListView.MINE) items = ITEMS.filter((item) => item.itemId === "item-118" || item.itemId === "item-123");
        if (req.workspaceId !== "") items = items.filter((item) => item.workspaceId === req.workspaceId);
        return create(ListWorkItemsResponseSchema, { items, prReaderState: WorkItemPRReaderState.WORK_ITEM_PR_READER_STATE_OK, prReaderHint: "" });
      },
      getWorkItem: (req) =>
        create(GetWorkItemResponseSchema, {
          item: DETAILS.get(req.itemId),
          prReaderState: WorkItemPRReaderState.WORK_ITEM_PR_READER_STATE_OK,
          prReaderHint: "",
        }),
      updateSteps: (req) => {
        const current = DETAILS.get(req.itemId);
        if (current)
          current.steps = req.steps.map((step, index) =>
            create(WorkItemStepSchema, {
              stepId: step.stepId !== "" ? step.stepId : `${req.itemId}-n${index}`,
              position: index,
              done: step.done,
              content: step.content,
            }),
          );
        return create(UpdateStepsResponseSchema, { item: current });
      },
      updateNote: (req) => {
        const current = DETAILS.get(req.itemId);
        if (current) current.note = create(WorkItemNoteSchema, { revision: (current.note?.revision ?? 0n) + 1n, markdown: req.markdown });
        return create(UpdateNoteResponseSchema, { note: current?.note });
      },
      setWorkItemRoots: (req) => {
        const current = DETAILS.get(req.itemId);
        if (current) current.roots = req.roots.map((root) => root.rootName);
        return create(SetWorkItemRootsResponseSchema, { item: current });
      },
      dismissLink: (req) => {
        for (const current of DETAILS.values()) {
          for (const link of current.links) {
            if (link.targetKind === req.targetKind && link.targetRef === req.targetRef) link.state = 3;
          }
        }
        return create(DismissLinkResponseSchema, {});
      },
      setLocalStatus: (req) => {
        const current = DETAILS.get(req.itemId);
        if (current) current.statusCategory = req.statusCategory;
        return create(SetLocalStatusResponseSchema, { item: current });
      },
      refreshWorkItems: (req) =>
        create(RefreshWorkItemsResponseSchema, {
          scheduled: [...req.itemIds],
          skippedFresh: [],
          prReaderState: WorkItemPRReaderState.WORK_ITEM_PR_READER_STATE_OK,
          prReaderHint: "",
        }),
    },
  };
}

const params = () => new URLSearchParams(window.location.search);
const themeParam = (): ThemeMode => (params().get("theme") === "dark" ? "dark" : "light");

const LIST_PANE = { kind: "workitems" as const, title: "Tasks" };
const DETAIL_PANE = { kind: "workitems" as const, title: "PROJ-118", subtitle: "Webhook hardening for the event fan-out", itemId: "item-118" };

export function WorkitemsPreview() {
  const host = useMemo(() => createPreviewHost(workitemsScenario()), []);
  const frameData = useMemo<FrameData>(
    () => ({
      workspaces: SAMPLE_WORKSPACES,
      sessions: SAMPLE_SESSIONS,
      initialPanes: params().get("scene") === "detail" ? [LIST_PANE, DETAIL_PANE] : [LIST_PANE],
      fillPanes: [LIST_PANE],
    }),
    [],
  );
  return (
    <HostDataProvider data={host.data}>
      <AppFrame
        initialTheme={themeParam()}
        platformOverride="darwin"
        initialPreset={params().get("scene") === "detail" ? "2-up" : "1-up"}
        data={frameData}
        requestedSection={{ section: "workitems", nonce: 1 }}
      />
    </HostDataProvider>
  );
}
