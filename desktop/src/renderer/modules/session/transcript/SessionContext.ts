import { createContext, useContext } from "react";

export interface SessionTranscriptContext {
  readonly sessionId: string;
  /** Opens the approvals inbox beside this slot. */
  readonly openInbox: () => void;
}

export const SessionContext = createContext<SessionTranscriptContext | null>(null);

export function useSessionContext(): SessionTranscriptContext {
  const ctx = useContext(SessionContext);
  if (!ctx) throw new Error("transcript rows render inside a SessionContext");
  return ctx;
}
