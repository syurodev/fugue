// What the desktop accepts from the `ui:<workspace_id>` topic (agent-ui §6, FUG-303). Everything in a request is
// untrusted: the receiver checks its shape and size, drops what is expired, repeated or for a screen this window
// cannot show, and hands the rest on. It never logs a value, and it never calls the host: a request opens a screen
// and fills a form, and nothing else (UIA-01, UIA-10).

/** The screens this window can open for an agent, and the slot each opens in. The host registry stays the authority on fields. */
export interface AgentScreenDef {
  readonly screen: string;
  /** The slot kind that shows the screen. */
  readonly slot: "ssh" | "vault" | "database";
  readonly title: string;
}

export const AGENT_SCREENS: readonly AgentScreenDef[] = [
  { screen: "ssh.config", slot: "ssh", title: "SSH configurations" },
  { screen: "secrets.list", slot: "vault", title: "Vault & Secrets" },
  { screen: "database.connection", slot: "database", title: "Database" },
];

export type AgentRequestKind = "open" | "prefill";

export interface AgentRequest {
  readonly kind: AgentRequestKind;
  readonly workspaceId: string;
  readonly screen: string;
  /** The saved item the screen opens on, or "". */
  readonly itemId: string;
  /** Field name to value, as text. Never a secret: the host refuses those before they get here. */
  readonly draft: Readonly<Record<string, string>>;
  readonly sessionId: string;
  /** Built by the host from the vendor and the session number. Shown as text only, cut and made visible. */
  readonly sessionLabel: string;
  readonly requestId: string;
  readonly expiresAtMs: number;
}

/** The host's caps (agent-ui §9), repeated so a hostile or broken sender cannot cost the renderer more. */
export const AGENT_MAX_PAYLOAD_BYTES = 32 * 1024;
export const AGENT_MAX_DRAFT_FIELDS = 32;
export const AGENT_MAX_DRAFT_BYTES = 8 * 1024;
export const AGENT_MAX_ITEM_ID_BYTES = 256;
const MAX_NAME_BYTES = 128;

const text = new TextDecoder();
const encoder = new TextEncoder();
const byteLength = (value: string): number => encoder.encode(value).byteLength;

function str(value: unknown, maxBytes: number, required: boolean): string | null {
  if (value === undefined && !required) return "";
  if (typeof value !== "string" || (required && value === "") || byteLength(value) > maxBytes) return null;
  return value;
}

/** The request in a payload, or null when it is not well formed. Unknown properties are ignored. */
export function parseAgentRequest(bytes: Uint8Array, workspaceId: string): AgentRequest | null {
  if (bytes.byteLength === 0 || bytes.byteLength > AGENT_MAX_PAYLOAD_BYTES) return null;
  let wire: unknown;
  try {
    wire = JSON.parse(text.decode(bytes));
  } catch {
    return null;
  }
  if (typeof wire !== "object" || wire === null || Array.isArray(wire)) return null;
  const w = wire as Record<string, unknown>;
  if (w.kind !== "open" && w.kind !== "prefill") return null;
  const screen = str(w.screen, MAX_NAME_BYTES, true);
  const itemId = str(w.item_id, AGENT_MAX_ITEM_ID_BYTES, false);
  const sessionId = str(w.session_id, MAX_NAME_BYTES, true);
  const requestId = str(w.request_id, MAX_NAME_BYTES, true);
  const label = str(w.session_label, 1024, false);
  const expiresAtMs = typeof w.expires_at === "string" ? Date.parse(w.expires_at) : Number.NaN;
  if (screen === null || itemId === null || sessionId === null || requestId === null || label === null || Number.isNaN(expiresAtMs)) return null;
  const draft = parseDraft(w.draft);
  if (draft === null) return null;
  return { kind: w.kind, workspaceId, screen, itemId, draft, sessionId, sessionLabel: label, requestId, expiresAtMs };
}

function parseDraft(value: unknown): Readonly<Record<string, string>> | null {
  if (value === undefined || value === null) return {};
  if (typeof value !== "object" || Array.isArray(value)) return null;
  const entries = Object.entries(value);
  if (entries.length > AGENT_MAX_DRAFT_FIELDS) return null;
  const out: Record<string, string> = {};
  let total = 0;
  for (const [name, field] of entries) {
    if (typeof field !== "string" || byteLength(name) > MAX_NAME_BYTES) return null;
    total += byteLength(field);
    if (total > AGENT_MAX_DRAFT_BYTES) return null;
    out[name] = field;
  }
  return out;
}

export type AcceptResult = "delivered" | "malformed" | "expired" | "unknown_screen" | "duplicate" | "not_claimed";

export interface AgentReceiverOptions {
  /** The clock. Injected, so a test never waits. */
  readonly now: () => number;
  readonly screens: readonly AgentScreenDef[];
  /** Called with a request that passed every check. */
  readonly deliver: (request: AgentRequest, def: AgentScreenDef) => void;
  /**
   * Asks the main process whether this window handles the request: only the most recently focused window does, and only
   * one window takes a request id (UIA-17). Fails closed: a window that cannot ask handles nothing.
   */
  readonly claim: (requestId: string) => Promise<boolean>;
  /** How many request ids are remembered to refuse a repeat. */
  readonly rememberIds?: number;
}

export interface AgentReceiver {
  accept(workspaceId: string, payload: Uint8Array): Promise<AcceptResult>;
}

/** Filters what the topic delivers. A refusal is silent: the agent is told `delivered` by the host and gets no ack (agent-ui §6). */
export function createAgentReceiver({ now, screens, deliver, claim, rememberIds = 256 }: AgentReceiverOptions): AgentReceiver {
  const byScreen = new Map(screens.map((def) => [def.screen, def]));
  const seen = new Set<string>();
  return {
    async accept(workspaceId, payload) {
      const request = parseAgentRequest(payload, workspaceId);
      if (!request) return "malformed";
      if (request.expiresAtMs <= now()) return "expired";
      const def = byScreen.get(request.screen);
      if (!def) return "unknown_screen";
      if (seen.has(request.requestId)) return "duplicate";
      seen.add(request.requestId);
      if (seen.size > rememberIds) {
        const oldest = seen.values().next().value;
        if (oldest !== undefined) seen.delete(oldest);
      }
      // The claim is a round trip, so the request may have run out by the time it is granted.
      if (!(await claim(request.requestId).catch(() => false))) return "not_claimed";
      if (request.expiresAtMs <= now()) return "expired";
      deliver(request, def);
      return "delivered";
    },
  };
}
