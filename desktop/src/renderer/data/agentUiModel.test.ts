import { describe, expect, it, vi } from "vitest";
import {
  AGENT_MAX_DRAFT_BYTES,
  AGENT_MAX_DRAFT_FIELDS,
  AGENT_MAX_PAYLOAD_BYTES,
  AGENT_SCREENS,
  type AgentRequest,
  createAgentReceiver,
  parseAgentRequest,
} from "./agentUiModel";

const NOW = Date.UTC(2026, 11, 13, 9, 30, 0);
const bytes = (value: unknown): Uint8Array => new TextEncoder().encode(typeof value === "string" ? value : JSON.stringify(value));

const wire = (patch: Record<string, unknown> = {}) => ({
  kind: "prefill",
  screen: "ssh.config",
  draft: { host: "bastion.example.internal", port: "22" },
  session_id: "s-1",
  session_label: "Claude #2",
  request_id: "req-1",
  expires_at: new Date(NOW + 30_000).toISOString(),
  ...patch,
});

function receiver() {
  const delivered: AgentRequest[] = [];
  const deliver = vi.fn((request: AgentRequest) => void delivered.push(request));
  return { delivered, deliver, receiver: createAgentReceiver({ now: () => NOW, screens: AGENT_SCREENS, deliver }) };
}

describe("agent ui receiver (UIA-E12, UIA-T03, UIA-T06)", () => {
  it("delivers a well formed request for a known screen", () => {
    const { receiver: r, delivered } = receiver();
    expect(r.accept("ws-1", bytes(wire()))).toBe("delivered");
    expect(delivered).toEqual([
      {
        kind: "prefill",
        workspaceId: "ws-1",
        screen: "ssh.config",
        itemId: "",
        draft: { host: "bastion.example.internal", port: "22" },
        sessionId: "s-1",
        sessionLabel: "Claude #2",
        requestId: "req-1",
        expiresAtMs: NOW + 30_000,
      },
    ]);
  });

  it("drops an expired request, including one that expires this instant", () => {
    const { receiver: r, deliver } = receiver();
    expect(r.accept("ws-1", bytes(wire({ expires_at: new Date(NOW - 1).toISOString() })))).toBe("expired");
    expect(r.accept("ws-1", bytes(wire({ expires_at: new Date(NOW).toISOString(), request_id: "req-2" })))).toBe("expired");
    expect(deliver).not.toHaveBeenCalled();
  });

  it("drops a request id it has already seen, and still accepts a new one", () => {
    const { receiver: r, delivered } = receiver();
    expect(r.accept("ws-1", bytes(wire()))).toBe("delivered");
    expect(r.accept("ws-1", bytes(wire()))).toBe("duplicate");
    expect(r.accept("ws-1", bytes(wire({ request_id: "req-2" })))).toBe("delivered");
    expect(delivered).toHaveLength(2);
  });

  it("drops a screen it cannot show, matching the id exactly", () => {
    const { receiver: r, deliver } = receiver();
    expect(r.accept("ws-1", bytes(wire({ screen: "database.connection" })))).toBe("unknown_screen");
    expect(r.accept("ws-1", bytes(wire({ screen: "SSH.config", request_id: "r2" })))).toBe("unknown_screen");
    expect(r.accept("ws-1", bytes(wire({ screen: "ssh.config ", request_id: "r3" })))).toBe("unknown_screen");
    expect(deliver).not.toHaveBeenCalled();
  });

  it("does not remember the id of a request it dropped", () => {
    const { receiver: r } = receiver();
    expect(r.accept("ws-1", bytes(wire({ screen: "nope" })))).toBe("unknown_screen");
    expect(r.accept("ws-1", bytes(wire()))).toBe("delivered");
  });

  it.each([
    ["not JSON", "{"],
    ["a JSON array", "[]"],
    ["null", "null"],
    ["an empty payload", ""],
    ["a kind that is neither open nor prefill", wire({ kind: "save" })],
    ["a missing screen", wire({ screen: undefined })],
    ["a missing request id", wire({ request_id: "" })],
    ["a missing session id", wire({ session_id: undefined })],
    ["an expiry that is not a time", wire({ expires_at: "tomorrow" })],
    ["a draft that is an array", wire({ draft: ["a"] })],
    ["a draft value that is not text", wire({ draft: { port: 22 } })],
    ["an item id that is not text", wire({ item_id: 7 })],
  ])("drops a malformed request: %s", (_name, body) => {
    const { receiver: r, deliver } = receiver();
    expect(r.accept("ws-1", bytes(body))).toBe("malformed");
    expect(deliver).not.toHaveBeenCalled();
  });

  it("drops a payload or a draft over the caps", () => {
    expect(parseAgentRequest(new Uint8Array(AGENT_MAX_PAYLOAD_BYTES + 1), "w")).toBeNull();
    const many = Object.fromEntries(Array.from({ length: AGENT_MAX_DRAFT_FIELDS + 1 }, (_, i) => [`f${i}`, "x"]));
    expect(parseAgentRequest(bytes(wire({ draft: many })), "w")).toBeNull();
    expect(parseAgentRequest(bytes(wire({ draft: { name: "x".repeat(AGENT_MAX_DRAFT_BYTES + 1) } })), "w")).toBeNull();
    expect(parseAgentRequest(bytes(wire({ draft: { name: "x".repeat(AGENT_MAX_DRAFT_BYTES) } })), "w")).not.toBeNull();
  });

  it("accepts an open request with no draft and an item", () => {
    const request = parseAgentRequest(bytes(wire({ kind: "open", draft: undefined, item_id: "cfg-1" })), "ws-1");
    expect(request).toMatchObject({ kind: "open", itemId: "cfg-1", draft: {} });
  });

  it("forgets the oldest id after remembering the configured number", () => {
    const delivered: string[] = [];
    const r = createAgentReceiver({ now: () => NOW, screens: AGENT_SCREENS, rememberIds: 2, deliver: (req) => void delivered.push(req.requestId) });
    for (const id of ["a", "b", "c"]) r.accept("w", bytes(wire({ request_id: id })));
    expect(r.accept("w", bytes(wire({ request_id: "c" })))).toBe("duplicate");
    // "a" was pushed out, so a repeat of it is treated as new: the memory is bounded on purpose.
    expect(r.accept("w", bytes(wire({ request_id: "a" })))).toBe("delivered");
  });

  it("logs nothing, whatever it drops", () => {
    const spies = [vi.spyOn(console, "log"), vi.spyOn(console, "warn"), vi.spyOn(console, "error"), vi.spyOn(console, "debug")];
    const { receiver: r } = receiver();
    r.accept("ws-1", bytes(wire({ draft: { host: "secret-looking-value" }, expires_at: new Date(NOW - 1).toISOString() })));
    r.accept("ws-1", bytes("{"));
    for (const spy of spies) expect(spy).not.toHaveBeenCalled();
    vi.restoreAllMocks();
  });
});
