import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { parseUnifiedDiff } from "../../../../kit";
import { item } from "./fixtures";
import { classifyTool, inspectRow, resultText, summaryLabel } from "./rowSpec";
import { NoticeRow } from "./rows/OtherRows";
import { sameRow } from "./TranscriptRowView";
import { buildRows, currentStep, groupEntries, groupRunning, lastTurnAnchorKey, workedLabel } from "./turnModel";

const tool = (n: number, tool: string, input = "{}", extra: Parameters<typeof item>[0]["meta"] = {}) =>
  item({ id: `tc${n}`, kind: "tool_call", sequence: n, meta: { tool, ...extra }, view: { input, text: "out" } });

describe("rows of a transcript", () => {
  it("keeps messages alone and folds the work of one turn into one group, split by a message and by a new turn", () => {
    const rows = buildRows([
      item({ id: "u", kind: "user_message", sequence: 1 }),
      tool(2, "Read"),
      tool(3, "Bash"),
      item({ id: "a", kind: "assistant_message", sequence: 4 }),
      tool(5, "Read"),
      item({ id: "x", kind: "tool_call", sequence: 6, turnId: "t2", meta: { tool: "Read" } }),
    ]);
    expect(rows.map((r) => r.type)).toEqual(["user", "work", "assistant", "work", "work"]);
    expect(rows[1]).toMatchObject({ type: "work", items: [{ id: "tc2" }, { id: "tc3" }] });
  });

  it("drops usage and quota items from the transcript", () => {
    expect(buildRows([item({ id: "q", kind: "quota", sequence: 1 }), item({ id: "u", kind: "usage", sequence: 2 })])).toEqual([]);
  });

  it("drops a turn diff with no changed files and keeps one with edits as a quiet row (FUG-196)", () => {
    const empty = item({ id: "td0", kind: "turn_diff", sequence: 1, meta: { status: "complete" } });
    const edited = item({
      id: "td1",
      kind: "turn_diff",
      sequence: 2,
      meta: { filesModified: 2, linesAdded: 5, status: "complete" },
      view: { files: [{ header: "modified a.ts", added: 3, removed: 2 }] },
    });
    expect(buildRows([empty])).toEqual([]);
    expect(buildRows([edited])).toMatchObject([{ type: "other", key: "td1", item: { id: "td1" } }]);
  });

  it("folds only runs of four or more of one kind and never folds a row that waits for the user", () => {
    const three = groupEntries([tool(1, "Read"), tool(2, "Read"), tool(3, "Read")]);
    expect(three.map((e) => e.type)).toEqual(["item", "item", "item"]);
    const four = groupEntries([tool(1, "Read"), tool(2, "Read"), tool(3, "Read"), tool(4, "Read"), tool(5, "Bash")]);
    expect(four.map((e) => e.type)).toEqual(["summary", "item"]);
    expect(four[0]).toMatchObject({ label: "Read 4 files" });
    const waiting = [1, 2, 3, 4].map((n) => tool(n, "Bash", "{}", { requestKind: "confirm" }));
    expect(groupEntries(waiting).every((e) => e.type === "item")).toBe(true);
  });

  it("reads the header: current step while running, Worked for … when done", () => {
    const done = [
      item({ id: "a", kind: "tool_call", sequence: 1, createdAt: "2026-12-01T10:00:00Z", updatedAt: "2026-12-01T10:00:05Z", meta: { tool: "Read" } }),
      item({ id: "b", kind: "tool_call", sequence: 2, createdAt: "2026-12-01T10:00:05Z", updatedAt: "2026-12-01T10:00:19Z", meta: { tool: "Bash" } }),
    ];
    expect(groupRunning(done)).toBe(false);
    expect(workedLabel(done)).toBe("Worked for 19s");
    const live = [tool(1, "Read", '{"file_path":"a.go"}'), tool(2, "Bash", '{"command":"go test ./..."}', { status: "running" })];
    expect(groupRunning(live)).toBe(true);
    expect(currentStep(live)).toBe("Running go test ./...");
  });

  it("finds the last turn's user message to start a reopened session there", () => {
    expect(
      lastTurnAnchorKey([
        item({ id: "u1", kind: "user_message", sequence: 1 }),
        item({ id: "a", kind: "assistant_message", sequence: 2 }),
        item({ id: "u2", kind: "user_message", sequence: 3 }),
      ]),
    ).toBe("u2");
    expect(lastTurnAnchorKey([])).toBeUndefined();
  });
});

describe("tool row table (v0.10)", () => {
  it("classifies by tool name and reads the object from the vendor's input", () => {
    expect(inspectRow(tool(1, "Read", '{"file_path":"internal/git/git.go","offset":270,"limit":16}'))).toMatchObject({
      verb: "read",
      path: "internal/git/git.go",
      lines: "270-285",
    });
    expect(inspectRow(tool(1, "Grep", '{"pattern":"TODO","path":"src"}'))).toMatchObject({ verb: "searched", query: "TODO" });
    expect(inspectRow(tool(1, "Bash", '{"command":"ls -la\\nwc"}'))).toMatchObject({ verb: "ran", query: "ls -la" });
    expect(inspectRow(tool(1, "WebFetch", '{"url":"https://x.test"}'))).toMatchObject({ verb: "fetched", url: "https://x.test" });
    expect(inspectRow(tool(1, "mcp__thing__go"))).toMatchObject({ verb: "called", toolName: "mcp__thing__go" });
  });

  it("shows every mcp__ tool as Called, whatever words its name holds", () => {
    for (const name of ["mcp__fugue__fugue_memory_write", "mcp__fs__read_file", "mcp__x__bash", "mcp__jira__task_list"]) {
      expect(inspectRow(tool(1, name, '{"file_path":"a.ts"}'))).toMatchObject({ verb: "called", label: "Called", toolName: name, path: "" });
    }
  });

  it("matches tool words, not substrings", () => {
    for (const name of ["tools", "category", "taskboard", "workflow", "unknown_tool", "wrapper"]) {
      expect(classifyTool(name), name).toBe("called");
    }
    expect(classifyTool("list_tasks")).toBe("called");
    expect(classifyTool("ls")).toBe("listed");
    expect(classifyTool("cat")).toBe("read");
    expect(classifyTool("Task")).toBe("subagent");
  });

  it("keeps the vendor tool names of Claude, Codex and agy", () => {
    const table: Record<string, string> = {
      Read: "read",
      Write: "created",
      Edit: "edited",
      MultiEdit: "edited",
      NotebookEdit: "edited",
      Bash: "ran",
      Glob: "listed",
      Grep: "searched",
      WebFetch: "fetched",
      WebSearch: "web",
      Task: "subagent",
      TodoWrite: "plan",
      ExitPlanMode: "plan",
      "codex.exec": "ran",
      apply_patch: "edited",
      view_file: "read",
      list_dir: "listed",
      find_by_name: "listed",
      grep_search: "searched",
      run_command: "ran",
      create_file: "created",
      search_web: "web",
    };
    for (const [name, verb] of Object.entries(table)) expect(classifyTool(name), name).toBe(verb);
  });

  it("reads a file change by its kind with +n −m", () => {
    const edit = item({
      id: "f",
      kind: "file_change",
      sequence: 1,
      meta: { changeKind: "modify", linesAdded: 2, linesRemoved: 1 },
      view: { files: [{ header: "a.ts", added: 2, removed: 1 }] },
    });
    expect(inspectRow(edit)).toMatchObject({ verb: "edited", path: "a.ts", added: 2, removed: 1 });
    expect(inspectRow(item({ id: "c", kind: "file_change", sequence: 1, meta: { changeKind: "add", linesAdded: 4 }, view: { title: "n.ts" } }))).toMatchObject({
      verb: "created",
      added: 4,
    });
    expect(
      inspectRow(item({ id: "d", kind: "file_change", sequence: 1, meta: { changeKind: "delete", linesRemoved: 9 }, view: { title: "o.ts" } })),
    ).toMatchObject({ verb: "deleted", removed: 9 });
  });

  it("marks an approval or question that waits as a warning row with its action, and a decided one as quiet", () => {
    expect(inspectRow(item({ id: "w", kind: "tool_call", sequence: 1, meta: { requestKind: "confirm" } }))).toMatchObject({
      verb: "approval",
      warning: true,
      action: "Open inbox",
    });
    expect(inspectRow(item({ id: "q", kind: "tool_call", sequence: 1, meta: { requestKind: "question" } }))).toMatchObject({
      verb: "question",
      action: "Answer",
    });
    expect(inspectRow(item({ id: "d", kind: "approval", sequence: 1, meta: { requestKind: "confirm", decision: "allowed_once" } }))).toMatchObject({
      warning: false,
      action: "",
      label: "Approval (allowed_once)",
    });
  });

  it("shows running…, an exit code only when it is not zero, and no colour for a finished row", () => {
    expect(resultText(tool(1, "Bash", "{}", { status: "running" }))).toEqual({ text: "running…", danger: false });
    expect(resultText(tool(1, "Bash", "{}", { status: "failed", exitCode: 1 }))).toEqual({ text: "exit 1", danger: true });
    expect(resultText(tool(1, "Bash", "{}", { exitCode: 0, durationMillis: 42 }))).toEqual({ text: "42ms", danger: false });
  });

  it("words summaries", () => {
    expect(summaryLabel("edited", 5)).toBe("Edited 5 files");
    expect(summaryLabel("ran", 4)).toBe("Ran 4 commands");
  });
});

describe("unified diff", () => {
  it("numbers lines from the hunk header and drops file headers", () => {
    const lines = parseUnifiedDiff("--- a/x\n+++ b/x\n@@ -3,2 +3,3 @@\n keep\n-old\n+new\n+more");
    expect(lines.map((l) => [l.type, l.oldLine, l.newLine])).toEqual([
      ["hunk", undefined, undefined],
      ["context", 3, 3],
      ["remove", 4, undefined],
      ["add", undefined, 4],
      ["add", undefined, 5],
    ]);
  });
});

describe("NoticeRow", () => {
  it("renders unsupported_event type and repeat count clearly using kit tokens", () => {
    const repeated = item({
      id: "n1",
      kind: "notice",
      sequence: 1,
      meta: { level: "info", code: "unsupported_event" },
      view: { text: "system/future_unknown ×5" },
    });
    const html = renderToStaticMarkup(createElement(NoticeRow, { item: repeated }));
    expect(html).toContain("Unsupported event:");
    expect(html).toContain("system/future_unknown");
    expect(html).toContain("×5");
    expect(html).toContain("tabular-nums");

    const plain = item({
      id: "n2",
      kind: "notice",
      sequence: 2,
      meta: { level: "warning", code: "quota_near" },
      view: { text: "Claude quota is at 82% for this window." },
    });
    const plainHtml = renderToStaticMarkup(createElement(NoticeRow, { item: plain }));
    expect(plainHtml).toContain("Claude quota is at 82% for this window.");
    expect(plainHtml).not.toContain("Unsupported event:");
  });
});

describe("streaming row stability", () => {
  it("keeps earlier rows identical across deltas so only the streaming row re-renders", () => {
    const emptyView = { text: "", truncated: false, cutAt: 0, omittedBytes: 0, title: "", input: "", steps: [], files: [] };
    const userItem = item({ id: "u1", kind: "user_message", sequence: 1, view: { text: "Explain" } });
    const provisional1 = {
      ...item({ id: "m1", kind: "assistant_message", sequence: 2 }),
      revision: 0,
      streaming: { ...emptyView, text: "First" },
      provisional: true,
    };
    const provisional2 = { ...provisional1, streaming: { ...emptyView, text: "First second" } };
    const [userRow1, assistantRow1] = buildRows([userItem, provisional1]);
    const [userRow2, assistantRow2] = buildRows([userItem, provisional2]);
    expect(userRow1 && assistantRow1 && userRow2 && assistantRow2).toBeTruthy();
    if (!userRow1 || !assistantRow1 || !userRow2 || !assistantRow2) return;
    expect(sameRow(userRow1, userRow2)).toBe(true);
    expect(sameRow(assistantRow1, assistantRow2)).toBe(false);
  });
});
