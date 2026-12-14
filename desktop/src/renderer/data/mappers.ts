// The only place wire messages become view models. Generated protobuf types
// stay behind this file.

import type { Option, PendingRequest, Question } from "../../gen/fugue/interaction/v1/interaction_pb";
import {
  type TranscriptDelta,
  type TranscriptEntry,
  TranscriptKind,
  type TranscriptMetadata,
  type TranscriptSnapshot,
  type TranscriptStateEvent,
  type TranscriptView,
} from "../../gen/fugue/transcript/v1/transcript_pb";
import type {
  InteractionOptionVM,
  InteractionQuestionVM,
  PendingInteractionVM,
  TranscriptDeltaVM,
  TranscriptItemVM,
  TranscriptMetaVM,
  TranscriptSnapshotVM,
  TranscriptStateVM,
  TranscriptViewVM,
} from "./types";

// Sequences, revisions and byte counts stay far below 2^53.
const num = (value: bigint | number): number => Number(value);

export function kindName(kind: TranscriptKind): string {
  return TranscriptKind[kind]?.toLowerCase() ?? String(kind);
}

export function viewFromProto(view: TranscriptView | undefined): TranscriptViewVM {
  return {
    text: view?.text ?? "",
    truncated: view?.truncated ?? false,
    cutAt: view?.cutAt ?? 0,
    omittedBytes: view?.omittedBytes ?? 0,
    title: view?.title ?? "",
    input: view?.input ?? "",
    steps: view?.steps ?? [],
    files: (view?.files ?? []).map((f) => ({ header: f.header, added: f.added, removed: f.removed })),
    hook: view?.hook
      ? { name: view.hook.name, event: view.hook.event, outcome: view.hook.outcome, exitCode: view.hook.exitCode, answered: view.hook.answered }
      : undefined,
    exitCode: view?.exitCode,
    link: view?.link ?? "",
  };
}

function metaFromProto(m: TranscriptMetadata | undefined): TranscriptMetaVM {
  return {
    origin: m?.origin ?? "",
    model: m?.model ?? "",
    reasoningState: m?.reasoningState ?? "",
    tool: m?.tool ?? "",
    status: m?.status ?? "",
    exitCode: m?.exitCode,
    durationMillis: num(m?.durationMillis ?? 0n),
    workerId: m?.workerId ?? "",
    changeKind: m?.changeKind ?? "",
    linesAdded: num(m?.linesAdded ?? 0n),
    linesRemoved: num(m?.linesRemoved ?? 0n),
    requestKind: m?.requestKind ?? "",
    decision: m?.decision ?? "",
    decider: m?.decider ?? "",
    receipt: m?.receipt ?? "",
    stepCount: num(m?.stepCount ?? 0n),
    currentStep: num(m?.currentStep ?? 0n),
    source: m?.source ?? "",
    proposalId: m?.proposalId ?? "",
    agentCount: num(m?.agentCount ?? 0n),
    taskId: m?.taskId ?? "",
    agent: m?.agent ?? "",
    inputTokens: num(m?.inputTokens ?? 0n),
    outputTokens: num(m?.outputTokens ?? 0n),
    cacheTokens: num(m?.cacheTokens ?? 0n),
    cost: m?.cost ?? 0,
    account: m?.account ?? "",
    window: m?.window ?? "",
    used: m?.used ?? 0,
    resetAt: m?.resetAt ?? "",
    level: m?.level ?? "",
    code: m?.code ?? "",
    contentTruncated: m?.contentTruncated ?? false,
    rawTruncated: m?.rawTruncated ?? false,
    originalContentBytes: num(m?.originalContentBytes ?? 0n),
    originalRawBytes: num(m?.originalRawBytes ?? 0n),
    filesAdded: num(m?.filesAdded ?? 0n),
    filesModified: num(m?.filesModified ?? 0n),
    filesDeleted: num(m?.filesDeleted ?? 0n),
    filesRenamed: num(m?.filesRenamed ?? 0n),
    overlapped: m?.overlapped ?? false,
    background: m?.background ?? false,
  };
}

/** The fields a page entry, a topic item and a snapshot item share. */
interface WireItem {
  readonly itemId: string;
  readonly turnId: string;
  readonly kind: TranscriptKind;
  readonly sequence: bigint;
  readonly revision: bigint;
  readonly metadata?: TranscriptMetadata;
  readonly view?: TranscriptView;
  readonly turnOrigin: string;
}

export function itemFromProto(wire: WireItem, extra: { createdAt?: string; updatedAt?: string; contentLocked?: boolean } = {}): TranscriptItemVM {
  return {
    id: wire.itemId,
    turnId: wire.turnId,
    kind: kindName(wire.kind),
    sequence: num(wire.sequence),
    revision: num(wire.revision),
    createdAt: extra.createdAt ?? "",
    updatedAt: extra.updatedAt ?? "",
    metadata: metaFromProto(wire.metadata),
    view: viewFromProto(wire.view),
    contentLocked: extra.contentLocked ?? false,
    turnOrigin: wire.turnOrigin,
  };
}

export function entryFromProto(entry: TranscriptEntry): TranscriptItemVM {
  return itemFromProto(entry, { createdAt: entry.createdAt, updatedAt: entry.updatedAt, contentLocked: entry.contentLocked });
}

export function snapshotFromProto(snapshot: TranscriptSnapshot): TranscriptSnapshotVM {
  return {
    sequence: num(snapshot.sequence),
    sessionState: snapshot.sessionState,
    contentLocked: snapshot.contentLocked,
    turns: snapshot.turns.map((t) => ({ turnId: t.turnId, turnOrigin: t.turnOrigin, outcome: t.outcome, state: t.state })),
    items: snapshot.items.map((item) => itemFromProto(item, { contentLocked: snapshot.contentLocked })),
  };
}

export function stateFromProto(state: TranscriptStateEvent): TranscriptStateVM {
  return {
    turnId: state.turnId,
    state: state.state,
    waitingReason: state.waitingReason,
    outcome: state.outcome,
    failureCode: state.failureCode,
    stopProof: state.stopProof,
    turnOrigin: state.turnOrigin,
  };
}

export function deltaFromProto(delta: TranscriptDelta): TranscriptDeltaVM {
  return { itemId: delta.itemId, baseRevision: num(delta.baseRevision), kind: kindName(delta.kind), view: viewFromProto(delta.view) };
}

const optionFromProto = (o: Option): InteractionOptionVM => ({ id: o.id, label: o.label, description: o.description });

function questionFromProto(q: Question): InteractionQuestionVM {
  return {
    questionId: q.questionId,
    prompt: q.prompt,
    header: q.header,
    options: q.options.map(optionFromProto),
    multiSelect: q.multiSelect,
    allowText: q.allowText,
    secret: q.secret,
  };
}

export function pendingFromProto(r: PendingRequest): PendingInteractionVM {
  return {
    requestId: r.requestId,
    incarnation: r.incarnation,
    sessionId: r.sessionId,
    tool: r.tool,
    kind: r.kind,
    risk: r.risk,
    envTag: r.envTag,
    summary: r.summary,
    detail: r.detail,
    body: r.body,
    offeredOutcomes: r.offeredOutcomes,
    options: r.options.map(optionFromProto),
    grantScopeLabel: r.grantScopeLabel,
    workerId: r.workerId,
    questions: r.questions.map(questionFromProto),
  };
}

// The `interaction` topic carries JSON with the host's snake_case field names.
interface WireJsonOption {
  id?: string;
  label?: string;
  description?: string;
}
interface WireJsonQuestion {
  question_id?: string;
  prompt?: string;
  header?: string;
  options?: WireJsonOption[];
  multi_select?: boolean;
  allow_text?: boolean;
  secret?: boolean;
}
export interface WireJsonPending {
  request_id?: string;
  incarnation?: string;
  session_id?: string;
  tool?: string;
  kind?: string;
  risk?: string;
  env_tag?: string;
  summary?: string;
  detail?: string;
  body?: string;
  offered_outcomes?: string[];
  options?: WireJsonOption[];
  grant_scope_label?: string;
  worker_id?: string;
  questions?: WireJsonQuestion[];
}

const jsonOption = (o: WireJsonOption): InteractionOptionVM => ({ id: o.id ?? "", label: o.label ?? "", description: o.description ?? "" });

export function pendingFromJson(r: WireJsonPending): PendingInteractionVM {
  return {
    requestId: r.request_id ?? "",
    incarnation: r.incarnation ?? "",
    sessionId: r.session_id ?? "",
    tool: r.tool ?? "",
    kind: r.kind ?? "",
    risk: r.risk ?? "",
    envTag: r.env_tag ?? "",
    summary: r.summary ?? "",
    detail: r.detail ?? "",
    body: r.body ?? "",
    offeredOutcomes: r.offered_outcomes ?? [],
    options: (r.options ?? []).map(jsonOption),
    grantScopeLabel: r.grant_scope_label ?? "",
    workerId: r.worker_id ?? "",
    questions: (r.questions ?? []).map((q) => ({
      questionId: q.question_id ?? "",
      prompt: q.prompt ?? "",
      header: q.header ?? "",
      options: (q.options ?? []).map(jsonOption),
      multiSelect: q.multi_select ?? false,
      allowText: q.allow_text ?? false,
      secret: q.secret ?? false,
    })),
  };
}
