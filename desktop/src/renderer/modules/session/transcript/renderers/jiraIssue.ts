// What a `tool_call` that reads one Jira issue turns into (task-hub §6.1, §8.2 C2):
// which tool names read Jira, and the card fields of its output. The host reads
// the same fields to snapshot the item, so the card never claims more than the
// extractor would. Output that is not the expected shape is not a card: the
// generic structured or raw view takes it.

import { parseJsonPayload } from "./parsers";
import type { ToolResultContext } from "./types";

export type JiraStatusCategory = "todo" | "in_progress" | "done";

export interface JiraIssueCard {
  readonly key: string;
  readonly title: string;
  readonly statusName: string;
  readonly statusCategory: JiraStatusCategory;
}

/**
 * The `[[workitems.jira.mcp_tools]]` `match` globs the renderer applies. The host
 * does not hand the configured list to clients yet, so this is the documented
 * default (task-hub §7); a tool the user configured under another name still
 * gets the generic view.
 */
export const JIRA_READ_TOOL_PATTERNS: readonly string[] = ["mcp__*atlassian*__getJiraIssue"];

/** The input field that names the issue, as in the default config's `key_input`. */
const KEY_INPUT = "issueIdOrKey";

const ISSUE_KEY = /^[A-Z][A-Z0-9_]{1,9}-[1-9][0-9]{0,6}$/;

const CATEGORY_BY_JIRA_KEY: Readonly<Record<string, JiraStatusCategory>> = {
  new: "todo",
  indeterminate: "in_progress",
  done: "done",
};

/** `*` matches any run of characters; everything else is literal. Case does not matter: servers name themselves `Atlassian` as often as `atlassian`. */
export function matchesToolGlob(pattern: string, toolName: string): boolean {
  const source = pattern
    .split("*")
    .map((part) => part.replace(/[.+?^${}()|[\]\\]/g, "\\$&"))
    .join(".*");
  return new RegExp(`^${source}$`, "i").test(toolName);
}

export function isJiraReadTool(toolName: string, patterns: readonly string[] = JIRA_READ_TOOL_PATTERNS): boolean {
  return patterns.some((pattern) => matchesToolGlob(pattern, toolName));
}

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);

/** The issue object inside plain JSON, or inside an MCP text content block that holds one JSON object. */
function issueObjectOf(value: unknown, depth = 0): Record<string, unknown> | null {
  if (depth > 3) return null;
  if (Array.isArray(value)) {
    for (const entry of value) {
      const found = issueObjectOf(entry, depth + 1);
      if (found) return found;
    }
    return null;
  }
  if (!isRecord(value)) return null;
  if (isRecord(value.fields)) return value;
  if (value.type === "text" && typeof value.text === "string") {
    const parsed = parseJsonPayload(value.text);
    return parsed.ok ? issueObjectOf(parsed.value, depth + 1) : null;
  }
  return issueObjectOf(value.content, depth + 1);
}

const text = (value: unknown): string => (typeof value === "string" ? value.trim() : "");

/** The card fields, or null when the output lacks the key, the title, the status or its category. */
export function parseJiraIssue(output: string): JiraIssueCard | null {
  const parsed = parseJsonPayload(output);
  if (!parsed.ok) return null;
  const issue = issueObjectOf(parsed.value);
  if (!issue || !isRecord(issue.fields)) return null;
  const key = text(issue.key);
  const title = text(issue.fields.summary);
  const status = isRecord(issue.fields.status) ? issue.fields.status : null;
  const statusName = text(status?.name);
  const category = isRecord(status?.statusCategory) ? CATEGORY_BY_JIRA_KEY[text(status.statusCategory.key)] : undefined;
  if (!ISSUE_KEY.test(key) || title === "" || statusName === "" || category === undefined) return null;
  return { key, title, statusName, statusCategory: category };
}

/** The issue the call asked for, when its input names one. */
function requestedKeyOf(input: string | undefined): string | null {
  if (!input) return null;
  const parsed = parseJsonPayload(input);
  if (!parsed.ok || !isRecord(parsed.value)) return null;
  const value = text(parsed.value[KEY_INPUT]);
  return value === "" ? null : value.toUpperCase();
}

/**
 * The card of a finished Jira read, or null for any other call. An output whose
 * key differs from the key in the input is somebody else's issue: no card.
 */
export function jiraCardOf(ctx: ToolResultContext): JiraIssueCard | null {
  if (ctx.status === "failed" || !isJiraReadTool(ctx.toolName)) return null;
  const card = parseJiraIssue(ctx.text);
  if (!card) return null;
  const requested = requestedKeyOf(ctx.input);
  return requested !== null && ISSUE_KEY.test(requested) && requested !== card.key ? null : card;
}
