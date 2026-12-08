import { describe, expect, it } from "vitest";
import { item } from "./fixtures";
import { commandTitle, inspectRow, isRunning } from "./rowSpec";
import { currentStep, groupEntries } from "./turnModel";

const bash = (command: string, status: string, id = "b1") =>
  item({ id, kind: "tool_call", sequence: 1, meta: { tool: "Bash", status }, view: { input: JSON.stringify({ command }) } });

describe("commandTitle (FUG-237)", () => {
  it("joins the lines of a backslash continuation and drops the trailing backslash", () => {
    expect(commandTitle("git checkout ed945d9f^ -- \\\n  core/src/main/java/A.java \\\n  core/src/main/java/B.java")).toBe(
      "git checkout ed945d9f^ -- core/src/main/java/A.java core/src/main/java/B.java",
    );
    expect(commandTitle("git checkout ed945d9f^ -- \\\r\n    core/A.java")).toBe("git checkout ed945d9f^ -- core/A.java");
  });

  it("keeps the first line of a command with plain newlines and collapses its whitespace", () => {
    expect(commandTitle("echo   one\necho two")).toBe("echo one");
    expect(commandTitle("  ls\t-la  \n")).toBe("ls -la");
  });

  it("leaves a single line and an empty command as they are", () => {
    expect(commandTitle("go test ./...")).toBe("go test ./...");
    expect(commandTitle("")).toBe("");
  });

  it("is the title of the row and of the group header", () => {
    const command = "git checkout ed945d9f^ -- \\\n  core/A.java";
    const running = bash(command, "running");
    expect(inspectRow(running).query).toBe("git checkout ed945d9f^ -- core/A.java");
    expect(inspectRow(running).command).toBe(command);
    expect(currentStep([running])).toBe("Running git checkout ed945d9f^ -- core/A.java");
  });
});

describe("the verb of a running row (FUG-237)", () => {
  it.each([
    ["running", "Running"],
    ["pending", "Running"],
    ["succeeded", "Ran"],
    ["failed", "Ran"],
  ])("reads a %s command as %s", (status, label) => {
    expect(inspectRow(bash("ls", status)).label).toBe(label);
  });

  it("reads the other verbs with a running form the same way", () => {
    const tool = (name: string, input: unknown, status: string) =>
      item({ id: "t1", kind: "tool_call", sequence: 1, meta: { tool: name, status }, view: { input: JSON.stringify(input) } });
    expect(inspectRow(tool("Read", { file_path: "a.go" }, "running")).label).toBe("Reading");
    expect(inspectRow(tool("Read", { file_path: "a.go" }, "succeeded")).label).toBe("Read");
    expect(inspectRow(tool("Grep", { pattern: "x" }, "running")).label).toBe("Searching");
    expect(inspectRow(tool("WebFetch", { url: "https://a.test" }, "running")).label).toBe("Fetching");
    expect(inspectRow(tool("Edit", { file_path: "a.go" }, "running")).label).toBe("Edited");
  });

  it("uses the test the group header uses", () => {
    expect(isRunning(bash("ls", "running"))).toBe(true);
    expect(isRunning(bash("ls", "failed"))).toBe(false);
    expect(currentStep([bash("ls", "running")])).toBe("Running ls");
    expect(currentStep([bash("ls", "succeeded")])).toBe("Ran ls");
  });

  it("keeps the folded summary in the past tense", () => {
    const run = [1, 2, 3, 4].map((n) => bash("ls", n === 4 ? "running" : "succeeded", `b${n}`));
    expect(groupEntries(run)[0]).toMatchObject({ type: "summary", label: "Ran 4 commands" });
  });
});

describe("a subagent row (FUG-238)", () => {
  it("names the subagent by its description, not by its type", () => {
    const agent = item({ id: "s1", kind: "subagent", sequence: 1, meta: { status: "succeeded" }, view: { title: "general-purpose", input: "scan the repo" } });
    expect(inspectRow(agent)).toMatchObject({ verb: "subagent", label: "Ran subagent", query: "scan the repo" });
  });

  it("falls back to the type when the description is empty and reads running while it runs", () => {
    const agent = item({ id: "s1", kind: "subagent", sequence: 1, meta: { status: "running" }, view: { title: "general-purpose" } });
    expect(inspectRow(agent)).toMatchObject({ label: "Running subagent", query: "general-purpose" });
  });
});
