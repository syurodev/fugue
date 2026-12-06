import { createContext, useContext } from "react";

export interface SessionTranscriptContext {
  readonly sessionId: string;
  /** The vendor of this session (`claude`, `codex`, ...), empty when the session is not known yet. */
  readonly vendor: string;
  /** The workspace and root the session runs in, empty when the session is not known yet; local images are read against them. */
  readonly workspaceId: string;
  readonly rootName: string;
  /** Opens the approvals inbox beside this slot. */
  readonly openInbox: () => void;
  /** The thinking tokens of the running turn, shown beside the row with this key (the last reasoning or work row). */
  readonly liveTokens: { readonly rowKey: string; readonly label: string } | null;
  /** Live nested-work tally for a running Task tool call. */
  readonly subagentActivity?: { readonly parentItemId: string; readonly events: number } | null;
  /** True when the vendor supports stopping/backgrounding running tasks and cancelling queued prompts. */
  readonly backgroundTaskControl?: boolean;
}

export const SessionContext = createContext<SessionTranscriptContext | null>(null);

export function useSessionContext(): SessionTranscriptContext {
  const ctx = useContext(SessionContext);
  if (!ctx) throw new Error("transcript rows render inside a SessionContext");
  return ctx;
}

/** The session context, or null outside a transcript (markdown shown on its own). */
export function useOptionalSessionContext(): SessionTranscriptContext | null {
  return useContext(SessionContext);
}

/** The thinking-token label for this row when it is the one the live turn points at, else empty. */
export function useLiveTokens(rowKey: string): string {
  const ctx = useContext(SessionContext);
  return ctx?.liveTokens?.rowKey === rowKey ? ctx.liveTokens.label : "";
}
