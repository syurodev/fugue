import { describe, expect, it } from "vitest";
import { item } from "./fixtures";
import { collectRunningSteps, extractSubagentRuns, isRunningStep, nowBar, stepText } from "./subagentSlotModel";

let seq = 0;
const next = () => {
  seq += 1;
  return seq;
};

const parent = (status: string, background = false) =>
  item({ id: "p1", kind: "subagent", sequence: next(), meta: { status, background, taskId: "task-1" }, view: { title: "general-purpose", input: "Audit" } });
const tool = (id: string, status: string, command: string, tool = "Bash") =>
  item({ id, kind: "tool_call", sequence: next(), meta: { tool, status, taskId: "task-1" }, view: { input: JSON.stringify({ command }) } });
const read = (id: string, status: string, path: string) =>
  item({ id, kind: "tool_call", sequence: next(), meta: { tool: "Read", status, taskId: "task-1" }, view: { input: JSON.stringify({ file_path: path }) } });
const message = (id: string) =>
  item({ id, kind: "assistant_message", sequence: next(), meta: { taskId: "task-1", status: "running" }, view: { text: "Thinking about it" } });

function run(status: string, children: ReturnType<typeof tool>[], background = false) {
  const [only] = extractSubagentRuns([parent(status, background), ...children]);
  if (!only) throw new Error("no run");
  return only;
}

describe("running steps", () => {
  it("is empty when nothing runs, and a failed or finished step does not run", () => {
    expect(run("running", [tool("a", "succeeded", "ls"), tool("b", "failed", "go vet")]).runningSteps).toEqual([]);
  });

  it("finds one running step", () => {
    const r = run("running", [tool("a", "succeeded", "ls"), tool("b", "running", "go test ./...")]);
    expect(r.runningSteps.map((s) => s.id)).toEqual(["b"]);
  });

  it("finds several parallel steps, oldest first", () => {
    const r = run("running", [tool("a", "running", "sleep 1"), tool("b", "pending", "sleep 2"), tool("c", "succeeded", "ls")]);
    expect(r.runningSteps.map((s) => s.id)).toEqual(["a", "b"]);
  });

  it("counts a step that waits for approval, and a decided approval that now runs", () => {
    const waiting = item({
      id: "w",
      kind: "tool_call",
      sequence: next(),
      meta: { tool: "Bash", status: "waiting", requestKind: "approval", taskId: "task-1" },
      view: { input: JSON.stringify({ command: "git push" }) },
    });
    const decided = item({
      id: "d",
      kind: "tool_call",
      sequence: next(),
      meta: { tool: "Bash", status: "running", requestKind: "confirm", decision: "allow", taskId: "task-1" },
      view: { input: JSON.stringify({ command: "git fetch" }) },
    });
    expect(run("running", [waiting]).runningSteps.map((s) => s.id)).toEqual(["w"]);
    expect(run("running", [decided]).runningSteps.map((s) => s.id)).toEqual(["d"]);
  });

  it("does not count a streaming message, a thought or a notice such as a hook run", () => {
    const hook = item({ id: "h", kind: "notice", sequence: next(), meta: { code: "hook", status: "running", taskId: "task-1" } });
    const thought = item({ id: "t", kind: "reasoning", sequence: next(), meta: { status: "running", taskId: "task-1" } });
    expect(run("running", [message("m"), hook, thought]).runningSteps).toEqual([]);
    expect(isRunningStep(message("m2"))).toBe(false);
    expect(isRunningStep(hook)).toBe(false);
  });

  it("is empty for a run that ended, even when a child never reported its end", () => {
    expect(run("succeeded", [tool("a", "running", "ls")]).runningSteps).toEqual([]);
    expect(run("failed", [tool("a", "running", "ls")]).runningSteps).toEqual([]);
  });

  it("walks the children once", () => {
    const kids = [tool("a", "running", "x"), tool("b", "succeeded", "y"), tool("c", "running", "z")];
    let walks = 0;
    const counted = new Proxy(kids, {
      get(target, key, receiver) {
        if (key === Symbol.iterator || key === "filter" || key === "map" || key === "forEach") walks += 1;
        return Reflect.get(target, key, receiver);
      },
    });
    expect(collectRunningSteps(counted).map((s) => s.id)).toEqual(["a", "c"]);
    expect(walks).toBe(1);
  });
});

describe("nowBar", () => {
  it("says nothing for a run that is not active", () => {
    expect(nowBar(run("succeeded", []))).toBeNull();
    expect(nowBar(run("failed", [tool("a", "running", "ls")]))).toBeNull();
  });

  it("shows the running command, in the verb and object of its row", () => {
    const bar = nowBar(run("running", [tool("a", "running", "cd /home/ptvu3/.cache/e2e-fsap; cat env.sh")]));
    expect(bar).toMatchObject({ mode: "step", label: "Running", object: "cd /home/ptvu3/.cache/e2e-fsap; cat env.sh", more: 0 });
    expect(bar?.tooltip).toBe("Running cd /home/ptvu3/.cache/e2e-fsap; cat env.sh");
    expect(bar?.warning).toBe(false);
  });

  it("reads a file step with its path", () => {
    expect(nowBar(run("running", [read("a", "running", "internal/a.go")]))).toMatchObject({ label: "Reading", object: "internal/a.go" });
  });

  it("shows the newest of parallel steps and counts the others", () => {
    const bar = nowBar(run("running", [tool("a", "running", "first"), tool("b", "running", "second"), tool("c", "running", "third")]));
    expect(bar).toMatchObject({ object: "third", more: 2, tooltip: "Running third\n+2 running" });
  });

  it("adds no count for a single step", () => {
    expect(nowBar(run("running", [tool("a", "running", "only")]))?.tooltip).toBe("Running only");
  });

  it("says Thinking… when no step runs, and waits for the next step in the background", () => {
    expect(nowBar(run("running", [tool("a", "succeeded", "ls")]))).toMatchObject({ mode: "idle", label: "Thinking…", more: 0 });
    expect(nowBar(run("running", []))?.tooltip).toBe("Thinking…");
    expect(nowBar(run("running", [tool("a", "succeeded", "ls")], true))).toMatchObject({ mode: "idle", label: "Waiting for the next step" });
  });

  it("keeps a multi-line command on one line, and the whole command in the tooltip", () => {
    const bar = nowBar(run("running", [tool("a", "running", "cd /x\nmake build\nmake test")]));
    expect(bar?.object).toBe("cd /x");
    expect(bar?.tooltip).toBe("Running cd /x\nmake build\nmake test");
    expect(nowBar(run("running", [tool("a", "running", "git checkout x \\\n  -- a.go \\\n  b.go")]))?.object).toBe("git checkout x -- a.go b.go");
  });

  it("names a step that waits for approval, in the warning tone, and puts it before newer running ones", () => {
    const waiting = item({
      id: "w",
      kind: "tool_call",
      sequence: next(),
      meta: { tool: "Bash", status: "waiting", requestKind: "approval", taskId: "task-1" },
      view: { input: JSON.stringify({ command: "git push" }) },
    });
    const bar = nowBar(run("running", [waiting, tool("b", "running", "sleep 3")]));
    expect(bar).toMatchObject({ mode: "step", warning: true, label: "Waiting for approval", object: "git push", more: 1 });
    expect(bar?.tooltip).toBe("Waiting for approval git push\n+1 running");
  });

  it("reads a decided approval as the row does, without the warning tone", () => {
    const decided = item({
      id: "d",
      kind: "tool_call",
      sequence: next(),
      meta: { tool: "Bash", status: "running", requestKind: "confirm", decision: "allow", taskId: "task-1" },
      view: { input: JSON.stringify({ command: "git fetch" }) },
    });
    expect(nowBar(run("running", [decided]))).toMatchObject({ mode: "step", warning: false, label: "Approval (allow)", object: "git fetch" });
  });
});

describe("the list line", () => {
  it("shows the running step instead of the step count", () => {
    const r = run("running", [tool("a", "succeeded", "ls"), tool("b", "running", "go test ./...")]);
    expect(r.statusLine).toBe("Running go test ./...");
    expect(r.danger).toBe(false);
  });

  it("keeps the old line when no step runs", () => {
    expect(run("running", [tool("a", "succeeded", "ls")]).statusLine).toBe("Running · 1 step");
    expect(run("running", [tool("a", "succeeded", "ls")], true).statusLine).toMatch(/^In background/);
  });

  it("names a step that waits for approval", () => {
    const waiting = item({
      id: "w",
      kind: "tool_call",
      sequence: next(),
      meta: { tool: "Bash", status: "waiting", requestKind: "approval", taskId: "task-1" },
      view: { input: JSON.stringify({ command: "git push" }) },
    });
    expect(run("running", [waiting]).statusLine).toBe("Waiting for approval git push");
  });

  it("is the same text as the bar's step", () => {
    const step = tool("a", "running", "pnpm test");
    expect(stepText(step)).toBe("Running pnpm test");
  });
});
