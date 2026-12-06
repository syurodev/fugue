import { describe, expect, it } from "vitest";
import { isJiraReadTool, jiraCardOf, matchesToolGlob, parseJiraIssue } from "./jiraIssue";
import { parseMcpToolName, type ToolResultContext } from "./types";

const ISSUE = {
  key: "PROJ-123",
  fields: { summary: "Fix the retry policy", status: { name: "In Review", statusCategory: { key: "indeterminate" } }, assignee: { displayName: "Sy" } },
};

const ctx = (over: Partial<ToolResultContext> = {}): ToolResultContext => {
  const toolName = over.toolName ?? "mcp__claude_ai_Atlassian__getJiraIssue";
  return {
    toolName,
    mcp: parseMcpToolName(toolName),
    status: "succeeded",
    text: JSON.stringify(ISSUE),
    input: JSON.stringify({ issueIdOrKey: "PROJ-123" }),
    ...over,
  };
};

describe("matchesToolGlob and isJiraReadTool", () => {
  it("matches the default config glob, with * as any run", () => {
    expect(matchesToolGlob("mcp__*atlassian*__getJiraIssue", "mcp__atlassian__getJiraIssue")).toBe(true);
    expect(isJiraReadTool("mcp__claude_ai_Atlassian__getJiraIssue")).toBe(true);
    expect(isJiraReadTool("mcp__my-atlassian-server__getJiraIssue")).toBe(true);
  });
  it("is literal outside the stars and anchored at both ends", () => {
    expect(isJiraReadTool("mcp__x_atlassian_y__getJiraIssue2")).toBe(false);
    expect(isJiraReadTool("mcp__x_atlassian_y__getJiraIssue.")).toBe(false);
    expect(matchesToolGlob("a.b", "axb")).toBe(false);
    expect(isJiraReadTool("mcp__postgres__query")).toBe(false);
    expect(isJiraReadTool("Bash")).toBe(false);
  });
});

describe("parseJiraIssue", () => {
  it("maps the status category groups", () => {
    const of = (key: string) =>
      parseJiraIssue(JSON.stringify({ ...ISSUE, fields: { ...ISSUE.fields, status: { name: "S", statusCategory: { key } } } }))?.statusCategory;
    expect(of("new")).toBe("todo");
    expect(of("indeterminate")).toBe("in_progress");
    expect(of("done")).toBe("done");
    expect(of("undefined")).toBeUndefined();
  });

  it("reads plain JSON", () => {
    expect(parseJiraIssue(JSON.stringify(ISSUE))).toEqual({
      key: "PROJ-123",
      title: "Fix the retry policy",
      statusName: "In Review",
      statusCategory: "in_progress",
    });
  });

  it("reads an MCP text content block that holds one JSON object", () => {
    const block = [{ type: "text", text: JSON.stringify(ISSUE) }];
    expect(parseJiraIssue(JSON.stringify(block))?.key).toBe("PROJ-123");
    expect(parseJiraIssue(JSON.stringify({ content: block }))?.key).toBe("PROJ-123");
  });

  it.each([
    ["not json", "Issue PROJ-123 is In Review"],
    ["no fields", JSON.stringify({ key: "PROJ-123" })],
    ["no summary", JSON.stringify({ key: "PROJ-123", fields: { status: ISSUE.fields.status } })],
    ["no status", JSON.stringify({ key: "PROJ-123", fields: { summary: "x" } })],
    ["bad key", JSON.stringify({ ...ISSUE, key: "PROJ_123" })],
    ["text block that is not json", JSON.stringify([{ type: "text", text: "plain words" }])],
  ])("is null for %s", (_label, output) => {
    expect(parseJiraIssue(output)).toBeNull();
  });
});

describe("jiraCardOf", () => {
  it("builds the card of a finished read", () => {
    expect(jiraCardOf(ctx())?.title).toBe("Fix the retry policy");
  });
  it("matches a lowercase key in the input", () => {
    expect(jiraCardOf(ctx({ input: JSON.stringify({ issueIdOrKey: "proj-123" }) }))).not.toBeNull();
  });
  it("falls back (raw) for a failed call, another tool, bad output, or another issue's output", () => {
    expect(jiraCardOf(ctx({ status: "failed" }))).toBeNull();
    expect(jiraCardOf(ctx({ toolName: "mcp__postgres__query" }))).toBeNull();
    expect(jiraCardOf(ctx({ text: "" }))).toBeNull();
    expect(jiraCardOf(ctx({ input: JSON.stringify({ issueIdOrKey: "OPS-1" }) }))).toBeNull();
  });
  it("keeps the card when the input names an id, not a key", () => {
    expect(jiraCardOf(ctx({ input: JSON.stringify({ issueIdOrKey: "10042" }) }))).not.toBeNull();
    expect(jiraCardOf(ctx({ input: undefined }))).not.toBeNull();
  });
});
