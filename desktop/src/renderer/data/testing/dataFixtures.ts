// Wire messages for the data layer's tests.

import { create, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { PendingRequestSchema } from "../../../gen/fugue/interaction/v1/interaction_pb";
import {
  TranscriptDeltaSchema,
  TranscriptDeltaSnapshotSchema,
  type TranscriptEntry,
  TranscriptEntrySchema,
  TranscriptItemEventSchema,
  TranscriptKind,
  TranscriptSnapshotSchema,
  TranscriptStateEventSchema,
} from "../../../gen/fugue/transcript/v1/transcript_pb";

export interface ItemSpec {
  readonly sequence: number;
  readonly revision?: number;
  readonly id?: string;
  readonly text?: string;
  readonly kind?: TranscriptKind;
}

const idOf = (spec: ItemSpec): string => spec.id ?? `item-${spec.sequence}`;
const viewOf = (spec: ItemSpec) => ({ text: spec.text ?? `text ${idOf(spec)} r${spec.revision ?? 1}` });

export function entry(spec: ItemSpec): TranscriptEntry {
  return create(TranscriptEntrySchema, {
    itemId: idOf(spec),
    turnId: "turn-1",
    kind: spec.kind ?? TranscriptKind.ASSISTANT_MESSAGE,
    sequence: BigInt(spec.sequence),
    revision: BigInt(spec.revision ?? 1),
    view: viewOf(spec),
  });
}

export function itemEvent(spec: ItemSpec): Uint8Array {
  return toBinary(
    TranscriptItemEventSchema,
    create(TranscriptItemEventSchema, {
      itemId: idOf(spec),
      turnId: "turn-1",
      kind: spec.kind ?? TranscriptKind.ASSISTANT_MESSAGE,
      sequence: BigInt(spec.sequence),
      revision: BigInt(spec.revision ?? 1),
      view: viewOf(spec),
    }),
  );
}

export function stateEvent(stopProof: string): Uint8Array {
  return toBinary(TranscriptStateEventSchema, create(TranscriptStateEventSchema, { turnId: "turn-1", state: "closed", stopProof }));
}

export function transcriptSnapshot(sequence: number, open: readonly ItemSpec[] = [], sessionState = "running"): Uint8Array {
  return toBinary(
    TranscriptSnapshotSchema,
    create(TranscriptSnapshotSchema, {
      sequence: BigInt(sequence),
      sessionState,
      items: open.map((spec) => ({
        itemId: idOf(spec),
        turnId: "turn-1",
        kind: spec.kind ?? TranscriptKind.ASSISTANT_MESSAGE,
        sequence: BigInt(spec.sequence),
        revision: BigInt(spec.revision ?? 1),
        view: viewOf(spec),
      })),
    }),
  );
}

export function deltaEvent(itemId: string, baseRevision: number, text: string, kind?: TranscriptKind): Uint8Array {
  return toBinary(TranscriptDeltaSchema, create(TranscriptDeltaSchema, { itemId, baseRevision: BigInt(baseRevision), kind, view: { text } }));
}

export function deltaSnapshot(deltas: readonly { itemId: string; baseRevision: number; text: string }[]): Uint8Array {
  return toBinary(
    TranscriptDeltaSnapshotSchema,
    create(TranscriptDeltaSnapshotSchema, { items: deltas.map((d) => ({ itemId: d.itemId, baseRevision: BigInt(d.baseRevision), view: { text: d.text } })) }),
  );
}

export function pending(requestId: string, extra: MessageInitShape<typeof PendingRequestSchema> = {}) {
  return create(PendingRequestSchema, {
    requestId,
    incarnation: "inc-A",
    sessionId: "s1",
    tool: "bash",
    kind: "confirm",
    summary: `run ${requestId}`,
    ...extra,
  });
}

/** The `interaction` topic's JSON form of a pending request. */
export function pendingJson(requestId: string, extra: Record<string, unknown> = {}): Uint8Array {
  return new TextEncoder().encode(JSON.stringify(pendingObject(requestId, extra)));
}

export function pendingObject(requestId: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { request_id: requestId, incarnation: "inc-A", session_id: "s1", tool: "bash", kind: "confirm", summary: `run ${requestId}`, ...extra };
}

export const jsonBytes = (value: unknown): Uint8Array => new TextEncoder().encode(JSON.stringify(value));
