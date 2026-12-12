// The view models the composer and the session list read: vendors and their
// capabilities, model lists, workspaces and vendor sessions. Plain data, no
// protobuf types (mappers are in composerMappers.ts).

export type VendorId = "claude" | "codex" | "agy";

export const VENDOR_IDS: readonly VendorId[] = ["claude", "codex", "agy"];

export const VENDOR_LABELS: Readonly<Record<VendorId, string>> = { claude: "Claude", codex: "Codex", agy: "Antigravity" };

export type PermissionModeSwitch = "none" | "immediate" | "next_turn";

export interface PermissionModeOptionVM {
  readonly id: string;
  readonly label: string;
  /** The vendor approves actions on its own in this mode. */
  readonly autoApproves: boolean;
}

export interface VendorCapabilityVM {
  readonly effort: boolean;
  readonly steer: boolean;
  readonly modelList: boolean;
  readonly imageInput: boolean;
  readonly fileInput: boolean;
  readonly permissionModeSwitch: PermissionModeSwitch;
  readonly permissionModeOptions: readonly PermissionModeOptionVM[];
  readonly liveModelSwitch: boolean;
  readonly contextUsage: boolean;
  readonly liveMcpControl: boolean;
  readonly backgroundTaskControl: boolean;
}

/** The effort levels a vendor can offer, in order; "" is the vendor default. The composer's chip and the proposal card read the same list. */
export const EFFORT_LEVELS: readonly { readonly id: string; readonly label: string }[] = [
  { id: "", label: "Auto" },
  { id: "low", label: "low" },
  { id: "medium", label: "med" },
  { id: "high", label: "high" },
  { id: "xhigh", label: "xhigh" },
  { id: "max", label: "max" },
];

/** The effort ids a vendor accepts (without the default); empty when its capability has no effort. */
export function effortIdsOf(capability: VendorCapabilityVM): readonly string[] {
  return capability.effort ? EFFORT_LEVELS.filter((e) => e.id !== "").map((e) => e.id) : [];
}

/**
 * The effort ids one model offers: the listing's own levels when it named them,
 * else the vendor capability's `base`. The listing can only narrow the
 * capability (a vendor without effort offers none), and an empty model id reads
 * the entry the vendor marks as its default. Ids outside Fugue's set never pass.
 */
export function effortIdsForModel(base: readonly string[], models: VendorModelsVM | undefined, modelId: string): readonly string[] {
  if (base.length === 0) return base;
  const listed = models && models.unavailableReason === "" ? models.models : [];
  const entry = modelId === "" ? listed.find((m) => m.isDefault) : listed.find((m) => m.id === modelId);
  if (!entry?.effortsKnown) return base;
  return entry.efforts.filter((id) => base.includes(id));
}

/** What the composer assumes about a vendor whose probe has not answered: nothing optional. */
export const NO_CAPABILITY_VM: VendorCapabilityVM = {
  effort: false,
  steer: false,
  modelList: false,
  imageInput: false,
  fileInput: false,
  permissionModeSwitch: "none",
  permissionModeOptions: [],
  liveModelSwitch: false,
  contextUsage: false,
  liveMcpControl: false,
  backgroundTaskControl: false,
};

/** What a probe found out about one vendor CLI. */
export interface VendorProbeVM {
  readonly vendor: VendorId;
  /** `ok`, `not_installed`, `failed` or `timed_out`. */
  readonly outcome: string;
  /** `logged_in`, `logged_out` or `unknown`. */
  readonly login: string;
  readonly version: string;
  readonly capability: VendorCapabilityVM;
}

export interface VendorSessionVM {
  readonly sessionId: string;
  readonly vendor: VendorId | undefined;
  readonly state: string;
  readonly waitingReason: string;
  readonly workspaceId: string;
  readonly rootName: string;
  readonly model: string;
  readonly effort: string;
  /** The one-line plain-text title the vendor gave the session; empty until it reports one. Never markdown. */
  readonly title: string;
  /** The mode the vendor reports as in effect. */
  readonly permissionMode: string;
  /** A requested mode the vendor has not confirmed yet. */
  readonly pendingPermissionMode: string;
  readonly availablePermissionModes: readonly string[];
  /** Why the host closed the session: `user_request`, `vendor_exit`, `host_stop`, `actor_failure`, or empty. */
  readonly closeReason: string;
  /** The host's reading of whether Resume can work (a vendor id, resume support, a proved stop). */
  readonly resumable: boolean;
  /** Why a stopped session cannot resume: `no_handle`, `vendor_cannot`, `stop_unproved`, or empty. */
  readonly resumeBlock: string;
  /** A stopped session whose newest turn ended unknown: the stop came mid-turn, so that turn may not have finished. */
  readonly lastTurnUnknown: boolean;
  /** The live state of the running turn: empty, `queued`, `requesting`, or a vendor status such as `compacting`. Never stored; gone when the turn ends. */
  readonly activity: string;
  /** The thinking tokens of the running turn so far; 0 when none are reported. */
  readonly activityThinkingTokens: number;
  /** The parent Task tool item id of a live subagent, or empty. Never stored. */
  readonly subagentParentItemId: string;
  /** Live nested-work event count for the running subagent; 0 when none. Never stored. */
  readonly subagentEvents: number;
  /** How many subagents the session still runs detached from its turn; the session is working while it is above 0. Never stored. */
  readonly backgroundAgents: number;
  /** The team the session belongs to, the lead's session (the lead's own id on the lead) and its role name; empty for a lone session. */
  readonly teamId: string;
  readonly leadSessionId: string;
  readonly roleName: string;
  /** The branch the session was started on and, in a linked worktree, that folder; empty when unknown. */
  readonly branch: string;
  readonly worktreePath: string;
  readonly createdAt: string;
  readonly updatedAt: string;
}

export interface ContextUsageCategoryVM {
  readonly name: string;
  readonly tokens: number;
  readonly deferred: boolean;
}

export interface ContextUsageVM {
  readonly model: string;
  readonly usedTokens: number;
  readonly windowTokens: number;
  readonly percentage: number;
  readonly categories: readonly ContextUsageCategoryVM[];
  readonly autoCompactEnabled: boolean;
  readonly autoCompactAt: number;
}

export interface McpServerStatusVM {
  readonly name: string;
  readonly status: string;
}

export interface McpAuthResultVM {
  readonly authUrl: string;
  readonly callbackExpected: boolean;
}

export interface BackgroundTaskResultVM {
  readonly background: boolean;
}

export interface CancelQueuedResultVM {
  readonly cancelled: readonly string[];
  readonly stillQueued: readonly string[];
}

/** A host command of the `fugue:` group. `name` has no leading slash. */
export interface FugueCommandVM {
  readonly name: string;
  readonly available: boolean;
}

/** A command of the vendor's own list: `name` has no leading slash; `description` is empty when the vendor gave none. */
export interface VendorCommandVM {
  readonly name: string;
  readonly description: string;
}

/**
 * One session's slash commands. Names and descriptions are the vendor's own text, never trusted (the host has
 * cut the description to one short line), shown as plain text only. Names have no leading slash.
 * `revision` is the host's `commands_revision`: the same revision means the same list.
 */
export interface SessionCommandsVM {
  readonly revision: number;
  readonly vendor: readonly VendorCommandVM[];
  readonly fugue: readonly FugueCommandVM[];
}

export interface VendorModelVM {
  readonly id: string;
  readonly label: string;
  readonly isDefault: boolean;
  /** The effort ids the listing says this model offers, already inside Fugue's set. Read only when `effortsKnown`. */
  readonly efforts: readonly string[];
  /** False when the listing said nothing about effort (an older CLI): the vendor capability applies. */
  readonly effortsKnown: boolean;
}

/** One vendor's model list. A model name is the vendor's text: show it, never act on it. */
export interface VendorModelsVM {
  readonly models: readonly VendorModelVM[];
  /** `not_installed`, `logged_out`, `listing_unsupported`, `timeout`, `failed`, or empty. */
  readonly unavailableReason: string;
  /** The host is refreshing the list; ask again soon. */
  readonly refreshing: boolean;
}

export interface WorkspaceDirEntryVM {
  readonly name: string;
  readonly kind: string;
  readonly size: number;
  /** Matches a .gitignore of the root or the workspace's files.exclude, or lies in such a directory (FUG-267). */
  readonly ignored: boolean;
}

/** One ranked Quick open result: a file of one root of the workspace; `path` is root-relative with slashes. */
export interface FoundFileVM {
  readonly rootName: string;
  readonly path: string;
}

export interface FileSearchVM {
  readonly files: readonly FoundFileVM[];
  /** Some root has more files than the host indexes, so a file past its cap cannot be found. */
  readonly truncated: boolean;
}

export interface WorkspaceRootVM {
  readonly name: string;
  readonly missing: boolean;
}

export interface WorkspaceSummaryVM {
  readonly id: string;
  readonly name: string;
}

export interface WorkspaceVM {
  readonly id: string;
  readonly name: string;
  readonly roots: readonly WorkspaceRootVM[];
}

/** One file attached to a prompt. */
export interface PromptAttachmentInput {
  readonly name: string;
  readonly mediaType: string;
  readonly data: Uint8Array;
}

/** What a draft session starts with. Empty `model` is the vendor's default. */
export interface DraftStartInput {
  readonly vendor: VendorId;
  readonly workspaceId: string;
  readonly rootName: string;
  readonly model: string;
  readonly effort: string;
  readonly permissionMode: string;
  readonly text: string;
  readonly attachments?: readonly PromptAttachmentInput[];
}

/** Why a start or a send failed: the host's public code (for example `vendor.capacity`) and its message. */
export class DraftSendError extends Error {
  constructor(
    readonly code: string,
    message: string,
    /** The session exists already: a retry sends the prompt again and does not start another. */
    readonly sessionId: string | undefined,
  ) {
    super(message);
    this.name = "DraftSendError";
  }
}
