// Reads and writes for the task hub (fugue.workitems.v1). Every call is
// classified into a WorkItemFailure; the views never see a proto message.

import { create } from "@bufbuild/protobuf";
import type { Client } from "@connectrpc/connect";
import {
  WorkItemLinkTargetKind,
  WorkItemListView,
  WorkItemRootInputSchema,
  type WorkItemService,
  WorkItemStatusCategory,
  WorkItemStepInputSchema,
} from "../../gen/fugue/workitems/v1/workitems_pb";
import { prReaderStateFromProto, workItemFromProto, workItemSummaryFromProto } from "./workitemsMappers";
import {
  classifyWorkItemError,
  type PRReaderVM,
  type WorkItemDetailVM,
  type WorkItemListViewVM,
  type WorkItemStatusCategoryVM,
  type WorkItemSummaryVM,
} from "./workitemsTypes";

/** The page size ListWorkItems answers with at most (task-hub §9). */
export const WORK_ITEMS_PAGE_LIMIT = 200;

/** The list filter. An empty workspace id means every workspace. */
export interface WorkItemListFilter {
  readonly workspaceId?: string;
  readonly statusCategory?: WorkItemStatusCategoryVM;
  readonly view?: WorkItemListViewVM;
}

export interface WorkItemListResult {
  readonly items: readonly WorkItemSummaryVM[];
  /** Empty when the host has no next page. */
  readonly nextCursor: string;
  readonly prReader: PRReaderVM;
}

export interface WorkItemDetailResult {
  readonly item: WorkItemDetailVM;
  readonly prReader: PRReaderVM;
}

export interface WorkItemsActions {
  list(filter?: WorkItemListFilter, cursor?: string): Promise<WorkItemListResult>;
  get(itemId: string): Promise<WorkItemDetailResult>;
  /** Creates a local work item and returns its full view. */
  createLocal(workspaceId: string, title: string): Promise<WorkItemDetailVM>;
  link(input: LinkInput): Promise<string>;
  dismissLink(itemId: string, targetKind: WorkItemLinkTargetKindName, targetRef: string): Promise<void>;
  setRoots(itemId: string, expectedRevision: number, roots: readonly RootInput[]): Promise<WorkItemDetailVM>;
  updateSteps(itemId: string, expectedRevision: number, steps: readonly StepInput[]): Promise<WorkItemDetailVM>;
  updateNote(itemId: string, expectedRevision: number, markdown: string): Promise<number>;
  setLocalStatus(itemId: string, expectedRevision: number, statusCategory: WorkItemStatusCategoryVM): Promise<WorkItemDetailVM>;
  archive(itemId: string, expectedRevision: number): Promise<WorkItemDetailVM>;
  restore(itemId: string, expectedRevision: number): Promise<WorkItemDetailVM>;
  /** Asks the host to re-read Jira and GitHub for these items; fire-and-return. */
  refresh(itemIds: readonly string[]): Promise<PRReaderVM>;
}

export type WorkItemLinkTargetKindName = "session" | "team" | "branch" | "pr";

export interface LinkInput {
  readonly workspaceId: string;
  /** Exactly one of the three references. */
  readonly itemId?: string;
  readonly key?: string;
  readonly url?: string;
  readonly targetKind?: WorkItemLinkTargetKindName;
  readonly targetRef?: string;
}

export interface RootInput {
  readonly rootName: string;
  /** Only for a root the workspace does not have yet. */
  readonly path?: string;
  readonly access?: string;
}

export interface StepInput {
  readonly stepId?: string;
  readonly done?: boolean;
  readonly content?: string;
}

const statusCategoryToProto = (category: WorkItemStatusCategoryVM): WorkItemStatusCategory => {
  if (category === "in_progress") return WorkItemStatusCategory.IN_PROGRESS;
  if (category === "done") return WorkItemStatusCategory.DONE;
  return WorkItemStatusCategory.TODO;
};

const linkTargetKindToProto = (kind: WorkItemLinkTargetKindName): WorkItemLinkTargetKind => {
  switch (kind) {
    case "team":
      return WorkItemLinkTargetKind.TEAM;
    case "branch":
      return WorkItemLinkTargetKind.BRANCH;
    case "pr":
      return WorkItemLinkTargetKind.PR;
    default:
      return WorkItemLinkTargetKind.SESSION;
  }
};

async function guarded<T>(run: () => Promise<T>): Promise<T> {
  try {
    return await run();
  } catch (error) {
    throw classifyWorkItemError(error);
  }
}

export function createWorkItemsActions(client: Client<typeof WorkItemService>): WorkItemsActions {
  const reader = (state: ReturnType<typeof prReaderStateFromProto>, hint: string): PRReaderVM => ({ state, hint });
  return {
    async list(filter, cursor) {
      return guarded(async () => {
        const res = await client.listWorkItems({
          workspaceId: filter?.workspaceId ?? "",
          statusCategory: filter?.statusCategory ? statusCategoryToProto(filter.statusCategory) : WorkItemStatusCategory.UNSPECIFIED,
          view: filter?.view === "mine" ? WorkItemListView.MINE : WorkItemListView.ALL,
          cursor: cursor ?? "",
          limit: WORK_ITEMS_PAGE_LIMIT,
        });
        return {
          items: [...res.items].map(workItemSummaryFromProto),
          nextCursor: res.nextCursor,
          prReader: reader(prReaderStateFromProto(res.prReaderState), res.prReaderHint),
        };
      });
    },
    async get(itemId) {
      return guarded(async () => {
        const res = await client.getWorkItem({ itemId });
        if (!res.item) throw classifyWorkItemError(new Error("empty item"));
        return { item: workItemFromProto(res.item), prReader: reader(prReaderStateFromProto(res.prReaderState), res.prReaderHint) };
      });
    },
    async createLocal(workspaceId, title) {
      return guarded(async () => {
        const res = await client.createLocalWorkItem({ commandId: crypto.randomUUID(), workspaceId, title });
        if (!res.item) throw classifyWorkItemError(new Error("empty item"));
        return workItemFromProto(res.item);
      });
    },
    async link(input) {
      return guarded(async () => {
        const itemRef =
          input.itemId !== undefined
            ? { case: "itemId" as const, value: input.itemId }
            : input.url !== undefined
              ? { case: "url" as const, value: input.url }
              : { case: "key" as const, value: input.key ?? "" };
        const res = await client.linkWorkItem({
          workspaceId: input.workspaceId,
          itemRef,
          targetKind: linkTargetKindToProto(input.targetKind ?? "session"),
          targetRef: input.targetRef ?? "",
        });
        return res.link?.linkId ?? "";
      });
    },
    async dismissLink(itemId, targetKind, targetRef) {
      await guarded(async () => {
        await client.dismissLink({ itemId, targetKind: linkTargetKindToProto(targetKind), targetRef });
      });
    },
    async setRoots(itemId, expectedRevision, roots) {
      return guarded(async () => {
        const inputs = roots.map((root) => create(WorkItemRootInputSchema, { rootName: root.rootName, path: root.path ?? "", access: root.access ?? "" }));
        const res = await client.setWorkItemRoots({ itemId, expectedRevision: BigInt(expectedRevision), roots: inputs });
        if (!res.item) throw classifyWorkItemError(new Error("empty item"));
        return workItemFromProto(res.item);
      });
    },
    async updateSteps(itemId, expectedRevision, steps) {
      return guarded(async () => {
        const inputs = steps.map((step) =>
          create(WorkItemStepInputSchema, { stepId: step.stepId ?? "", done: step.done ?? false, content: step.content ?? "" }),
        );
        const res = await client.updateSteps({ itemId, expectedRevision: BigInt(expectedRevision), steps: inputs });
        if (!res.item) throw classifyWorkItemError(new Error("empty item"));
        return workItemFromProto(res.item);
      });
    },
    async updateNote(itemId, expectedRevision, markdown) {
      return guarded(async () => {
        const res = await client.updateNote({ itemId, expectedRevision: BigInt(expectedRevision), markdown });
        return Number(res.note?.revision ?? 0n);
      });
    },
    async setLocalStatus(itemId, expectedRevision, statusCategory) {
      return guarded(async () => {
        const res = await client.setLocalStatus({ itemId, expectedRevision: BigInt(expectedRevision), statusCategory: statusCategoryToProto(statusCategory) });
        if (!res.item) throw classifyWorkItemError(new Error("empty item"));
        return workItemFromProto(res.item);
      });
    },
    async archive(itemId, expectedRevision) {
      return guarded(async () => {
        const res = await client.archiveWorkItem({ itemId, expectedRevision: BigInt(expectedRevision) });
        if (!res.item) throw classifyWorkItemError(new Error("empty item"));
        return workItemFromProto(res.item);
      });
    },
    async restore(itemId, expectedRevision) {
      return guarded(async () => {
        const res = await client.restoreWorkItem({ itemId, expectedRevision: BigInt(expectedRevision) });
        if (!res.item) throw classifyWorkItemError(new Error("empty item"));
        return workItemFromProto(res.item);
      });
    },
    async refresh(itemIds) {
      return guarded(async () => {
        const res = await client.refreshWorkItems({ itemIds: [...itemIds] });
        return reader(prReaderStateFromProto(res.prReaderState), res.prReaderHint);
      });
    },
  };
}
