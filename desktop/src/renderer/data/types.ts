// The view models the data layer hands to components. They are compact, plain
// data (numbers instead of bigint, no protobuf `$typeName`), so views never
// import generated protobuf types. Every mapping from the wire lives in
// mappers.ts.

/** The lowercase kind name ("user_message"); a kind this client does not know is its decimal wire value. */
export type TranscriptKindName = string;

export interface TranscriptFileSummaryVM {
  readonly header: string;
  readonly added: number;
  readonly removed: number;
}

/** The name, event and result of one hook run (the host's typed hook view). */
export interface TranscriptHookVM {
  readonly name: string;
  readonly event: string;
  readonly outcome: string;
  readonly exitCode: number;
  /** False for a hook that started and never reported a result. */
  readonly answered: boolean;
}

export interface TranscriptViewVM {
  readonly text: string;
  /** The host cut the text; the full text is one `TranscriptItem` read away. */
  readonly truncated: boolean;
  readonly cutAt: number;
  readonly omittedBytes: number;
  readonly title: string;
  readonly input: string;
  readonly steps: readonly string[];
  readonly files: readonly TranscriptFileSummaryVM[];
  /** Set only on a hook run; its output is `text`. */
  readonly hook?: TranscriptHookVM;
  /** Set only on a `vendor_exit` notice: the code the vendor process ended with. */
  readonly exitCode?: number;
  /** Set only on a `code_change_published` notice: the vendor's address for the change. Untrusted; open it only through `openSafeHttpsUrl`. */
  readonly link?: string;
}

export interface TranscriptMetaVM {
  readonly origin: string;
  readonly model: string;
  readonly reasoningState: string;
  readonly tool: string;
  readonly status: string;
  readonly exitCode: number | undefined;
  readonly durationMillis: number;
  /** The vendor worker UUID that raised a tool call (agy swarm), for the worker chip; "" for the coordinator. */
  readonly workerId: string;
  readonly changeKind: string;
  readonly linesAdded: number;
  readonly linesRemoved: number;
  readonly requestKind: string;
  readonly decision: string;
  readonly decider: string;
  readonly receipt: string;
  readonly stepCount: number;
  readonly currentStep: number;
  readonly source: string;
  readonly proposalId: string;
  readonly agentCount: number;
  readonly taskId: string;
  readonly agent: string;
  readonly inputTokens: number;
  readonly outputTokens: number;
  readonly cacheTokens: number;
  readonly cost: number;
  readonly account: string;
  readonly window: string;
  readonly used: number;
  readonly resetAt: string;
  readonly level: string;
  readonly code: string;
  readonly contentTruncated: boolean;
  readonly rawTruncated: boolean;
  readonly originalContentBytes: number;
  readonly originalRawBytes: number;
  readonly filesAdded: number;
  readonly filesModified: number;
  readonly filesDeleted: number;
  readonly filesRenamed: number;
  readonly overlapped: boolean;
  /** A subagent item that runs detached from the lead's turn (FUG-238); its status stays `running` until the vendor reports the end. */
  readonly background: boolean;
}

/** One transcript item at its newest known revision. `sequence` never changes for an item. */
export interface TranscriptItemVM {
  readonly id: string;
  readonly turnId: string;
  readonly kind: TranscriptKindName;
  readonly sequence: number;
  readonly revision: number;
  readonly createdAt: string;
  readonly updatedAt: string;
  readonly metadata: TranscriptMetaVM;
  readonly view: TranscriptViewVM;
  /** The vault was locked: the view carries metadata only. */
  readonly contentLocked: boolean;
  readonly turnOrigin: string;
  /** The latest delta view while the item streams; a newer durable revision clears it. */
  readonly streaming?: TranscriptViewVM;
  /** Created from a delta before the host stored the item; never fetched, saved or sent. */
  readonly provisional?: boolean;
}

/** The view to render: the streaming one while the item streams, the durable one otherwise. */
export function displayView(item: TranscriptItemVM): TranscriptViewVM {
  return item.streaming ?? item.view;
}

/** A turn's or the session's state event. */
export interface TranscriptStateVM {
  readonly turnId: string;
  readonly state: string;
  readonly waitingReason: string;
  readonly outcome: string;
  readonly failureCode: string;
  readonly stopProof: string;
  readonly turnOrigin: string;
}

export interface TranscriptTurnStateVM {
  readonly turnId: string;
  readonly turnOrigin: string;
  readonly outcome: string;
  readonly state: string;
}

export interface TranscriptSnapshotVM {
  readonly sequence: number;
  readonly sessionState: string;
  readonly contentLocked: boolean;
  /** Open turns reported by the snapshot, oldest first. */
  readonly turns?: readonly TranscriptTurnStateVM[];
  /** The open items; history is read by page. */
  readonly items: readonly TranscriptItemVM[];
}

export interface TranscriptDeltaVM {
  readonly itemId: string;
  readonly baseRevision: number;
  /** The item's kind from the host; "unspecified" from an older host, then the view decides. */
  readonly kind: TranscriptKindName;
  readonly view: TranscriptViewVM;
}

/** A page of history read with `TranscriptPage`. */
export interface TranscriptPageVM {
  readonly items: readonly TranscriptItemVM[];
  /** Older items remain past this page. */
  readonly hasMore: boolean;
}

export interface TranscriptDetailVM {
  readonly item: TranscriptItemVM;
  /** The full stored content as the host sent it (redacted JSON), null when locked or absent. */
  readonly content: unknown;
  /** `item.view` with the full text folded in. */
  readonly view: TranscriptViewVM;
}

export interface InteractionOptionVM {
  readonly id: string;
  readonly label: string;
  readonly description: string;
}

export interface InteractionQuestionVM {
  readonly questionId: string;
  readonly prompt: string;
  /** The vendor's short label for the question; empty when it gave none. */
  readonly header: string;
  readonly options: readonly InteractionOptionVM[];
  readonly multiSelect: boolean;
  readonly allowText: boolean;
  readonly secret: boolean;
}

/** One pending approval, selection or question. (requestId, incarnation) pins it. */
export interface PendingInteractionVM {
  readonly requestId: string;
  readonly incarnation: string;
  readonly sessionId: string;
  readonly tool: string;
  readonly kind: string;
  readonly risk: string;
  readonly envTag: string;
  readonly summary: string;
  readonly detail: string;
  readonly body: string;
  readonly offeredOutcomes: readonly string[];
  readonly options: readonly InteractionOptionVM[];
  readonly grantScopeLabel: string;
  /** The vendor worker UUID a relayed request came from (agy swarm); "" for the coordinator. */
  readonly workerId?: string;
  readonly questions: readonly InteractionQuestionVM[];
}

export interface InteractionQuestionAnswerInput {
  readonly questionId: string;
  readonly optionIds?: readonly string[];
  readonly text?: string;
  readonly secretId?: string;
  /** Zeroed after the call. */
  readonly secretValue?: Uint8Array;
  readonly saveSecretName?: string;
  readonly saveScopeKind?: string;
  readonly saveScopeId?: string;
}

/** One human decision for a pending request. */
export interface AnswerInteractionInput {
  readonly requestId: string;
  readonly incarnation: string;
  readonly outcome: string;
  readonly optionId?: string;
  readonly text?: string;
  readonly answers?: readonly InteractionQuestionAnswerInput[];
}

export interface AnswerInteractionResult {
  readonly requestId: string;
  readonly outcome: string;
}

/**
 * Why an answer failed. `already_answered`, `expired` and `stale_incarnation`
 * mean the request is no longer pending, so it has left the shared state
 * already; `failed` leaves it pending so the user can try again.
 */
export type AnswerFailureKind = "already_answered" | "expired" | "stale_incarnation" | "failed";

export class AnswerInteractionError extends Error {
  constructor(
    readonly kind: AnswerFailureKind,
    message: string,
  ) {
    super(message);
    this.name = "AnswerInteractionError";
  }
}

export interface TranscriptLoadError {
  readonly scope: "newest" | "older";
  readonly message: string;
}
