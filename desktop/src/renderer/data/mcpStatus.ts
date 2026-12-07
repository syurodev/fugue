import type { McpServerStatusVM } from "./composerTypes";

/** The states a vendor MCP status string collapses to. Anything the host does not know is `unknown`. */
export type McpState = "connected" | "connecting" | "needs-auth" | "failed" | "disabled" | "unknown";

export type McpSection = "connected" | "attention" | "disabled";

export type McpGlyph = "check" | "ring" | "warning" | "cross" | "dash" | "unknown";

export interface McpStateMeta {
  readonly glyph: McpGlyph;
  /** Sentence-case status text shown next to the glyph. */
  readonly label: string;
  readonly section: McpSection;
  /** Lower sorts first inside a section; needs-auth ahead of failed so the quick fix comes first. */
  readonly rank: number;
}

export const MCP_STATE_META: Readonly<Record<McpState, McpStateMeta>> = {
  connected: { glyph: "check", label: "Connected", section: "connected", rank: 0 },
  // Claude reports `pending` while a server starts: working as intended, so it is not a problem to surface.
  connecting: { glyph: "ring", label: "Connecting…", section: "connected", rank: 1 },
  "needs-auth": { glyph: "warning", label: "Sign-in required", section: "attention", rank: 0 },
  failed: { glyph: "cross", label: "Couldn't connect", section: "attention", rank: 1 },
  unknown: { glyph: "unknown", label: "Status unknown", section: "attention", rank: 2 },
  disabled: { glyph: "dash", label: "Disabled", section: "disabled", rank: 0 },
};

/** Sections in display order: working servers first, then the ones that need the user, then the off ones. */
export const MCP_SECTION_ORDER: readonly McpSection[] = ["connected", "attention", "disabled"];

export const MCP_SECTION_TITLE: Readonly<Record<McpSection, string>> = {
  connected: "Connected",
  attention: "Needs attention",
  disabled: "Disabled",
};

/** Maps the vendor's spelling (`needs-auth` / `needs_auth`, `failed` / `error`, any case) to a state. */
export function mcpStateOf(status: string): McpState {
  const s = status.trim().toLowerCase().replaceAll("_", "-");
  if (s === "connected") return "connected";
  if (s === "pending") return "connecting";
  if (s === "needs-auth") return "needs-auth";
  if (s === "failed" || s === "error") return "failed";
  if (s === "disabled") return "disabled";
  return "unknown";
}

export interface McpServerEntry {
  readonly name: string;
  readonly state: McpState;
}

export interface McpGroups {
  readonly connected: readonly McpServerEntry[];
  readonly attention: readonly McpServerEntry[];
  readonly disabled: readonly McpServerEntry[];
}

function byRankThenName(a: McpServerEntry, b: McpServerEntry): number {
  const rank = MCP_STATE_META[a.state].rank - MCP_STATE_META[b.state].rank;
  return rank !== 0 ? rank : a.name.localeCompare(b.name, undefined, { sensitivity: "base", numeric: true });
}

/** Groups servers by section, sorted inside each; `filter` keeps names that contain it (case-insensitive). */
export function groupMcpServers(servers: readonly McpServerStatusVM[], filter = ""): McpGroups {
  const needle = filter.trim().toLowerCase();
  const out: Record<McpSection, McpServerEntry[]> = { connected: [], attention: [], disabled: [] };
  for (const s of servers) {
    if (needle !== "" && !s.name.toLowerCase().includes(needle)) continue;
    const state = mcpStateOf(s.status);
    out[MCP_STATE_META[state].section].push({ name: s.name, state });
  }
  for (const list of Object.values(out)) list.sort(byRankThenName);
  return out;
}

export interface McpSummary {
  readonly total: number;
  readonly connected: number;
  readonly connecting: number;
  readonly attention: number;
}

export function summarizeMcp(servers: readonly McpServerStatusVM[]): McpSummary {
  let connected = 0;
  let connecting = 0;
  let attention = 0;
  for (const s of servers) {
    const state = mcpStateOf(s.status);
    if (state === "connected") connected++;
    else if (state === "connecting") connecting++;
    else if (MCP_STATE_META[state].section === "attention") attention++;
  }
  return { total: servers.length, connected, connecting, attention };
}

/** "6 of 26 connected, 2 need attention": the chip's tooltip and accessible description. */
export function describeMcpSummary(s: McpSummary): string {
  let text = `${s.connected} of ${s.total} connected`;
  if (s.connecting > 0) text += `, ${s.connecting} connecting`;
  if (s.attention > 0) text += `, ${s.attention} ${s.attention === 1 ? "needs" : "need"} attention`;
  return text;
}
