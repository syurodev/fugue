// The session slot for a Claude turn with rate-limit frames in the middle (`?session-preview=quota-between`, FUG-224):
// Bash, two quota items, Bash, two quota items, three more tool calls, then the answer. Tool items carry no
// durationMillis, as Claude's do; the group reads its time from the item timestamps.

import { TranscriptKind as K, type TranscriptEntry } from "../../gen/fugue/transcript/v1/transcript_pb";
import { entry, type PreviewScenario } from "./previewHost";
import { transcriptScenario } from "./scenarios";

const T0 = Date.parse("2026-12-08T02:34:00Z");
const at = (seconds: number) => new Date(T0 + seconds * 1000).toISOString();

type Fields = Pick<Parameters<typeof entry>[0], "metadata" | "view">;

function build(): TranscriptEntry[] {
  const list: TranscriptEntry[] = [];
  let seq = 0;
  let clock = 0;
  const add = (kind: K, seconds: number, fields: Fields = {}) => {
    seq += 1;
    list.push(
      entry({ itemId: `q${seq}`, turnId: "t1", kind, sequence: BigInt(seq), revision: 1n, createdAt: at(clock), updatedAt: at(clock + seconds), ...fields }),
    );
    clock += seconds;
  };
  const tool = (name: string, input: unknown, seconds: number) =>
    add(K.TOOL_CALL, seconds, { metadata: { tool: name, status: "succeeded" }, view: { input: JSON.stringify(input), text: "ok" } });
  const quota = () => add(K.QUOTA, 0);

  add(K.USER_MESSAGE, 0, { view: { text: "Check why the build is slow." } });
  add(K.REASONING, 0, { metadata: { reasoningState: "plain" } });
  tool("Bash", { command: "go build ./..." }, 1);
  quota();
  quota();
  add(K.REASONING, 0, { metadata: { reasoningState: "plain" } });
  tool("Bash", { command: "go vet ./..." }, 2);
  quota();
  quota();
  tool("Read", { file_path: "internal/host/serve.go" }, 1);
  tool("Read", { file_path: "internal/host/run.go" }, 1);
  tool("Bash", { command: "task arch" }, 3);
  add(K.ASSISTANT_MESSAGE, 1, { metadata: { model: "claude-sonnet-4-6" }, view: { text: "The build is fine; the vet step is the slow one." } });
  return list;
}

export function quotaBetweenScenario(): PreviewScenario {
  const base = transcriptScenario(false);
  return {
    ...base,
    entries: build(),
    openItemIds: [],
    sessionState: "idle",
    sessions: [{ ...base.sessions[0], state: "idle" }, ...base.sessions.slice(1)] as never,
    pending: [],
  };
}
