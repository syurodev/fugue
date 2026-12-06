// The pure rules of the team channel (desktop-app §5.2, orchestration §6.7):
// threads, unread counts, `#n` references, `@` mentions and the tags of a
// line. The views draw what these return; nothing here touches React or the
// host.

import type { ChannelLineVM, TaskNodeVM } from "./teamTypes";

export const USER_SENDER = "user";
export const KIND_APPROVAL = "approval";
export const STATE_ASKING = "asking";
export const STATE_FAILED = "failed";
export const STATE_DONE = "done";
export const STATE_STOPPED = "stopped";

/** Replaces replayed lines by their number and keeps paged history; oldest first. */
export function mergeLines(current: readonly ChannelLineVM[], delivered: readonly ChannelLineVM[]): readonly ChannelLineVM[] {
  if (delivered.length === 0) return current;
  const bySeq = new Map<number, ChannelLineVM>();
  for (const line of current) bySeq.set(line.channelSeq, line);
  for (const line of delivered) bySeq.set(line.channelSeq, line);
  return [...bySeq.values()].sort((a, b) => a.channelSeq - b.channelSeq);
}

/** The thread id of a task: a retry `<id>~r<n>` shares the thread of the task it retries. */
export function threadRootOf(taskId: string): string {
  const at = taskId.indexOf("~r");
  if (at <= 0) return taskId;
  return /^\d+$/.test(taskId.slice(at + 2)) ? taskId.slice(0, at) : taskId;
}

export interface ChannelThread {
  readonly id: string;
  /** The newest attempt of the task. */
  readonly node: TaskNodeVM;
  readonly depth: number;
}

const LEAD_ROLE = "lead";

/** The thread rows: leads' children at the top, sub-leaders' members indented under them. */
export function channelThreads(tasks: readonly TaskNodeVM[]): readonly ChannelThread[] {
  const byRoot = new Map<string, TaskNodeVM>();
  const order: string[] = [];
  for (const node of tasks) {
    const root = threadRootOf(node.taskId);
    const held = byRoot.get(root);
    if (!held) {
      order.push(root);
      byRoot.set(root, node);
    } else if (node.attempt > held.attempt) byRoot.set(root, node);
  }
  const byParent = new Map<string, string[]>();
  for (const id of order) {
    const node = byRoot.get(id);
    if (!node) continue;
    let parent = threadRootOf(node.parentTaskId);
    const parentNode = byRoot.get(parent);
    if (!parentNode || parentNode.hierarchyRole === LEAD_ROLE) parent = "";
    byParent.set(parent, [...(byParent.get(parent) ?? []), id]);
  }
  const out: ChannelThread[] = [];
  const visited = new Set<string>();
  const walk = (id: string, depth: number): void => {
    const node = byRoot.get(id);
    if (!node || visited.has(id)) return;
    visited.add(id);
    out.push({ id, node, depth });
    for (const child of byParent.get(id) ?? []) walk(child, depth + 1);
  };
  for (const id of byParent.get("") ?? []) walk(id, 0);
  return out;
}

export type ThreadTone = "info" | "success" | "warning" | "danger" | "neutral";

export interface ThreadStatus {
  readonly label: string;
  readonly tone: ThreadTone;
}

export function threadStatus(state: string): ThreadStatus {
  switch (state) {
    case STATE_ASKING:
    case "needs_you":
    case "review":
      return { label: "Needs you", tone: "warning" };
    case "running":
    case "starting":
    case "checking":
    case "integrating":
      return { label: "Running", tone: "info" };
    case STATE_FAILED:
      return { label: "Failed", tone: "danger" };
    case STATE_DONE:
      return { label: "Done", tone: "success" };
    case STATE_STOPPED:
      return { label: "Stopped", tone: "neutral" };
    default:
      return { label: state === "" ? "Unknown" : state.replaceAll("_", " "), tone: "neutral" };
  }
}

export type ThreadFilter = "all" | "asking" | "failed" | "running";

export function matchesThreadFilter(filter: ThreadFilter, state: string): boolean {
  switch (filter) {
    case "asking":
      return threadStatus(state).tone === "warning";
    case "failed":
      return state === STATE_FAILED;
    case "running":
      return threadStatus(state).tone === "info";
    default:
      return true;
  }
}

export interface KindTag {
  readonly text: string;
  readonly tone: ThreadTone;
}

/** The tag of a line's kind; an ordinary message has none. */
export function kindTag(kind: string): KindTag | null {
  switch (kind) {
    case "":
    case "message":
    case "send":
      return null;
    case "stall":
    case KIND_APPROVAL:
    case "question":
      return { text: kind, tone: "warning" };
    case STATE_FAILED:
      return { text: kind, tone: "danger" };
    case "result":
      return { text: kind, tone: "success" };
    default:
      return { text: kind, tone: "info" };
  }
}

/** The name an agent goes by in the channel and in `@` mentions. */
export function roleName(node: TaskNodeVM): string {
  if (node.catalogRole === "" && node.hierarchyRole === LEAD_ROLE) return "Lead";
  return node.catalogRole || node.hierarchyRole || node.taskId;
}

export interface ChannelModel {
  /** The lines of the open thread (every line for the general channel), oldest first. */
  readonly lines: readonly ChannelLineVM[];
  readonly bySeq: ReadonlyMap<number, ChannelLineVM>;
  readonly byTask: ReadonlyMap<string, TaskNodeVM>;
  /** Lines per thread root. */
  readonly replies: ReadonlyMap<string, number>;
  /** Unread lines per thread root; the general channel is the key "". */
  readonly unread: ReadonlyMap<string, number>;
}

/** `lastRead` maps a thread root ("" for the general channel) to the newest `#n` the user saw there. */
export function modelChannel(
  lines: readonly ChannelLineVM[],
  tasks: readonly TaskNodeVM[],
  lastRead: Readonly<Record<string, number>>,
  thread: string,
): ChannelModel {
  const bySeq = new Map<number, ChannelLineVM>();
  const replies = new Map<string, number>();
  const unread = new Map<string, number>();
  const visible: ChannelLineVM[] = [];
  for (const line of lines) {
    bySeq.set(line.channelSeq, line);
    if (line.threadRoot !== "") replies.set(line.threadRoot, (replies.get(line.threadRoot) ?? 0) + 1);
    if (line.channelSeq > (lastRead[line.threadRoot] ?? 0) && line.senderKind !== USER_SENDER) {
      unread.set(line.threadRoot, (unread.get(line.threadRoot) ?? 0) + 1);
    }
    if (thread === "" || thread === line.threadRoot) visible.push(line);
  }
  return { lines: visible, bySeq, byTask: new Map(tasks.map((t) => [t.taskId, t])), replies, unread };
}

/** The index of the first line past `through` that the user did not write; -1 when there is none. */
export function firstUnreadIndex(lines: readonly ChannelLineVM[], through: number): number {
  return lines.findIndex((l) => l.channelSeq > through && l.senderKind !== USER_SENDER);
}

/** The `#n` numbers a text refers to, in order, without repeats. */
export function channelReferences(text: string): readonly number[] {
  const seen = new Set<number>();
  const refs: number[] = [];
  for (const token of text.split(/\s+/)) {
    const m = /^#(\d+)$/.exec(token.replace(/^[.,:;!?()[\]`]+|[.,:;!?()[\]`]+$/g, ""));
    const n = m?.[1] === undefined ? 0 : Number.parseInt(m[1], 10);
    if (n > 0 && Number.isSafeInteger(n) && !seen.has(n)) {
      seen.add(n);
      refs.push(n);
    }
  }
  return refs;
}

/** The request id an approval line leads to: its content reads `approval request <id> ...`. */
export function approvalRequestOf(line: ChannelLineVM): string {
  if (line.kind !== KIND_APPROVAL) return "";
  const rest = line.content.startsWith("approval request ") ? line.content.slice("approval request ".length) : "";
  return rest.split(/\s+/)[0] ?? "";
}

export function sequenceLabel(seq: number): string {
  return seq > 0 ? `#${seq}` : "—";
}

export function senderLabel(line: ChannelLineVM, byTask: ReadonlyMap<string, TaskNodeVM>): string {
  switch (line.senderKind) {
    case USER_SENDER:
      return "You";
    case "agent": {
      const node = byTask.get(line.senderTaskId);
      return node ? roleName(node) : "Lead";
    }
    case "watchdog":
      return "Watchdog";
    default:
      return "Fugue";
  }
}

export function recipientLabel(line: ChannelLineVM, byTask: ReadonlyMap<string, TaskNodeVM>): string {
  if (line.recipientTaskId === "") return "";
  const node = byTask.get(line.recipientTaskId);
  return node ? roleName(node) : line.recipientTaskId;
}

/** Done, failed and stopped agents take no message. */
export function canReceive(state: string): boolean {
  return state !== STATE_DONE && state !== STATE_FAILED && state !== "stopped" && state !== "cancelled";
}

/** What `@` names an agent: its role in lower case, or the task id when the role has spaces. */
export function mentionName(node: TaskNodeVM): string {
  const role = roleName(node).toLowerCase();
  return /\s/.test(role) ? node.taskId : role;
}

/** The task a mention names; empty when it names none or an ambiguous role. */
export function resolveMention(mention: string, threads: readonly ChannelThread[]): string {
  const wanted = mention.toLowerCase();
  let found = "";
  for (const t of threads) {
    if (t.node.taskId.toLowerCase() === wanted || t.id.toLowerCase() === wanted) return t.node.taskId;
    if (mentionName(t.node) === wanted) {
      if (found !== "") return "";
      found = t.node.taskId;
    }
  }
  return found;
}

export interface MessageTarget {
  /** The task the first mention names; empty routes by the host's rule (thread agent, then the lead). */
  readonly toTaskId: string;
  readonly problem: string;
}

export const MENTION_PROBLEM = "Choose an agent from the mention list.";

/** The first `@word` of a draft decides the recipient (orchestration §6.7). */
export function messageTarget(body: string, threads: readonly ChannelThread[]): MessageTarget {
  for (const word of body.split(/\s+/)) {
    if (!word.startsWith("@")) continue;
    const id = resolveMention(word.slice(1).replace(/[,:;.!?)]+$/, ""), threads);
    return id === "" ? { toTaskId: "", problem: MENTION_PROBLEM } : { toTaskId: id, problem: "" };
  }
  return { toTaskId: "", problem: "" };
}

/** The `@query` being typed at the end of a draft, or null. */
export function trailingMention(draft: string): { readonly start: number; readonly query: string } | null {
  const start = Math.max(draft.lastIndexOf(" "), draft.lastIndexOf("\n"), draft.lastIndexOf("\t")) + 1;
  const word = draft.slice(start);
  return word.startsWith("@") ? { start, query: word.slice(1) } : null;
}

/** The threads a mention list offers for `query`: role or task id contains it. */
export function mentionSuggestions(query: string, threads: readonly ChannelThread[]): readonly ChannelThread[] {
  const q = query.toLowerCase();
  return threads.filter((t) => q === "" || roleName(t.node).toLowerCase().includes(q) || t.node.taskId.toLowerCase().includes(q));
}

/** Puts the picked agent's mention in place of the `@query` at the end of the draft. */
export function applyMention(draft: string, node: TaskNodeVM): string {
  const at = trailingMention(draft);
  const head = at ? draft.slice(0, at.start) : draft;
  return `${head}@${mentionName(node)} `;
}
