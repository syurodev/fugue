// Two session scenes for the subagent and running-command rows. `?session-preview=subagents-<state>` (FUG-238) is a
// Claude session whose lead started subagents: `foreground` (one runs inside the turn), `background` (one runs
// after the turn ended), `parallel` (two run at once, each with its own tally) and `finished` (a finished, a failed
// and a stopped one). `?session-preview=running-command` (FUG-237) is a running, multi-line, backgroundable command.

import { TranscriptKind as K, type TranscriptEntry } from "../../gen/fugue/transcript/v1/transcript_pb";
import { entry, type PreviewScenario } from "./previewHost";
import { transcriptScenario } from "./scenarios";

export const SUBAGENT_STATES = ["foreground", "background", "parallel", "finished", "one", "three", "many", "long", "idle", "approval", "huge"] as const;
export type SubagentState = (typeof SUBAGENT_STATES)[number];

const T0 = Date.parse("2026-12-08T09:00:00Z");
const at = (seconds: number) => new Date(T0 + seconds * 1000).toISOString();

type Fields = Pick<Parameters<typeof entry>[0], "metadata" | "view">;

function builder() {
  const list: TranscriptEntry[] = [];
  let seq = 0;
  const add = (id: string, turnId: string, kind: K, fields: Fields = {}) => {
    seq += 1;
    list.push(entry({ itemId: id, turnId, kind, sequence: BigInt(seq), revision: 1n, createdAt: at(seq * 10), updatedAt: at(seq * 10 + 5), ...fields }));
  };
  return { list, add };
}

interface AgentInit {
  readonly id: string;
  readonly description: string;
  readonly status: string;
  readonly background: boolean;
  readonly steps: number;
  readonly millis: number;
  readonly tool?: string;
  readonly result?: string;
}

const agent = (a: AgentInit): Fields => ({
  metadata: {
    status: a.status,
    background: a.background,
    stepCount: BigInt(a.steps),
    durationMillis: BigInt(a.millis),
    tool: a.tool ?? "",
    taskId: a.status === "running" ? `task-${a.id}` : "",
  },
  view: { title: "general-purpose", input: a.description, text: a.result ?? "" },
});

const SCAN: AgentInit = {
  id: "scan",
  description: "Scan the adapter for callers of the old tool name",
  status: "running",
  background: true,
  steps: 12,
  millis: 182000,
  tool: "Bash",
};
const DOCS: AgentInit = {
  id: "docs",
  description: "Check the spec pages that mention subagents",
  status: "running",
  background: true,
  steps: 4,
  millis: 41000,
  tool: "Grep",
};
const LONG: AgentInit = {
  id: "long",
  description:
    "Find every caller of the old Task tool name in the Claude adapter and report which ones are production code and which are tests.\n\nSteps:\n1. Search the adapter package.\n2. Read each file that matches.\n3. Run go vet on the package.\n4. Check the tests that cover the normalizer.\n5. List the callers with file and line.\n6. Say which of them are safe to rename.\n7. Do not edit any file.\n8. Keep the report under twenty lines.\n9. Mention any build failure you met.\n10. Finish with a one line verdict.",
  status: "running",
  background: true,
  steps: 19,
  millis: 95000,
  tool: "Bash",
};
const INLINE: AgentInit = {
  id: "inline",
  description: "Review the guard change for gaps",
  status: "running",
  background: false,
  steps: 3,
  millis: 12000,
  tool: "Read",
};

/** The subagent scenes; the session is idle after the turn except in `foreground`. */
export function subagentScenario(state: SubagentState): PreviewScenario {
  const base = transcriptScenario(false);
  const { list, add } = builder();
  add("u1", "t1", K.USER_MESSAGE, { view: { text: "Audit the adapter for the old tool name and check the spec pages." } });
  add("r1", "t1", K.TOOL_CALL, {
    metadata: { tool: "Read", status: "succeeded", durationMillis: 40n },
    view: { input: '{"file_path":"internal/vendoradapter/claude/toolitems.go"}', text: "package claude" },
  });
  switch (state) {
    case "foreground":
      add(INLINE.id, "t1", K.SUBAGENT, agent(INLINE));
      break;
    case "background":
      add(SCAN.id, "t1", K.SUBAGENT, agent(SCAN));
      add("a1", "t1", K.ASSISTANT_MESSAGE, {
        metadata: { model: "claude-sonnet-4-6" },
        view: { text: "I started the audit in the background and will report when it ends." },
      });
      break;
    case "parallel":
      add(SCAN.id, "t1", K.SUBAGENT, agent(SCAN));
      add(DOCS.id, "t1", K.SUBAGENT, agent(DOCS));
      add("a1", "t1", K.ASSISTANT_MESSAGE, { metadata: { model: "claude-sonnet-4-6" }, view: { text: "Two agents are working in the background." } });
      break;
    case "one":
      add("one", "t1", K.SUBAGENT, agent({ ...SCAN, id: "one", status: "succeeded", steps: 5, millis: 40000, result: "Done" }));
      break;
    case "three": {
      // Oldest first; the sort puts the running one in front.
      add("t-a", "t1", K.SUBAGENT, agent({ ...DOCS, id: "t-a", status: "succeeded", steps: 6, millis: 52000, result: "Done" }));
      add("t-b", "t1", K.SUBAGENT, agent({ ...DOCS, id: "t-b", status: "succeeded", steps: 3, millis: 21000, result: "Done" }));
      add("t-c", "t1", K.SUBAGENT, agent(SCAN));
      break;
    }
    case "many": {
      const names = ["Explore the repo", "Review the guard", "Map the adapters", "Check the specs", "Lint the kit", "Trace the stream"];
      for (let i = 0; i < 11; i += 1) {
        add(
          `m-${i}`,
          "t1",
          K.SUBAGENT,
          agent({
            ...DOCS,
            id: `m-${i}`,
            description: `${names[i % names.length]} ${i + 1}`,
            status: "succeeded",
            steps: 2 + i,
            millis: 9000 + i * 3000,
            result: "Done",
          }),
        );
      }
      add(
        "m-fail",
        "t1",
        K.SUBAGENT,
        agent({ ...DOCS, id: "m-fail", description: "Build the package", status: "failed", steps: 2, millis: 8000, result: "The build failed." }),
      );
      break;
    }
    case "long":
    case "idle":
    case "approval": {
      // FUG-329: `idle` is `long` without the last running step, the moment the model writes its next command.
      // FUG-327: one running subagent with about twenty children, for the Events and Transcript views.
      // `idle` runs in the foreground, so its bar reads `Thinking…` (a background run reads `Waiting for the next step`).
      add(LONG.id, "t1", K.SUBAGENT, agent(state === "long" ? LONG : { ...LONG, background: false }));
      const child = { taskId: `task-${LONG.id}` };
      const model = "claude-sonnet-5-5";
      add("l-m1", "t1", K.ASSISTANT_MESSAGE, {
        metadata: { ...child, model },
        view: { text: "I will start with the places that name the old tool, then check the tests that cover them." },
      });
      const tools: ReadonlyArray<readonly [string, string, string, string, string]> = [
        ["Grep", "succeeded", '{"pattern":"toolTask","path":"internal/vendoradapter/claude"}', "3 matches found", "l-g1"],
        ["Read", "succeeded", '{"file_path":"internal/vendoradapter/claude/inbound.go"}', "package claude\n\nfunc inbound() {}", "l-r1"],
        ["Bash", "succeeded", '{"command":"git log --oneline -5"}', "5d47c922 avatar group\nfd865638 focus the open slot", "l-b1"],
        ["Grep", "succeeded", '{"pattern":"legacyTask"}', "1 match found", "l-g2"],
        ["Read", "succeeded", '{"file_path":"internal/vendoradapter/claude/normalize.go"}', "package claude\n\nfunc normalize() {}", "l-r2"],
      ];
      const addTools = (list: typeof tools) => {
        for (const [tool, status, input, text, id] of list) {
          add(id, "t1", K.TOOL_CALL, { metadata: { ...child, tool, status, durationMillis: 120n }, view: { input, text } });
        }
      };
      // The first group is clean; the second holds the failed call, so it opens by itself.
      addTools(tools.slice(0, 3));
      add("l-m1b", "t1", K.ASSISTANT_MESSAGE, { metadata: { ...child, model }, view: { text: "Nothing odd so far. Running the vet pass over the package." } });
      addTools([
        ["Bash", "failed", '{"command":"go vet ./internal/vendoradapter/..."}', "internal/vendoradapter/claude/normalize.go:41: undefined: legacyTask", "l-b2"],
        ...tools.slice(3),
      ]);
      add("l-m2", "t1", K.ASSISTANT_MESSAGE, {
        metadata: { ...child, model },
        view: { text: "The vet run failed on `legacyTask`, so I am reading the normalizer before changing anything." },
      });
      const longOutput = Array.from(
        { length: 60 },
        (_, i) => `internal/vendoradapter/claude/inbound_test.go:${100 + i}: case "Task": // legacy name ${i + 1}`,
      ).join("\n");
      add("l-b3", "t1", K.TOOL_CALL, {
        metadata: { ...child, tool: "Bash", status: "succeeded", durationMillis: 410n },
        view: { input: '{"command":"grep -rn \\"Task\\" internal/vendoradapter/claude"}', text: longOutput },
      });
      for (let i = 0; i < 9; i += 1) {
        add(`l-x${i}`, "t1", K.TOOL_CALL, {
          metadata: { ...child, tool: "Read", status: "succeeded", durationMillis: 80n },
          view: { input: `{"file_path":"internal/vendoradapter/claude/part${i}.go"}`, text: `package claude // part ${i}` },
        });
      }
      add("l-m3", "t1", K.ASSISTANT_MESSAGE, {
        metadata: { ...child, model },
        view: { text: "Two callers remain, both in the adapter tests. Checking the last file now." },
      });
      if (state === "long") {
        add("l-b4", "t1", K.TOOL_CALL, {
          metadata: { ...child, tool: "Bash", status: "running" },
          view: { input: '{"command":"go test ./internal/vendoradapter/claude/..."}', text: "" },
        });
      }
      if (state === "approval") {
        // FUG-329: the last step waits for the user, which is when the bar must not say the model is thinking.
        add("l-w1", "t1", K.TOOL_CALL, {
          metadata: { ...child, tool: "Bash", status: "waiting", requestKind: "approval" },
          view: { input: '{"command":"git push origin main"}', text: "" },
        });
      }
      break;
    }
    case "huge": {
      // FUG-327: five hundred children, mostly tool calls, for the cost of one streamed update.
      add(LONG.id, "t1", K.SUBAGENT, agent({ ...LONG, steps: 480 }));
      const child = { taskId: `task-${LONG.id}` };
      for (let i = 0; i < 500; i += 1) {
        if (i % 25 === 0) {
          add(`h-m${i}`, "t1", K.ASSISTANT_MESSAGE, {
            metadata: { ...child, model: "claude-sonnet-5-5" },
            view: { text: `Step ${i}: checking the next package.` },
          });
        } else {
          add(`h-t${i}`, "t1", K.TOOL_CALL, {
            metadata: { ...child, tool: "Read", status: i % 97 === 0 ? "failed" : "succeeded", durationMillis: 40n },
            view: { input: `{"file_path":"internal/pkg${i}/file.go"}`, text: `package pkg${i}` },
          });
        }
      }
      break;
    }
    case "finished":
      add(
        "done",
        "t1",
        K.SUBAGENT,
        agent({ ...SCAN, id: "done", status: "succeeded", steps: 7, millis: 93000, result: "Found two callers of the old name, both in the adapter tests." }),
      );
      add("done-think", "t1", K.REASONING, {
        metadata: { taskId: "done", reasoningState: "plain" },
        view: { text: "Searching claude adapter for legacy Task tool references." },
      });
      add("done-grep", "t1", K.TOOL_CALL, {
        metadata: { tool: "Grep", status: "succeeded", taskId: "done", durationMillis: 120n },
        view: { input: '{"pattern":"toolTask","path":"internal/vendoradapter/claude"}', text: "2 matches found" },
      });
      add("done-msg", "t1", K.ASSISTANT_MESSAGE, {
        metadata: { model: "claude-haiku-5-5", taskId: "done" },
        view: { text: "Checked `internal/vendoradapter/claude` — only `inbound_test.go` and `normalize_test.go` still reference `Task`." },
      });
      add("lost", "t1", K.SUBAGENT, agent({ ...DOCS, id: "lost", status: "failed", steps: 2, millis: 8000, result: "The spec repository could not be read." }));
      add(
        "halt",
        "t1",
        K.SUBAGENT,
        agent({ ...DOCS, id: "halt", status: "cancelled", steps: 1, millis: 3000, result: "Check the spec pages that mention subagents" }),
      );
      add("a1", "t1", K.ASSISTANT_MESSAGE, { metadata: { model: "claude-sonnet-4-6" }, view: { text: "One agent finished, one failed and one was stopped." } });
      break;
  }
  return {
    ...base,
    entries: list,
    openItemIds: [],
    pending: [],
    sessionState: state === "foreground" ? "running" : "ready",
    sessions: [{ ...base.sessions[0], state: state === "foreground" ? "running" : "ready" }, ...base.sessions.slice(1)] as never,
  };
}

const LONG_COMMAND =
  "git checkout ed945d9f^ -- \\\n  core/src/main/java/com/example/billing/invoice/InvoiceCalculator.java \\\n  core/src/main/java/com/example/billing/invoice/InvoiceRepository.java \\\n  core/src/test/java/com/example/billing/invoice/InvoiceCalculatorTest.java";

/** FUG-237: a running command spanning several lines, with Background and Stop on its own line. */
export function runningCommandScenario(): PreviewScenario {
  const base = transcriptScenario(false);
  const { list, add } = builder();
  add("u1", "t1", K.USER_MESSAGE, { view: { text: "Restore the billing files from before the refactor." } });
  add("c1", "t1", K.TOOL_CALL, {
    metadata: { tool: "Bash", status: "running", taskId: "task-c1" },
    view: { input: JSON.stringify({ command: LONG_COMMAND }), text: "" },
  });
  return { ...base, entries: list, openItemIds: [], pending: [] };
}
