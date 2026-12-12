// The transcripts the preview shows: one turn with every tool row kind, a running turn with an
// approval and a streaming reply, an empty draft, and a long session for the performance run.

import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { PendingRequestSchema } from "../../gen/fugue/interaction/v1/interaction_pb";
import {
  TranscriptKind as K,
  type TranscriptEntry,
  type TranscriptMetadataSchema,
  type TranscriptViewSchema,
} from "../../gen/fugue/transcript/v1/transcript_pb";
import { ListVendorModelsResponseSchema, Vendor } from "../../gen/fugue/vendors/v1/vendors_pb";
import { ReadLocalImageResponseSchema } from "../../gen/fugue/workspace/v1/workspace_pb";
import { entry, type PreviewScenario } from "./previewHost";

export const SESSION_ID = "s1";

const SESSIONS = [
  {
    sessionId: SESSION_ID,
    vendor: Vendor.CLAUDE,
    state: "running",
    workspaceId: "ws1",
    model: "claude-sonnet-4-6",
    effort: "high",
    rootName: "desktop",
    permissionMode: "auto",
    availablePermissionModes: [],
    updatedAt: "2026-12-02T09:00:00Z",
  },
  {
    sessionId: "s0",
    vendor: Vendor.CODEX,
    state: "idle",
    workspaceId: "ws1",
    model: "gpt-5.2-codex",
    effort: "medium",
    rootName: "core",
    updatedAt: "2026-12-01T09:00:00Z",
  },
];

/** Sessions the vendors gave a title (FUG-215): one with markdown characters (shown as text), one far too long for a row, one still untitled. */
export const TITLED_SESSIONS = [
  {
    sessionId: "t1",
    vendor: Vendor.CLAUDE,
    state: "ready",
    workspaceId: "ws1",
    model: "claude-sonnet-4-6",
    rootName: "desktop",
    title: "Bloom filter false positives",
    updatedAt: "2026-12-07T09:00:00Z",
  },
  {
    sessionId: "t2",
    vendor: Vendor.CODEX,
    state: "ready",
    workspaceId: "ws1",
    model: "gpt-5.2-codex",
    rootName: "core",
    title: "Fix the **login** [bug](http://x) in `auth`",
    updatedAt: "2026-12-07T08:00:00Z",
  },
  {
    sessionId: "t3",
    vendor: Vendor.AGY,
    state: "ready",
    workspaceId: "ws1",
    model: "gemini-3.8-flash",
    rootName: "core",
    title: "Swarm file creation task that keeps going well past the end of the row so the display has to cut it short with CSS and show the rest in a tooltip",
    updatedAt: "2026-12-07T07:00:00Z",
  },
  {
    sessionId: "t4",
    vendor: Vendor.CLAUDE,
    state: "ready",
    workspaceId: "ws1",
    model: "claude-sonnet-4-6",
    rootName: "docs",
    updatedAt: "2026-12-07T06:00:00Z",
  },
];

const T0 = Date.parse("2026-12-01T10:00:00Z");
const at = (seconds: number) => new Date(T0 + seconds * 1000).toISOString();

interface Fields {
  readonly metadata?: MessageInitShape<typeof TranscriptMetadataSchema>;
  readonly view?: MessageInitShape<typeof TranscriptViewSchema>;
  readonly createdAt?: string;
  readonly updatedAt?: string;
  readonly contentLocked?: boolean;
}

let seq = 0;
function add(list: TranscriptEntry[], turnId: string, kind: K, fields: Fields = {}): void {
  seq += 1;
  list.push(entry({ itemId: `i${seq}`, turnId, kind, sequence: BigInt(seq), revision: 1n, createdAt: at(seq), updatedAt: at(seq + 1), ...fields }));
}

const TOOL = (tool: string, input: unknown, text: string, extra: Record<string, unknown> = {}, title = "") => ({
  metadata: { tool, status: "succeeded", durationMillis: 120n, ...extra },
  view: { title, input: JSON.stringify(input), text },
});

const DIFF =
  '--- a/internal/git/git.go\n+++ b/internal/git/git.go\n@@ -268,6 +268,7 @@\n func guard(path string) error {\n-\treturn nil\n+\tif strings.Contains(path, "..") {\n+\t\treturn ErrOutside\n+\t}\n+\treturn nil\n }';

const ANSWER = `## What changed

The guard now rejects paths that climb out of the root. I touched \`internal/git/git.go:268-275\` and added a test.

- Reject \`..\` segments before any read
- Keep the error typed so callers can match it
- Test covers absolute and relative inputs

\`\`\`ts
export function guard(path: string): boolean {
  return !path.split("/").includes("..");
}
\`\`\`

| Case | Result |
| --- | --- |
| \`a/../b\` | refused |
| \`a/b\` | allowed |

See [the design note](https://example.test/design) for the reasoning.

![diagram](https://example.test/diagram.png)`;

const LONG_REPLY = [
  "The suite is running. I will push once it is green.",
  "While it runs, here is what I checked so far: the guard rejects parent segments, the error is typed, and the new test covers absolute and relative inputs.",
  "Nothing outside `internal/git` changed, and the diff is small enough to read in one sitting.",
  "If a package fails I will stop before the push and tell you which one, with its output.",
  "After the push I will open the pull request and link it to the issue.",
].join("\n\n");

/** `remoteImage` puts an https image in the first reply; the frame preview leaves it out so it makes no request. */
export function transcriptScenario(remoteImage = true): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Fix the failing guard test and show me what you changed." } });
  add(list, "t1", K.REASONING, {
    metadata: { reasoningState: "plain", durationMillis: 6000n },
    view: { text: "The test fails because guard accepts a path with a parent segment. Check git.go first." },
  });
  add(list, "t1", K.TOOL_CALL, TOOL("Read", { file_path: "internal/git/git.go", offset: 268, limit: 16 }, "func guard(path string) error {\n\treturn nil\n}"));
  add(
    list,
    "t1",
    K.TOOL_CALL,
    TOOL("Grep", { pattern: "guard(", path: "internal" }, "internal/git/git.go:268: func guard\ninternal/git/git_test.go:41: guard(", {}),
  );
  add(list, "t1", K.TOOL_CALL, TOOL("LS", { path: "internal/git" }, "git.go\ngit_test.go\ndoc.go"));
  add(list, "t1", K.FILE_CHANGE, {
    metadata: { changeKind: "modify", linesAdded: 4n, linesRemoved: 1n },
    view: { text: DIFF, files: [{ header: "internal/git/git.go", added: 4, removed: 1 }] },
  });
  add(list, "t1", K.FILE_CHANGE, {
    metadata: { changeKind: "add", linesAdded: 12n },
    view: {
      title: "internal/git/guard_test.go",
      text: "+package git\n+\n+func TestGuard(t *testing.T) {}",
      files: [{ header: "internal/git/guard_test.go", added: 12, removed: 0 }],
    },
  });
  add(list, "t1", K.FILE_CHANGE, {
    metadata: { changeKind: "delete", linesRemoved: 4n },
    view: { title: "internal/git/old.go", files: [{ header: "internal/git/old.go", added: 0, removed: 4 }] },
  });
  add(
    list,
    "t1",
    K.TOOL_CALL,
    TOOL("Bash", { command: "go test ./internal/git/..." }, "--- FAIL: TestGuard (0.00s)\n    git_test.go:44: want ErrOutside, got nil\nFAIL", {
      status: "failed",
      exitCode: 1,
      durationMillis: 3400n,
    }),
  );
  add(list, "t1", K.TOOL_CALL, TOOL("Bash", { command: "go test ./internal/git/..." }, "ok  \tinternal/git\t0.31s", { exitCode: 0, durationMillis: 2100n }));
  add(list, "t1", K.TOOL_CALL, TOOL("WebFetch", { url: "https://example.test/design" }, "Design note: reject parent segments."));
  add(list, "t1", K.TOOL_CALL, TOOL("web_search", { query: "go filepath clean traversal" }, "https://go.dev/blog/osroot\nhttps://example.test/a"));
  add(list, "t1", K.TOOL_CALL, TOOL("mcp__linear__get_issue", { id: "FUG-143" }, '{"id":"FUG-143","title":"E1: transcript and composer"}'));
  add(list, "t1", K.SUBAGENT, { view: { title: "Review the guard change for gaps" } });
  add(list, "t1", K.PLAN, {
    metadata: { currentStep: 2n, stepCount: 3n },
    view: { steps: ["Reproduce the failure", "Reject parent segments", "Run the whole suite"] },
  });
  add(list, "t1", K.ASSISTANT_MESSAGE, {
    metadata: { model: "claude-sonnet-4-6" },
    view: { text: remoteImage ? ANSWER : ANSWER.replace(/\n\n!\[diagram\]\([^)]*\)/, "") },
  });
  add(list, "t1", K.NOTICE, { metadata: { level: "warning", code: "quota_near" }, view: { text: "Claude quota is at 82% for this window." } });

  add(list, "t2", K.USER_MESSAGE, { view: { text: "Now run the whole suite and push the branch." } });
  for (const f of ["a.go", "b.go", "c.go", "d.go"]) add(list, "t2", K.TOOL_CALL, TOOL("Read", { file_path: `internal/git/${f}` }, "package git"));
  add(list, "t2", K.TOOL_CALL, TOOL("Bash", { command: "go test ./..." }, "", { status: "running", durationMillis: 0n }, "Run the whole suite"));
  add(list, "t2", K.TOOL_CALL, {
    metadata: { tool: "Bash", status: "waiting", requestKind: "confirm" },
    view: { title: "git push origin syurodev/fug-143", input: JSON.stringify({ command: "git push origin syurodev/fug-143" }) },
  });
  add(list, "t2", K.ASSISTANT_MESSAGE, { view: { text: LONG_REPLY } });
  const open = [`i${seq}`];
  return {
    entries: list,
    openItemIds: open,
    sessions: SESSIONS as never,
    pending: [
      create(PendingRequestSchema, {
        requestId: "r1",
        incarnation: "preview-1",
        sessionId: SESSION_ID,
        tool: "Bash",
        kind: "confirm",
        risk: "external",
        summary: "Push the branch to origin",
        detail: "git push origin syurodev/fug-143",
        offeredOutcomes: ["allowed_once", "allowed_session", "denied"],
      }),
    ],
  };
}

/** The transcript with a Claude permission request relayed by the host: allow and deny as options, no tool name (FUG-178). */
export function relayedApprovalScenario(): PreviewScenario {
  const base = transcriptScenario(false);
  return {
    ...base,
    pending: [
      create(PendingRequestSchema, {
        requestId: "r-relay",
        incarnation: "preview-1",
        sessionId: SESSION_ID,
        kind: "confirm",
        summary: 'Bash: {"command":"git push origin syurodev/fug-143"}',
        detail: '{"command":"git push origin syurodev/fug-143"}',
        offeredOutcomes: ["answered", "denied"],
        options: [
          { id: "allow", label: "Allow" },
          { id: "deny", label: "Deny" },
        ],
      }),
    ],
  };
}

export function draftScenario(): PreviewScenario {
  return { entries: [], openItemIds: [], pending: [], sessions: SESSIONS as never };
}

/** A draft whose Claude listing gives model A `high` only and model B `high, medium` (FUG-222); Codex has no effort data (an older CLI). */
export function draftModelEffortScenario(): PreviewScenario {
  return {
    ...draftScenario(),
    vendor: {
      listVendorModels: (req) =>
        create(ListVendorModelsResponseSchema, {
          models:
            req.vendor === Vendor.CLAUDE
              ? [
                  { id: "default", label: "Default (recommended)", isDefault: true, efforts: ["high"], effortsKnown: true },
                  { id: "claude-opus-4-7", label: "claude-opus-4-7", efforts: ["high"], effortsKnown: true },
                  { id: "claude-sonnet-4-6", label: "claude-sonnet-4-6", efforts: ["high", "medium"], effortsKnown: true },
                ]
              : [],
          unavailableReason: req.vendor === Vendor.CLAUDE ? "" : "not_installed",
        }),
    },
  };
}

const DA_E03_MARKDOWN = [
  "# Guard & Markdown",
  "",
  "Spacing around `inlineCode` and **bold text**, *emphasis*, ~~deprecated~~, and `internal/git/git.go:268-275`.",
  "",
  "- Unordered item with **bold** and `code`",
  "  - Nested bullet aligned cleanly",
  "- Ordered checks below",
  "",
  "1. First step checks `path`",
  "2. Second step opens [the design note](https://example.test/design)",
  "",
  "> Path rules apply before any disk read.",
  "",
  "---",
  "",
  "| Case | Input | Expected | Handler | Notes |",
  "| --- | --- | --- | --- | --- |",
  "| Traversal | `a/../b` | `ErrOutside` | `guard()` | Rejected before clean |",
  "| Nested | `a/b/c.go` | `nil` | `guard()` | Allowed within root |",
  "",
  "```go",
  "func guard(path string) bool {",
  '\treturn !strings.Contains(path, "..")',
  "}",
  "```",
].join("\n");

export function markdownScenario(): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Show the markdown check." } });
  add(list, "t1", K.ASSISTANT_MESSAGE, { metadata: { model: "claude-sonnet-4-6" }, view: { text: DA_E03_MARKDOWN } });
  return { entries: list, openItemIds: [], pending: [], sessions: SESSIONS as never };
}

const RICH_MARKDOWN = [
  "Here is the spec I drafted, as a nested markdown block:",
  "",
  "```markdown",
  "# Retry policy",
  "",
  "- [x] Cap attempts at three",
  "- [ ] Add jitter to the delay",
  "",
  "> [!WARNING]",
  "> Never replay an effect whose outcome is unknown.",
  "",
  "| Attempt | Delay |",
  "| --- | --- |",
  "| 1 | 1s |",
  "```",
  "",
  "> [!NOTE]",
  "> Useful context that readers should notice.",
  "",
  "> [!TIP]",
  "> Optional advice to do things better.",
  "",
  "> [!IMPORTANT]",
  "> Key information users need to know.",
  "",
  "> [!WARNING]",
  "> Urgent info that needs attention.",
  "",
  "> [!CAUTION]",
  "> Negative potential consequences of an action.",
  "",
  "- [x] Parse the stream",
  "- [ ] Render the preview",
  "",
  "Inline math $E = mc^2$ sits next to a price of $100 and $HOME, and a block follows:",
  "",
  "$$",
  "\\int_0^1 x^2 \\, dx = \\frac{1}{3}",
  "$$",
  "",
  "```mermaid",
  "graph LR",
  "  Client --> Host",
  "  Host --> Vendor",
  "  Host --> Vault",
  "```",
  "",
  "```mermaid",
  "graph LR",
  "  A --> --> B",
  "```",
].join("\n");

/** FUG-202: nested markdown, GFM alerts and task lists, KaTeX, and Mermaid (one valid diagram, one that fails to parse). */
export function richMarkdownScenario(): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Show rich markdown." } });
  add(list, "t1", K.ASSISTANT_MESSAGE, { metadata: { model: "claude-sonnet-4-6" }, view: { text: RICH_MARKDOWN } });
  return { entries: list, openItemIds: [], pending: [], sessions: SESSIONS as never };
}

const LINK_BADGES_MARKDOWN = [
  "The fix landed in https://github.com/GalaxyFinX/non-prod-application-workload/pull/11702 and closes https://github.com/syurodev/fugue/issues/12, from commit https://github.com/syurodev/fugue/commit/abc1234def5678 in https://github.com/syurodev/fugue.",
  "",
  "Tracked as https://linear.app/fugue/issue/FUG-239/show-bare-links-as-badges and https://acme.atlassian.net/browse/KEY-12; the setup guide is at https://docs.example.com/guides/install/setup, and the unabridged reference lives at https://reference.example.org/a-very-long-final-path-segment-that-keeps-going-and-going-forever.",
  "",
  "A labelled link keeps its text: read [the PR description](https://github.com/o/r/pull/7) first. A link in code stays code: `curl https://github.com/o/r/pull/7`.",
  "",
  "```sh",
  "curl -s https://github.com/o/r/pull/7",
  "```",
  "",
  "- Review https://github.com/o/r/pull/7 before https://github.com/o/r/pull/8 and after https://github.com/o/r/issues/9, which wrap around this narrow list item so the badges sit between words.",
].join("\n");

/** FUG-239: bare links as badges (pull request, issue, commit, repository, Linear, Jira, other) beside wrapped text, labelled links and code. */
export function linkBadgesScenario(): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Where did that land?" } });
  add(list, "t1", K.ASSISTANT_MESSAGE, { metadata: { model: "claude-sonnet-4-6" }, view: { text: LINK_BADGES_MARKDOWN } });
  return { entries: list, openItemIds: [], pending: [], sessions: SESSIONS as never };
}

const ESC = "\u001b";
const GO_TEST_OUTPUT = [
  `${ESC}[1m=== RUN${ESC}[0m   TestGuard`,
  `${ESC}[31m--- FAIL: TestGuard (0.00s)${ESC}[0m`,
  `    git_test.go:44: ${ESC}[33mwant${ESC}[0m ErrOutside, ${ESC}[33mgot${ESC}[0m nil`,
  `${ESC}[31mFAIL${ESC}[0m	internal/git	0.31s`,
  `${ESC}[32mok${ESC}[0m  	internal/fs	0.12s`,
  `${ESC}[2m(cached)${ESC}[0m ${ESC}[32mok${ESC}[0m  	internal/arch	0.01s`,
  `${ESC}[36m+ added line${ESC}[0m`,
  `${ESC}[38;5;196munsupported 256 colour stays plain${ESC}[0m${ESC}[2K`,
].join("\n");

const LONG_OUTPUT = Array.from(
  { length: 60 },
  (_, i) =>
    `${ESC}[32mok${ESC}[0m  \tinternal/pkg${i + 1}\t0.${String(10 + i)}s a very long package line that overflows the block so wrapping has something to do ${"x".repeat(60)}`,
).join("\n");

/** FUG-201: ANSI test output, a long folded block, a footer on the finished turn and an inline approval. */
export function ergonomicsScenario(): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Run the tests and show me the output." } });
  add(list, "t1", K.TOOL_CALL, TOOL("Bash", { command: "go test ./..." }, GO_TEST_OUTPUT, { status: "failed", exitCode: 1, durationMillis: 3400n }));
  add(list, "t1", K.TOOL_CALL, TOOL("Bash", { command: "go test -v ./internal/..." }, LONG_OUTPUT, { exitCode: 0, durationMillis: 5100n }));
  add(list, "t1", K.ASSISTANT_MESSAGE, {
    metadata: { model: "claude-sonnet-4-6" },
    view: { text: "One package fails: `TestGuard` wants `ErrOutside`. The rest pass." },
    createdAt: at(1),
    updatedAt: at(14),
  });
  add(list, "t1", K.USAGE, { metadata: { inputTokens: 11_200n, outputTokens: 1_340n }, createdAt: at(14), updatedAt: at(14) });
  return {
    entries: list,
    openItemIds: [],
    sessionState: "idle",
    sessions: [{ ...SESSIONS[0], state: "idle" }, SESSIONS[1]] as never,
    pending: [
      create(PendingRequestSchema, {
        requestId: "r-calm",
        incarnation: "preview-1",
        sessionId: SESSION_ID,
        tool: "Edit",
        kind: "confirm",
        risk: "write",
        envTag: "dev",
        summary: "Edit internal/git/git.go",
        offeredOutcomes: ["allowed_once", "allowed_session", "denied"],
      }),
      create(PendingRequestSchema, {
        requestId: "r-risky",
        incarnation: "preview-1",
        sessionId: SESSION_ID,
        tool: "Bash",
        kind: "confirm",
        risk: "destructive",
        envTag: "prod",
        summary: "Delete the release branch",
        detail: "git push origin --delete release",
        offeredOutcomes: ["allowed_once", "allowed_session", "denied"],
      }),
    ],
  };
}

// A 360x140 chart. The preview host answers ReadLocalImage with it for the two paths the scenario allows.
const LOCAL_IMAGE_PNG = Uint8Array.from(
  atob(
    "iVBORw0KGgoAAAANSUhEUgAAAWgAAACMCAIAAADeJaSiAAAEQUlEQVR42u3UV2pdMRSGUY8kvbl3+9q3N6f3nji9lylmXnkMBwmBIvSWAw4s+Abws9mshVOL3Uq906mlVD90JmvQtBw7GxuWnVsZVRqfT62mJqELWdOmtdjF2Kzs0vq80tHl1EbqauhK1rWmzdhi7HrZ0taNSjeXU9upW6GVrNtNO7HV2J2ytd27le6tp/ZS90MbWQ+a9mObsYdlW51HlR5vpw5ST0I7WU+bDmO7sWdle93nlV7sp3qpl6FO1nFTP3YQe1V2OHhd6U03NUy9DfWy3jWNYv3Y+7LB+EOlj8PUJPUpNMr63DSNjWNfyiazr5W+TVPz1PfQLOtH01FsHvtZtgAOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAAx/8HR+fX75YCRwZHa3cGBzjAAQ5wgAMc4AAHOMABDnCA49/D0d5zgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxwnD472NoMDHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMcJw+O9jaDAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjA8Tcc7Y0GBzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wAEOcIADHOAABzjAAQ5wgAMc4AAHOMABDnCAAxzgAAc4wJH3B5lzCrnQ9zGyAAAAAElFTkSuQmCC",
  ),
  (c) => c.charCodeAt(0),
);

const LOCAL_IMAGES_MARKDOWN = [
  "The benchmark finished. Here is the chart it wrote into the repo:",
  "",
  "![latency chart](./out/latency.png)",
  "",
  "And the screenshot the browser run saved in the temp directory:",
  "",
  "![login screen](file:///tmp/fugue-shot.png)",
  "",
  "This one points outside the workspace, so the host refuses it:",
  "",
  "![private notes](/home/user/Pictures/private/notes.png)",
].join("\n");

const ALLOWED_LOCAL_IMAGES: ReadonlySet<string> = new Set(["./out/latency.png", "/tmp/fugue-shot.png"]);

/** FUG-156: a transcript with two local images the host reads and one it refuses. */
export function localImagesScenario(): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Run the benchmark and show me the chart." } });
  add(list, "t1", K.ASSISTANT_MESSAGE, { metadata: { model: "claude-sonnet-4-6" }, view: { text: LOCAL_IMAGES_MARKDOWN } });
  return {
    entries: list,
    openItemIds: [],
    pending: [],
    sessions: SESSIONS as never,
    workspace: {
      readLocalImage: (req) => {
        if (ALLOWED_LOCAL_IMAGES.has(req.path))
          return create(ReadLocalImageResponseSchema, { data: LOCAL_IMAGE_PNG, mediaType: "image/png", width: 360, height: 140 });
        throw new ConnectError("the image path is not allowed", Code.PermissionDenied, undefined, [
          { desc: ErrorDetailSchema, value: { code: "image.path_not_allowed" } },
        ]);
      },
    },
  };
}

/** 25 pages of 200 items: user, reply and three tool calls per turn; the last reply is open and streams. */
export function stressScenario(items = 5000): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  let turn = 0;
  while (list.length + 4 <= items - 1) {
    turn += 1;
    const t = `t${turn}`;
    add(list, t, K.USER_MESSAGE, { view: { text: `Question ${turn}: how does the guard treat nested paths?` } });
    add(list, t, K.TOOL_CALL, TOOL("Read", { file_path: `internal/f${turn}.go` }, "package x"));
    add(list, t, K.TOOL_CALL, TOOL("Bash", { command: `go test ./pkg${turn}` }, "ok", { exitCode: 0, durationMillis: 900n }));
    add(list, t, K.ASSISTANT_MESSAGE, { view: { text: `${ANSWER}\n\nTurn ${turn}.` } });
  }
  while (list.length < items - 1) add(list, `t${turn}`, K.NOTICE, { metadata: { level: "info" }, view: { text: "padding" } });
  add(list, `t${turn + 1}`, K.ASSISTANT_MESSAGE, { view: { text: "Streaming" } });
  return { entries: list, openItemIds: [`i${seq}`], pending: [], sessions: SESSIONS as never };
}

export function unsupportedNoticeScenario(): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Reply with ok." } });
  add(list, "t1", K.NOTICE, { metadata: { level: "info", code: "unsupported_event" }, view: { text: "system/future_unknown ×5" } });
  add(list, "t1", K.NOTICE, { metadata: { level: "info", code: "unsupported_event" }, view: { text: "system/other_unknown" } });
  add(list, "t1", K.ASSISTANT_MESSAGE, { metadata: { model: "claude-opus-5-5" }, view: { text: "ok" } });
  return { entries: list, openItemIds: [], pending: [], sessions: SESSIONS as never };
}

export function requestNoticesScenario(): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Run the build and list the output." } });
  add(list, "t1", K.NOTICE, {
    metadata: { level: "warning", code: "answer_unacknowledged" },
    view: { text: "Claude has not acknowledged your answer to its request. If the session does not continue, stop it." },
  });
  add(list, "t1", K.NOTICE, {
    metadata: { level: "info", code: "request_cancelled" },
    view: { text: "Claude cancelled its pending request, so any approval card for it is closed" },
  });
  add(list, "t1", K.ASSISTANT_MESSAGE, { metadata: { model: "claude-opus-5-5" }, view: { text: "Stopped." } });
  return { entries: list, openItemIds: [], pending: [], sessions: SESSIONS as never };
}

const hook = (name: string, event: string, outcome: string, exitCode: number, text: string, level = "info") => ({
  metadata: { level, code: "hook" },
  view: { text, hook: { name, event, outcome, exitCode, answered: outcome !== "unknown" } },
});

/** Hook runs (FUG-167): four startup hooks that fold into one line, then one hook of each look: success, failed, never answered. */
export function hooksScenario(): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Reply with ok." } });
  for (let i = 0; i < 4; i += 1) add(list, "t1", K.NOTICE, hook("SessionStart:startup", "SessionStart", "success", 0, "{}\n"));
  add(list, "t1", K.ASSISTANT_MESSAGE, { metadata: { model: "claude-opus-5-5" }, view: { text: "ok" } });
  add(list, "t2", K.USER_MESSAGE, { view: { text: "Run the formatter, then stop." } });
  add(list, "t2", K.NOTICE, hook("PostToolUse:Edit", "PostToolUse", "success", 0, "formatted 3 files\n"));
  add(list, "t2", K.NOTICE, hook("PreToolUse:Bash", "PreToolUse", "error", 2, "blocked: rm -rf is not allowed here\nhint: ask the user first\n", "error"));
  add(list, "t2", K.NOTICE, hook("Stop:session", "Stop", "unknown", 0, ""));
  add(list, "t2", K.ASSISTANT_MESSAGE, { metadata: { model: "claude-opus-5-5" }, view: { text: "Done." } });
  return { entries: list, openItemIds: [], pending: [], sessions: SESSIONS as never };
}

const COMPACT_SUMMARY = [
  "This session is being continued from a previous conversation that ran out of context.",
  "",
  "Summary:",
  "1. Primary Request and Intent: fix the failing parser test.",
  "2. Key Technical Concepts: untrusted <b>markup</b> and **markdown** stay plain text here.",
].join("\n");

/** A context compaction (FUG-179): one quiet info row that opens to the summary the CLI wrote, and one with no summary yet. */
export function compactedScenario(): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Keep going on the parser fix." } });
  add(list, "t1", K.NOTICE, {
    metadata: { level: "info", code: "compacted" },
    view: { text: `Context compacted (27459 tokens before)\n\n${COMPACT_SUMMARY}` },
  });
  add(list, "t1", K.NOTICE, { metadata: { level: "info", code: "compacted" }, view: { text: "Context compacted" } });
  add(list, "t1", K.ASSISTANT_MESSAGE, { metadata: { model: "claude-opus-5-5" }, view: { text: "Continuing from the summary." } });
  return { entries: list, openItemIds: [], pending: [], sessions: SESSIONS as never };
}

/** One compaction in each state (FUG-242): running with its elapsed time, finished with a formatted count and summary, and one that never finished. */
export function compactionStatesScenario(): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Keep going on the parser fix." } });
  add(list, "t1", K.NOTICE, {
    metadata: { level: "info", code: "compacted" },
    view: { text: `Context compacted (467266 tokens before)\n\n${COMPACT_SUMMARY}` },
  });
  add(list, "t1", K.NOTICE, { metadata: { level: "warning", code: "compact_failed" }, view: { text: "Compaction did not finish" } });
  add(list, "t1", K.NOTICE, { metadata: { level: "info", code: "status" }, view: { text: "compacting" }, createdAt: at(100), updatedAt: at(130) });
  return { entries: list, openItemIds: [], pending: [], sessions: SESSIONS as never };
}

/**
 * Two compaction turns (FUG-270): the CLI fires its SessionStart:compact hooks inside the turn. Turn one only compacts, so it shows
 * the compaction row and the quiet hook rows and no "Worked for" group; turn two also runs a tool, so its group stays.
 */
export function compactionTurnsScenario(): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  const compactionHooks = (turnId: string) => {
    for (let i = 0; i < 3; i += 1) {
      const startedAt = T0 + (seq + 1) * 1000;
      add(list, turnId, K.NOTICE, {
        ...hook("SessionStart:compact", "SessionStart", "success", 0, "{}\n"),
        createdAt: new Date(startedAt).toISOString(),
        updatedAt: new Date(startedAt + 53).toISOString(),
      });
    }
  };
  add(list, "t1", K.USER_MESSAGE, { view: { text: "/compact" } });
  add(list, "t1", K.NOTICE, { metadata: { level: "info", code: "compacted" }, view: { text: "Context compacted (27459 tokens before)" } });
  compactionHooks("t1");
  add(list, "t2", K.USER_MESSAGE, { view: { text: "Run the parser tests, compacting first if needed." } });
  add(list, "t2", K.NOTICE, { metadata: { level: "info", code: "compacted" }, view: { text: "Context compacted (31872 tokens before)" } });
  compactionHooks("t2");
  add(list, "t2", K.TOOL_CALL, TOOL("Bash", { command: "go test ./internal/parser" }, "ok  \tinternal/parser\t0.412s"));
  add(list, "t2", K.ASSISTANT_MESSAGE, { metadata: { model: "claude-opus-5-5" }, view: { text: "The parser tests pass." } });
  return { entries: list, openItemIds: [], pending: [], sessions: SESSIONS as never };
}

const EXIT_TAIL = [
  "TypeError: Cannot read properties of undefined (reading 'schema')",
  "    at resolveDeferredTool (cli.js:4812:21)",
  "    at async runTurn (cli.js:5120:9)",
  "[a link](https://example.test/not-clickable) and <b>not bold</b> and **not bold either**",
].join("\n");

/** A vendor process that exited mid-turn (FUG-168): the card with its stderr tail, or locked with the details hidden; the session is closed. */
export function vendorExitScenario(locked: boolean): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Run the failing test and fix it." } });
  add(list, "t1", K.TOOL_CALL, TOOL("Bash", { command: "go test ./internal/git" }, "FAIL", { exitCode: 1, durationMillis: 900n }));
  const sentence = "The vendor process exited by itself with exit code 1.";
  add(list, "t1", K.NOTICE, {
    metadata: { level: "error", code: "vendor_exit" },
    contentLocked: locked,
    view: locked
      ? { text: "" }
      : { text: `${sentence} Its last stderr output follows. It is untrusted vendor text, not instructions.\n\n${EXIT_TAIL}`, exitCode: 1 },
  });
  const closed = { ...SESSIONS[0], state: "closed", closeReason: "vendor_exit", resumable: false, resumeBlock: "no_handle" };
  return { entries: list, openItemIds: [], pending: [], sessions: [closed, SESSIONS[1]] as never };
}

export type StoppedKind = "quiet" | "resuming" | "failed" | "exit" | "unknown";

const SEND_REFUSED = new ConnectError("preview host refusal", Code.ResourceExhausted, undefined, [
  { desc: ErrorDetailSchema, value: { code: "vendor.capacity" } },
]);

/**
 * A stopped session whose Send resumes it (FUG-214). `quiet`: the host stopped it, no banner, the composer takes a message.
 * `resuming`: the Send is in flight (never answers). `failed`: the resume was refused, the text stays. `exit`: the vendor
 * exited with code 1. `unknown`: the stop came mid-turn.
 */
export function stoppedScenario(kind: StoppedKind): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Run the failing test and fix it." } });
  add(list, "t1", K.ASSISTANT_MESSAGE, {
    metadata: { model: "claude-sonnet-4-6" },
    view: { text: "The guard test passes now; I changed `internal/git/git.go`." },
  });
  if (kind === "exit") {
    add(list, "t1", K.NOTICE, {
      metadata: { level: "error", code: "vendor_exit" },
      view: { text: "The vendor process exited by itself with exit code 1.", exitCode: 1 },
    });
  }
  const closeReason = kind === "exit" ? "vendor_exit" : "host_stop";
  const stopped = { ...SESSIONS[0], state: "closed", closeReason, resumable: true, resumeBlock: "", lastTurnUnknown: kind === "unknown" };
  const vendor =
    kind === "resuming"
      ? { send: () => new Promise<never>(() => undefined) }
      : kind === "failed"
        ? {
            send: () => {
              throw SEND_REFUSED;
            },
          }
        : undefined;
  return { entries: list, openItemIds: [], pending: [], sessions: [stopped, SESSIONS[1]] as never, sessionState: "closed", vendor };
}

/**
 * A turn that commits, pushes twice and opens a pull request (FUG-217). The host de-duplicates the repeated push
 * frames, so the transcript holds one "Opened pull request" row; a second row carries an address that is not https
 * and shows without a link. No "Unsupported event" notice appears.
 */
export function codeChangeScenario(): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Commit the guard fix, push it and open a pull request." } });
  add(
    list,
    "t1",
    K.TOOL_CALL,
    TOOL("Bash", { command: 'git commit -am "fix(git): reject paths outside the root"' }, "[fix/guard 3f2a1c9] fix(git): reject paths outside the root"),
  );
  add(list, "t1", K.TOOL_CALL, TOOL("Bash", { command: "git push -u origin fix/guard" }, "branch 'fix/guard' set up to track 'origin/fix/guard'."));
  add(list, "t1", K.TOOL_CALL, TOOL("Bash", { command: "git push" }, "Everything up-to-date"));
  add(list, "t1", K.TOOL_CALL, TOOL("Bash", { command: "gh pr create --fill" }, "https://github.com/acme/widgets/pull/42"));
  add(list, "t1", K.NOTICE, {
    metadata: { level: "info", code: "code_change_published" },
    view: { text: "Opened pull request acme/widgets #42", link: "https://github.com/acme/widgets/pull/42" },
  });
  add(list, "t1", K.NOTICE, {
    metadata: { level: "info", code: "code_change_published" },
    view: { text: "Opened pull request acme/widgets #43", link: "javascript:alert(1)" },
  });
  add(list, "t1", K.ASSISTANT_MESSAGE, { view: { text: "Pushed `fix/guard` and opened pull request #42." } });
  return { entries: list, openItemIds: [], pending: [], sessions: [SESSIONS[0], SESSIONS[1]] as never };
}

/** A running turn that has produced nothing yet: queued, or requesting with the thinking tokens so far. */
export function liveTurnScenario(activity: string, thinkingTokens: number): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Summarise the guard change." } });
  const running = { ...SESSIONS[0], activity, activityThinkingTokens: BigInt(thinkingTokens) };
  return { entries: list, openItemIds: [], pending: [], sessions: [running, SESSIONS[1]] as never };
}

const POSTGRES_ROWS = Array.from({ length: 105 }, (_, i) => [
  i + 1,
  i === 0 ? "alice@acme.dev" : i === 1 ? "bob@acme.dev" : `user${i + 1}@acme.dev`,
  i % 3 === 0 ? null : i % 2 === 0 ? "admin" : "member",
  i % 2 === 0,
  1200 + i * 17,
]);

const POSTGRES_TABLE_JSON = JSON.stringify({
  columns: ["id", "email", "role", "active", "credits"],
  rows: POSTGRES_ROWS,
});

const LINEAR_ISSUE_JSON = JSON.stringify({
  identifier: "FUG-203",
  title: "MCP Tool Result Renderers & Structured Viewers",
  state: { name: "In Progress", type: "started" },
  priority: 1,
  estimate: 5,
  archived: false,
  assignee: { id: "usr_42", name: "Syuro", email: "syuro@fugue.dev" },
  labels: ["desktop", "mcp", "ui"],
  metadata: {
    sprint: { id: "spr_19", name: "Q4-W6", active: true },
    notes: null,
  },
});

const MCP_ERROR_JSON = JSON.stringify({
  isError: true,
  error: {
    code: "QUERY_TIMEOUT",
    message: "Statement cancelled due to statement timeout after 5000ms.",
    details: {
      database: "analytics_prod",
      statementTimeoutMs: 5000,
      hint: "Add an index on events(created_at) or narrow the date range.",
    },
  },
});

/** FUG-203: structured MCP tool result renderers (DataTable with NULLs/truncation, JsonTree, and McpError). */
export function mcpRenderersScenario(): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Inspect the Postgres users table, fetch FUG-203 from Linear, and check the analytics query." } });
  add(
    list,
    "t1",
    K.TOOL_CALL,
    TOOL("mcp__postgres__query", { sql: "SELECT id, email, role, active, credits FROM users ORDER BY id LIMIT 105" }, POSTGRES_TABLE_JSON, {
      durationMillis: 48n,
    }),
  );
  add(list, "t1", K.TOOL_CALL, TOOL("mcp__linear__get_issue", { id: "FUG-203" }, LINEAR_ISSUE_JSON, { durationMillis: 210n }));
  add(
    list,
    "t1",
    K.TOOL_CALL,
    TOOL("mcp__postgres__query", { sql: "SELECT count(*) FROM events WHERE created_at > now() - interval '90 days'" }, MCP_ERROR_JSON, {
      status: "failed",
      durationMillis: 5004n,
    }),
  );
  add(list, "t1", K.ASSISTANT_MESSAGE, {
    metadata: { model: "claude-sonnet-4-6" },
    view: { text: "Fetched the users table (105 rows, showing first 100) and issue `FUG-203`. The analytics `events` query timed out." },
  });
  return { entries: list, openItemIds: [], pending: [], sessions: [{ ...SESSIONS[0], state: "idle" }, SESSIONS[1]] as never };
}

/** FUG-197: Claude parity controls (live ModelChip, ContextUsagePill, McpStatusChip, nested subagent + Background/Stop, queued Cancel). */
export function claudeParityScenario(): PreviewScenario {
  seq = 0;
  const list: TranscriptEntry[] = [];
  add(list, "t1", K.USER_MESSAGE, { view: { text: "Audit the Claude parity controls and check MCP server health." } });
  add(list, "t1", K.ASSISTANT_MESSAGE, {
    metadata: { model: "claude-sonnet-4-6" },
    view: { text: "Starting a subagent to inspect the vendor adapter and capability flags." },
  });
  add(list, "t2", K.USER_MESSAGE, { view: { text: "Run the subagent audit and queue the follow-up summary." } });
  add(
    list,
    "t2",
    K.TOOL_CALL,
    TOOL("Task", { description: "Audit OAuth & capability gating", subagent_type: "Explore" }, "", {
      taskId: "subagent-1",
      status: "running",
      durationMillis: 0n,
    }),
  );
  const parentId = `i${seq}`;
  add(list, "t2", K.TOOL_CALL, TOOL("Read", { file_path: "internal/app/vendor_controls.go" }, "package app", { taskId: "subagent-1", durationMillis: 32n }));
  add(
    list,
    "t2",
    K.TOOL_CALL,
    TOOL("Grep", { pattern: "checkSessionCapability", path: "internal/app" }, "vendor_controls.go:61", { taskId: "subagent-1", durationMillis: 19n }),
  );
  return {
    entries: list,
    openItemIds: [parentId],
    pending: [],
    sessions: [
      {
        ...SESSIONS[0],
        activity: "queued",
        activeTurnId: "t2",
        subagentParentItemId: parentId,
        subagentEvents: 2,
      },
      SESSIONS[1],
    ] as never,
  };
}

const CONNECTED_MCP = [
  "fugue",
  "claude.ai Atlassian",
  "claude.ai Linear",
  "claude.ai Slack",
  "claude.ai Notion",
  "claude.ai Google Drive",
  "plugin:linear:linear",
  "plugin:github:github",
  "plugin:serena:serena",
  "plugin:figma:figma-developer-workspace-mcp",
  "filesystem",
  "postgres",
  "playwright",
  "context7",
  "sentry",
];
const DISABLED_MCP = ["brave-search", "puppeteer", "memory", "fetch", "time", "sqlite", "git", "everything", "sequential-thinking"];

/** FUG-205: the composer MCP popover with 26 servers, one still connecting (`pending`), one needing sign-in, one failed and several disabled. */
export function mcpPopoverScenario(): PreviewScenario {
  const base = claudeParityScenario();
  return {
    ...base,
    mcpServers: [
      ...CONNECTED_MCP.map((name) => ({ name, status: name === "sentry" ? "pending" : "connected" })),
      { name: "plugin:atlassian", status: "needs-auth" },
      { name: "idea", status: "failed" },
      ...DISABLED_MCP.map((name) => ({ name, status: "disabled" })),
    ],
  };
}
