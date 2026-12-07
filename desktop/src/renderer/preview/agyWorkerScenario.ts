// The session slot for an agy swarm (`?session-preview=agy-worker`, FUG-184): a coordinator tool
// row without a label, two tool rows from a worker, and a relayed approval from that worker.

import { create } from "@bufbuild/protobuf";
import { PendingRequestSchema } from "../../gen/fugue/interaction/v1/interaction_pb";
import { TranscriptKind as K, type TranscriptEntry } from "../../gen/fugue/transcript/v1/transcript_pb";
import { Vendor } from "../../gen/fugue/vendors/v1/vendors_pb";
import { entry, type PreviewScenario } from "./previewHost";
import { SESSION_ID, transcriptScenario } from "./scenarios";

export const AGY_WORKER_ID = "3f2a9c1e-7b64-4d08-9e15-a0c2b7d4e6f1";

const T0 = Date.parse("2026-12-01T10:00:00Z");

function tool(seq: number, name: string, input: unknown, text: string, workerId = ""): TranscriptEntry {
  return entry({
    itemId: `w${seq}`,
    turnId: "t1",
    kind: K.TOOL_CALL,
    sequence: BigInt(seq),
    revision: 1n,
    createdAt: new Date(T0 + seq * 1000).toISOString(),
    updatedAt: new Date(T0 + seq * 1000 + 500).toISOString(),
    metadata: { tool: name, status: "succeeded", durationMillis: 120n, workerId },
    view: { input: JSON.stringify(input), text },
  });
}

export function agyWorkerScenario(): PreviewScenario {
  const base = transcriptScenario(false);
  const entries = [
    entry({
      itemId: "w1",
      turnId: "t1",
      kind: K.USER_MESSAGE,
      sequence: 1n,
      revision: 1n,
      createdAt: new Date(T0 + 1000).toISOString(),
      updatedAt: new Date(T0 + 1500).toISOString(),
      view: { text: "Split the migration across workers and run the tests." },
    }),
    tool(2, "run_command", { command: "git status --short" }, "M internal/app/a.go"),
    tool(3, "run_command", { command: "go test ./internal/app/..." }, "ok  \tinternal/app\t0.4s", AGY_WORKER_ID),
    tool(4, "view_file", { file_path: "internal/app/a.go" }, "package app", AGY_WORKER_ID),
  ];
  return {
    ...base,
    entries,
    openItemIds: [],
    // An Antigravity session, as the inbox preview names it, so the composer reads as agy.
    sessions: [{ ...base.sessions[0], vendor: Vendor.AGY, model: "Gemini 2.5 Pro" }, ...base.sessions.slice(1)] as never,
    pending: [
      create(PendingRequestSchema, {
        requestId: "r-agy-worker",
        incarnation: "preview-1",
        sessionId: SESSION_ID,
        kind: "confirm",
        summary: "run_command: git push origin main",
        detail: '{"command":"git push origin main"}',
        workerId: AGY_WORKER_ID,
        offeredOutcomes: ["answered", "denied"],
        options: [
          { id: "allow", label: "Allow" },
          { id: "deny", label: "Deny" },
        ],
      }),
    ],
  };
}
