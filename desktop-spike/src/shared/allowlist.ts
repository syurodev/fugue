// Allowlist of Connect procedures the renderer may reach. Enforced in the
// proxy (main process for A, utility process for B), never trusted to the
// renderer. Hello is done by the proxy itself with a fixed client kind; the
// renderer cannot send it. Shutdown and AcquireHeavySlot are not listed.
export type Kind = "unary" | "stream";
export interface Rule {
  kind: Kind;
  maxRequestBytes: number;
}

export const ALLOWED: ReadonlyMap<string, Rule> = new Map<string, Rule>([
  ["/fugue.host.v1.HostService/Subscribe", { kind: "stream", maxRequestBytes: 1024 }],
  ["/fugue.transcript.v1.TranscriptService/TranscriptPage", { kind: "unary", maxRequestBytes: 4096 }],
  ["/fugue.transcript.v1.TranscriptService/TranscriptItem", { kind: "unary", maxRequestBytes: 4096 }],
  ["/fugue.workspace.v1.WorkspaceService/ReadWorkspaceFile", { kind: "unary", maxRequestBytes: 4096 }],
  ["/fugue.workspace.v1.WorkspaceService/ListWorkspaceDir", { kind: "unary", maxRequestBytes: 4096 }],
]);

export const MAX_CONCURRENT_STREAMS = 64;

/** Returns null when allowed, otherwise a short reason. */
export function checkRequest(path: unknown, kind: unknown, bodyLen: number): string | null {
  if (typeof path !== "string") return "path";
  const rule = ALLOWED.get(path);
  if (!rule) return "not_allowlisted";
  if (rule.kind !== kind) return "kind_mismatch";
  if (bodyLen > rule.maxRequestBytes) return "request_too_large";
  return null;
}
