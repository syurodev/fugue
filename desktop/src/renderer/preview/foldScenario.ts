// The session slot for a turn whose Claude thoughts are empty (`?session-preview=fold`, FUG-206): thoughts between
// Bash calls, a short message in the middle of the turn, and a final answer. `fold-running` stops mid-turn with a
// command still running, so the running header and the running trace title shimmer.

import { TranscriptKind as K, type TranscriptEntry } from "../../gen/fugue/transcript/v1/transcript_pb";
import { entry, type PreviewScenario } from "./previewHost";
import { transcriptScenario } from "./scenarios";

const T0 = Date.parse("2026-12-01T10:00:00Z");
const at = (seconds: number) => new Date(T0 + seconds * 1000).toISOString();

type Fields = Pick<Parameters<typeof entry>[0], "metadata" | "view">;

function build(running: boolean): TranscriptEntry[] {
  const list: TranscriptEntry[] = [];
  let seq = 0;
  let clock = 0;
  const add = (kind: K, seconds: number, fields: Fields = {}) => {
    seq += 1;
    list.push(
      entry({ itemId: `f${seq}`, turnId: "t1", kind, sequence: BigInt(seq), revision: 1n, createdAt: at(clock), updatedAt: at(clock + seconds), ...fields }),
    );
    clock += seconds;
  };
  const bash = (command: string, seconds: number, status = "succeeded") =>
    add(K.TOOL_CALL, seconds, {
      metadata: { tool: "Bash", status, durationMillis: BigInt(seconds * 1000) },
      view: { input: JSON.stringify({ command }), text: "ok" },
    });
  // Claude's thinking block: a signature and no text.
  const blank = () => add(K.REASONING, 0, { metadata: { reasoningState: "plain" } });

  add(K.USER_MESSAGE, 0, { view: { text: "Tidy the migration and run the checks." } });
  if (running) {
    blank();
    bash("git status --short", 2);
    blank();
    bash("go build ./...", 6);
    blank();
    bash("go test ./internal/migrate/...", 0, "running");
    return list;
  }
  blank();
  bash("git status --short", 2);
  blank();
  bash("git diff --stat", 3);
  add(K.REASONING, 4, {
    metadata: { reasoningState: "plain", durationMillis: 4000n },
    view: { text: "The diff touches two packages; build both before testing." },
  });
  bash("go build ./...", 6);
  blank();
  bash("go vet ./...", 4);
  blank();
  bash("task arch", 3);
  add(K.ASSISTANT_MESSAGE, 1, { metadata: { model: "claude-sonnet-4-6" }, view: { text: "The build and vet are clean. Running the tests next." } });
  bash("go test ./internal/migrate/...", 5);
  bash("go test ./internal/store/...", 4);
  blank();
  bash("go test ./internal/host/...", 3);
  bash("task check", 3);
  blank();
  add(K.ASSISTANT_MESSAGE, 1, { metadata: { model: "claude-sonnet-4-6" }, view: { text: "All checks pass; the migration is tidy." } });
  return list;
}

export function foldScenario(running: boolean): PreviewScenario {
  const base = transcriptScenario(false);
  return {
    ...base,
    entries: build(running),
    openItemIds: [],
    sessionState: running ? "running" : "idle",
    sessions: [{ ...base.sessions[0], state: running ? "running" : "idle" }, ...base.sessions.slice(1)] as never,
    pending: [],
  };
}
