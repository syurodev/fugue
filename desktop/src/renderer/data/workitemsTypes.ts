// View models and the typed failure for the task hub (fugue.workitems.v1).
// The host seals titles, snapshots and note content; the mappers keep the
// vault_locked flag so views degrade to key, status and time only.

import { Code, ConnectError } from "@connectrpc/connect";
import { publicCodeOf } from "../rpc/errorDetails";

export type WorkItemKindVM = "jira" | "local";

export type WorkItemStatusCategoryVM = "todo" | "in_progress" | "done";

export type WorkItemListViewVM = "all" | "mine";

export type WorkItemSnapshotSourceVM = "oauth" | "transcript";

export type WorkItemLinkTargetKindVM = "session" | "team" | "branch" | "pr";

export type WorkItemLinkSourceVM = "prompt" | "mcp_read" | "branch" | "pr" | "mention" | "manual" | "team_proposal" | "team_task";

export type WorkItemLinkStateVM = "linked" | "suggested" | "dismissed";

export type WorkItemPRReaderStateVM = "ok" | "gh_missing" | "gh_logged_out";

export type WorkItemCombinedCIVM = "none" | "success" | "pending" | "failure";

export interface WorkItemPullRequestVM {
  readonly repo: string;
  readonly number: number;
  readonly url: string;
  /** Empty while the vault is locked: the host strips sealed PR titles. */
  readonly title: string;
  readonly state: string;
  readonly draft: boolean;
  readonly reviewDecision: string;
  readonly combinedCI: WorkItemCombinedCIVM;
  readonly updatedAtMs: number;
}

export interface WorkItemSnapshotVM {
  readonly source: WorkItemSnapshotSourceVM;
  readonly statusName: string;
  readonly statusCategory: WorkItemStatusCategoryVM;
  /** When the host read the snapshot; a snapshot older than a day renders as stale. */
  readonly fetchedAtMs: number;
  readonly title: string;
  readonly assignee: string;
  /** The configured extra Jira fields, by display name. */
  readonly fields: Readonly<Record<string, string>>;
}

export interface WorkItemLinkVM {
  readonly linkId: string;
  readonly itemId: string;
  readonly targetKind: WorkItemLinkTargetKindVM;
  readonly targetRef: string;
  readonly source: WorkItemLinkSourceVM;
  readonly state: WorkItemLinkStateVM;
  readonly firstAtMs: number;
  readonly lastAtMs: number;
}

export interface WorkItemStepVM {
  readonly stepId: string;
  readonly position: number;
  readonly done: boolean;
  readonly content: string;
}

export interface WorkItemNoteVM {
  readonly revision: number;
  readonly markdown: string;
}

export interface SessionPlanVM {
  readonly sessionId: string;
  readonly itemId: string;
  readonly updatedAtMs: number;
  readonly steps: readonly { readonly text: string; readonly status: string }[];
}

export interface WorkItemSummaryVM {
  readonly itemId: string;
  readonly kind: WorkItemKindVM;
  readonly externalKey: string;
  readonly externalSite: string;
  readonly boardKey: string;
  /** The display key: the Jira key, or the local board key. */
  readonly key: string;
  readonly workspaceId: string;
  readonly statusCategory: WorkItemStatusCategoryVM;
  readonly archivedAtMs: number | null;
  readonly revision: number;
  readonly createdAtMs: number;
  readonly updatedAtMs: number;
  readonly vaultLocked: boolean;
  /** Empty while the vault is locked. */
  readonly title: string;
  readonly snapshot: WorkItemSnapshotVM | null;
  readonly pullRequests: readonly WorkItemPullRequestVM[];
}

export interface WorkItemDetailVM extends WorkItemSummaryVM {
  readonly roots: readonly string[];
  readonly links: readonly WorkItemLinkVM[];
  readonly steps: readonly WorkItemStepVM[];
  readonly note: WorkItemNoteVM | null;
  readonly sessionPlans: readonly SessionPlanVM[];
}

/** The one refresh answer the list and the detail both surface. */
export interface PRReaderVM {
  readonly state: WorkItemPRReaderStateVM;
  /** Install or login hint for the gh reader; empty when ok. */
  readonly hint: string;
}

export type WorkItemFailureKind =
  | "not_found"
  | "revision_conflict"
  | "invalid_key"
  | "root_not_in_workspace"
  | "jira_not_connected"
  | "config_invalid"
  | "vault_locked"
  | "unavailable"
  | "failed";

/** A work item call refused, classified by the host's public code only. */
export class WorkItemFailure extends Error {
  readonly kind: WorkItemFailureKind;
  readonly publicCode: string | undefined;

  constructor(kind: WorkItemFailureKind, publicCode?: string) {
    super(publicCode ? `work item call failed: ${publicCode}` : "work item call failed");
    this.name = "WorkItemFailure";
    this.kind = kind;
    this.publicCode = publicCode;
  }
}

const PUBLIC_CODES: Readonly<Record<string, WorkItemFailureKind>> = {
  "workitems.not_found": "not_found",
  "workitems.revision_conflict": "revision_conflict",
  "workitems.invalid_key": "invalid_key",
  "workitems.root_not_in_workspace": "root_not_in_workspace",
  "workitems.jira_not_connected": "jira_not_connected",
  "workitems.config_invalid": "config_invalid",
  "vault.locked": "vault_locked",
};

export function classifyWorkItemError(error: unknown): WorkItemFailure {
  if (error instanceof WorkItemFailure) return error;
  const failure = ConnectError.from(error);
  const code = publicCodeOf(failure);
  const kind = code === undefined ? undefined : PUBLIC_CODES[code];
  if (kind) return new WorkItemFailure(kind, code);
  if (failure.code === Code.Unavailable || failure.code === Code.DeadlineExceeded) return new WorkItemFailure("unavailable", code);
  return new WorkItemFailure("failed", code);
}
