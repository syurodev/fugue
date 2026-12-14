// How one work item reads as a row (desktop-app §5.4, v0.10 table): the verb,
// the object, the right-hand cell and whether it opens. Pure, so the table is
// testable without a DOM.

import type { TranscriptItemVM } from "../../../data";
import { displayView } from "../../../data";
import { isHookNotice, summarizeHook } from "./hookModel";
import { parseToolInput } from "./toolInput";

export type RowVerb =
  | "read"
  | "edited"
  | "created"
  | "deleted"
  | "searched"
  | "listed"
  | "ran"
  | "fetched"
  | "web"
  | "committed"
  | "subagent"
  | "plan"
  | "approval"
  | "question"
  | "hook"
  | "called";

export interface RowSpec {
  readonly verb: RowVerb;
  readonly label: string;
  readonly path: string;
  readonly lines: string;
  readonly query: string;
  readonly dir: string;
  readonly command: string;
  readonly url: string;
  readonly toolName: string;
  readonly added: number;
  readonly removed: number;
  /** Warning tone: the row waits for the user. */
  readonly warning: boolean;
  /** "Open inbox" or "Answer" on a row that waits for the user. */
  readonly action: string;
}

const BASE: RowSpec = {
  verb: "called",
  label: "Called",
  path: "",
  lines: "",
  query: "",
  dir: "",
  command: "",
  url: "",
  toolName: "",
  added: 0,
  removed: 0,
  warning: false,
  action: "",
};

const first = (...values: string[]): string => values.find((v) => v.trim() !== "")?.trim() ?? "";

// Tokens are word sequences ("create_file" is create + file) matched against the words of the
// tool name, so `ls` does not match `tools` and `cat` does not match `category`.
const CLASSIFIERS: readonly { readonly tokens: readonly string[]; readonly verb: RowVerb }[] = [
  { tokens: ["plan", "todo"], verb: "plan" },
  { tokens: ["subagent", "agent", "task"], verb: "subagent" },
  { tokens: ["read", "view", "cat"], verb: "read" },
  { tokens: ["write", "create_file"], verb: "created" },
  { tokens: ["delete", "remove_file"], verb: "deleted" },
  { tokens: ["edit", "patch", "replace"], verb: "edited" },
  { tokens: ["list_dir", "find_by_name", "glob", "ls"], verb: "listed" },
  { tokens: ["web_search", "search_web"], verb: "web" },
  { tokens: ["grep", "search"], verb: "searched" },
  { tokens: ["bash", "shell", "command", "exec", "terminal"], verb: "ran" },
  { tokens: ["fetch", "http", "web"], verb: "fetched" },
];

/** Lower-case words of a tool name, split on `_`, `-`, `.`, whitespace and camelCase. */
export function toolWords(name: string): string[] {
  return name
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .replace(/([A-Z]+)([A-Z][a-z])/g, "$1 $2")
    .split(/[\s_.-]+/)
    .filter((w) => w !== "")
    .map((w) => w.toLowerCase());
}

function hasWords(words: readonly string[], token: string): boolean {
  const want = token.split("_");
  for (let i = 0; i + want.length <= words.length; i++) {
    if (want.every((w, j) => words[i + j] === w)) return true;
  }
  return false;
}

/** MCP and unknown tools are "Called" (desktop-app §5.4): an `mcp__` name never classifies by its words. */
export function classifyTool(name: string): RowVerb {
  if (name.toLowerCase().startsWith("mcp__")) return "called";
  const words = toolWords(name);
  return CLASSIFIERS.find((c) => c.tokens.some((t) => hasWords(words, t)))?.verb ?? "called";
}

const LABELS: Readonly<Record<RowVerb, string>> = {
  read: "Read",
  edited: "Edited",
  created: "Created",
  deleted: "Deleted",
  searched: "Searched",
  listed: "Listed",
  ran: "Ran",
  fetched: "Fetched",
  web: "Searched the web",
  committed: "Committed",
  subagent: "Ran subagent",
  plan: "Updated plan",
  approval: "Waiting for approval",
  question: "Asked you",
  hook: "Hook",
  called: "Called",
};

/** The label of a verb that has a running form: "Running" until the command ends, then "Ran". The others read the same either way. */
const RUNNING_LABELS: Readonly<Partial<Record<RowVerb, string>>> = {
  read: "Reading",
  searched: "Searching",
  listed: "Listing",
  ran: "Running",
  fetched: "Fetching",
  web: "Searching the web",
  subagent: "Running subagent",
};

const withVerb = (verb: RowVerb, extra: Partial<RowSpec>, running = false): RowSpec => ({
  ...BASE,
  verb,
  label: (running ? RUNNING_LABELS[verb] : undefined) ?? LABELS[verb],
  ...extra,
});

/** Still working: streaming, running, pending or waiting. The row label, the group header and the controls all read this one test. */
export function isRunning(item: TranscriptItemVM): boolean {
  const s = item.metadata.status;
  return item.streaming !== undefined || s === "running" || s === "pending" || s === "waiting";
}

/**
 * A command as a row title: lines joined by a `\` continuation read as one, and only the first of the
 * remaining lines is kept, with its whitespace collapsed. The full command stays in the shell card.
 */
export function commandTitle(command: string): string {
  const joined = command.replace(/\\\r?\n\s*/g, " ");
  return (joined.split(/\r?\n/)[0] ?? "").replace(/\s+/g, " ").trim();
}

/** The object of a step as its header reads it: the path, query, command, url, folder or tool name, first one that is set. One source for the group header and the subagent Now bar. */
export function stepObject(item: TranscriptItemVM, spec: RowSpec): string {
  return spec.path || spec.query || spec.command || spec.url || spec.dir || spec.toolName || displayView(item).title;
}

/** A tool call that waits for the user: the host marks it with a request kind or a waiting status. */
export function isWaiting(item: TranscriptItemVM): boolean {
  return item.kind === "approval" || (item.kind === "tool_call" && (item.metadata.requestKind !== "" || item.metadata.status === "waiting"));
}

export function inspectRow(item: TranscriptItemVM): RowSpec {
  if (isHookNotice(item)) return withVerb("hook", { query: summarizeHook(item).name });
  const running = isRunning(item);
  const row = (verb: RowVerb, extra: Partial<RowSpec>): RowSpec => withVerb(verb, extra, running);
  const view = displayView(item);
  const f = parseToolInput(view.input);
  if (isWaiting(item)) {
    const question = item.metadata.requestKind === "question";
    const decided = item.metadata.decision !== "";
    const verb: RowVerb = question ? "question" : "approval";
    const label = decided ? (question ? "Answered" : `Approval (${item.metadata.decision})`) : LABELS[verb];
    return withVerb(verb, {
      label,
      query: first(view.title, f.command, f.description, f.pattern, view.text, item.metadata.requestKind),
      warning: !decided,
      action: decided ? "" : question ? "Answer" : "Open inbox",
    });
  }
  switch (item.kind) {
    case "file_change": {
      const path = first(view.files[0]?.header ?? "", f.filePath, view.title);
      const change = item.metadata.changeKind.toLowerCase();
      const m = item.metadata;
      if (["add", "create", "created"].includes(change)) return row("created", { path, added: m.linesAdded });
      if (["delete", "deleted", "remove"].includes(change)) return row("deleted", { path, removed: m.linesRemoved });
      return row("edited", { path, added: m.linesAdded, removed: m.linesRemoved });
    }
    case "subagent":
      // The host sends the subagent's description as the plain input and its type as the title (FUG-238).
      return row("subagent", { query: first(f.description, view.input.trim().startsWith("{") ? "" : view.input, view.title, "subagent") });
    case "plan":
      return row("plan", { query: view.title });
    case "command":
      return terminal(item, f.command, view.title, running);
  }
  switch (classifyTool(item.metadata.tool)) {
    case "read": {
      const lines = f.startLine > 0 ? (f.endLine > f.startLine ? `${f.startLine}-${f.endLine}` : String(f.startLine)) : "";
      return row("read", { path: first(f.filePath, view.title), lines });
    }
    case "created":
      return row("created", { path: f.filePath, added: item.metadata.linesAdded });
    case "deleted":
      return row("deleted", { path: f.filePath, removed: item.metadata.linesRemoved });
    case "edited":
      return row("edited", { path: f.filePath, added: item.metadata.linesAdded, removed: item.metadata.linesRemoved });
    case "listed":
      return row("listed", { dir: first(f.filePath, f.directory, ".") });
    case "web":
      return row("web", { query: f.pattern });
    case "searched":
      return row("searched", { query: f.pattern, dir: first(f.directory, f.filePath) });
    case "ran":
      return terminal(item, f.command, "", running);
    case "fetched":
      return row("fetched", { url: f.url });
    case "subagent":
      return row("subagent", { query: first(f.description, view.title, "subagent") });
    case "plan":
      return row("plan", { query: first(f.description, view.title, "plan") });
    default:
      return row("called", { toolName: first(item.metadata.tool, view.title, "tool") });
  }
}

function terminal(item: TranscriptItemVM, command: string, fallback: string, running: boolean): RowSpec {
  const cmd = first(command, fallback, displayView(item).title, item.metadata.tool);
  return withVerb("ran", { command: cmd, query: commandTitle(cmd) }, running);
}

/** Rows of these verbs fold into "Edited 5 files ›" when four or more follow one another. */
export function summaryLabel(verb: RowVerb, count: number): string {
  const n = String(count);
  switch (verb) {
    case "read":
      return `Read ${n} files`;
    case "edited":
      return `Edited ${n} files`;
    case "created":
      return `Created ${n} files`;
    case "deleted":
      return `Deleted ${n} files`;
    case "searched":
      return `Searched ${n} times`;
    case "listed":
      return `Listed ${n} folders`;
    case "ran":
      return `Ran ${n} commands`;
    case "fetched":
      return `Fetched ${n} pages`;
    case "web":
      return `Searched the web ${n} times`;
    case "hook":
      return `Ran ${n} hooks`;
    default:
      return `Used ${n} tools`;
  }
}

/** The right-hand cell: "running…" while it runs, a short result when done (exit code only when not zero). */
export function resultText(item: TranscriptItemVM): { text: string; danger: boolean } {
  const m = item.metadata;
  if (m.status === "running" || m.status === "pending" || item.streaming) return { text: "running…", danger: false };
  if (m.status === "denied") return { text: "denied", danger: false };
  if (m.status === "failed") return { text: m.exitCode !== undefined && m.exitCode !== 0 ? `exit ${m.exitCode}` : m.code || "failed", danger: true };
  if (m.exitCode !== undefined && m.exitCode !== 0) return { text: `exit ${m.exitCode}`, danger: true };
  return { text: m.durationMillis > 0 ? formatDuration(m.durationMillis) : "", danger: false };
}

export function formatDuration(ms: number): string {
  if (ms < 1000) return `${Math.max(1, Math.round(ms))}ms`;
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  return `${m}m ${s % 60}s`;
}
