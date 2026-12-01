import { type PortResponse, WIRE_CODES, type WireCode } from "../../shared/protocol";

/** Shape check for a message from the hostlink end of the port. */
export function parsePortResponse(raw: unknown): PortResponse | null {
  if (typeof raw !== "object" || raw === null) return null;
  const m = raw as Record<string, unknown>;
  if (typeof m.id !== "number") return null;
  switch (m.t) {
    case "head":
      return typeof m.status === "number" ? { t: "head", id: m.id, status: m.status } : null;
    case "data":
      return m.buf instanceof Uint8Array ? { t: "data", id: m.id, buf: m.buf } : null;
    case "end":
      return { t: "end", id: m.id };
    case "error":
      if (typeof m.message !== "string" || typeof m.code !== "string") return null;
      return { t: "error", id: m.id, code: (WIRE_CODES as readonly string[]).includes(m.code) ? (m.code as WireCode) : "unknown", message: m.message };
    default:
      return null;
  }
}
