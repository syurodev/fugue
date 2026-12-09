// Transcript items for tests and the golden preview: one of each row kind, built the way the data
// layer's mappers build them.

import type { TranscriptItemVM, TranscriptMetaVM, TranscriptViewVM } from "../../../data";

const META: TranscriptMetaVM = {
  origin: "",
  model: "",
  reasoningState: "",
  tool: "",
  status: "succeeded",
  exitCode: undefined,
  durationMillis: 0,
  workerId: "",
  changeKind: "",
  linesAdded: 0,
  linesRemoved: 0,
  requestKind: "",
  decision: "",
  decider: "",
  receipt: "",
  stepCount: 0,
  currentStep: 0,
  source: "",
  proposalId: "",
  agentCount: 0,
  taskId: "",
  agent: "",
  inputTokens: 0,
  outputTokens: 0,
  cacheTokens: 0,
  cost: 0,
  account: "",
  window: "",
  used: 0,
  resetAt: "",
  level: "",
  code: "",
  contentTruncated: false,
  rawTruncated: false,
  originalContentBytes: 0,
  originalRawBytes: 0,
  filesAdded: 0,
  filesModified: 0,
  filesDeleted: 0,
  filesRenamed: 0,
  overlapped: false,
  background: false,
};

const VIEW: TranscriptViewVM = { text: "", truncated: false, cutAt: 0, omittedBytes: 0, title: "", input: "", steps: [], files: [] };

export interface ItemInit {
  readonly id: string;
  readonly kind: string;
  readonly sequence: number;
  readonly turnId?: string;
  readonly meta?: Partial<TranscriptMetaVM>;
  readonly view?: Partial<TranscriptViewVM>;
  readonly createdAt?: string;
  readonly updatedAt?: string;
}

export function item(init: ItemInit): TranscriptItemVM {
  return {
    id: init.id,
    turnId: init.turnId ?? "t1",
    kind: init.kind,
    sequence: init.sequence,
    revision: 1,
    createdAt: init.createdAt ?? "",
    updatedAt: init.updatedAt ?? "",
    metadata: { ...META, ...init.meta },
    view: { ...VIEW, ...init.view },
    contentLocked: false,
    turnOrigin: "",
  };
}
