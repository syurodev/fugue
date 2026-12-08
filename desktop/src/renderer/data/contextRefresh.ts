// When the context window read is stale. Each read is a control request to the vendor, so it runs on
// three discrete events only, never on a timer and never per streamed token: a turn of the session
// ends, a compaction notice arrives, or the model changes (the window size changes with it).
// Pure, so the table is testable without a DOM.

/** The states in which a turn is still going; the pill is stale only once the session leaves them. */
const TURN_STATES: ReadonlySet<string> = new Set(["running", "awaiting_approval"]);

export interface ContextSignals {
  /** The session state; empty while it is unknown. */
  readonly state: string;
  readonly model: string;
  /** How many compaction notices the transcript holds. */
  readonly compactions: number;
}

export type ContextRefreshReason = "turn-end" | "compaction" | "model";

/** Why the usage must be read again after `prev`, or undefined. The first signals seen never refresh: the query reads on mount. */
export function contextRefreshReason(prev: ContextSignals | undefined, next: ContextSignals): ContextRefreshReason | undefined {
  if (!prev) return undefined;
  if (TURN_STATES.has(prev.state) && !TURN_STATES.has(next.state) && next.state !== "") return "turn-end";
  if (next.compactions > prev.compactions) return "compaction";
  if (next.model !== prev.model && prev.model !== "" && next.model !== "") return "model";
  return undefined;
}

/** Runs `read` for a request unless one is already in flight: a burst of events costs one vendor call. */
export function createRefreshCoalescer(read: () => Promise<unknown>): () => void {
  let inFlight = false;
  return () => {
    if (inFlight) return;
    inFlight = true;
    void read()
      .catch(() => undefined)
      .finally(() => {
        inFlight = false;
      });
  };
}
