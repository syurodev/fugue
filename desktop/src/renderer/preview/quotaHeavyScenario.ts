// The session slot for a multi-agent agy command (`?session-preview=agy-quota-heavy`, FUG-185): three user
// messages, of which only the first starts a command (`/swarm`); `/swarmish` and a mid-prompt `/teamwork`
// are plain text. `claude-quota-heavy` shows the same messages in a Claude session, which never gets the chip.

import { TranscriptKind as K, type TranscriptEntry } from "../../gen/fugue/transcript/v1/transcript_pb";
import { Vendor } from "../../gen/fugue/vendors/v1/vendors_pb";
import { entry, type PreviewScenario } from "./previewHost";
import { transcriptScenario } from "./scenarios";

const T0 = Date.parse("2026-12-12T09:00:00Z");

const TURNS: readonly (readonly [user: string, assistant: string])[] = [
  ["/swarm split the migration across two workers and run the tests", "Started two workers; both finished and the tests pass."],
  ["/swarmish is not a command", "Understood, that is plain text."],
  ["please do not run /teamwork here", "Noted, nothing was started."],
];

function build(): TranscriptEntry[] {
  return TURNS.flatMap(([user, assistant], i) => {
    const seq = BigInt(i * 2 + 1);
    const at = (n: number) => new Date(T0 + (i * 2 + n) * 1000).toISOString();
    return [
      entry({
        itemId: `qh${seq}`,
        turnId: `t${i + 1}`,
        kind: K.USER_MESSAGE,
        sequence: seq,
        revision: 1n,
        createdAt: at(0),
        updatedAt: at(0),
        view: { text: user },
      }),
      entry({
        itemId: `qh${seq + 1n}`,
        turnId: `t${i + 1}`,
        kind: K.ASSISTANT_MESSAGE,
        sequence: seq + 1n,
        revision: 1n,
        createdAt: at(1),
        updatedAt: at(1),
        view: { text: assistant },
      }),
    ];
  });
}

export function quotaHeavyScenario(vendor: "agy" | "claude"): PreviewScenario {
  const base = transcriptScenario(false);
  const agy = vendor === "agy";
  return {
    ...base,
    entries: build(),
    openItemIds: [],
    sessionState: "idle",
    sessions: [
      { ...base.sessions[0], state: "idle", vendor: agy ? Vendor.AGY : Vendor.CLAUDE, model: agy ? "Gemini 2.5 Pro" : base.sessions[0]?.model },
      ...base.sessions.slice(1),
    ] as never,
    pending: [],
  };
}
