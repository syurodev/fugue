// The state of one send, folded from the events of the stream (FUG-352). The placeholder response pane shows this: the status line and the
// raw text, nothing more. The text is kept to a bound, so a large body never grows the renderer without end.

import { ApiFailure, type ApiHeaderVM, type ApiWarnPromptVM, type ExchangeEnvelopeVM, failureOfCode } from "../../../../data";

/** The most text of a response the placeholder keeps. The full pane (S1f) reads the body its own way. */
export const RAW_TEXT_LIMIT = 64 * 1024;

export type RunPhase = "idle" | "starting" | "running" | "done" | "failed" | "canceled" | "needs_confirmation";

export interface RunState {
  readonly phase: RunPhase;
  readonly exchangeId: string;
  /** The environment the exchange started with: a change of the active one afterwards does not touch it. */
  readonly envName: string;
  readonly envLabel: string;
  readonly method: string;
  readonly displayUrl: string;
  readonly statusCode: number;
  readonly statusText: string;
  readonly headers: readonly ApiHeaderVM[];
  readonly text: string;
  readonly truncated: boolean;
  readonly totalMs: number;
  readonly bytesReceived: number;
  readonly insecureTls: boolean;
  readonly failure: ApiFailure | null;
  readonly prompt: ApiWarnPromptVM | null;
}

export const IDLE: RunState = {
  phase: "idle",
  exchangeId: "",
  envName: "",
  envLabel: "",
  method: "",
  displayUrl: "",
  statusCode: 0,
  statusText: "",
  headers: [],
  text: "",
  truncated: false,
  totalMs: 0,
  bytesReceived: 0,
  insecureTls: false,
  failure: null,
  prompt: null,
};

export const STARTING: RunState = { ...IDLE, phase: "starting" };

export const isRunning = (state: RunState): boolean => state.phase === "starting" || state.phase === "running";

export function failed(state: RunState, failure: ApiFailure): RunState {
  return { ...state, phase: failure.kind === "canceled" ? "canceled" : "failed", failure, prompt: null };
}

/** Folds one event into the state. */
export function reduceRun(state: RunState, { exchangeId, event }: ExchangeEnvelopeVM): RunState {
  const base = exchangeId === "" ? state : { ...state, exchangeId };
  switch (event.kind) {
    case "started":
      return { ...base, phase: "running", method: event.method, displayUrl: event.displayUrl, envName: event.envName, envLabel: event.envLabel };
    case "connected":
      return { ...base, insecureTls: event.insecureTls };
    case "sent":
      return base;
    case "received": {
      const room = Math.max(0, RAW_TEXT_LIMIT - base.text.length);
      return {
        ...base,
        statusCode: event.isHead ? event.statusCode : base.statusCode,
        statusText: event.isHead ? event.statusText : base.statusText,
        headers: event.isHead ? event.headers : base.headers,
        text: base.text + event.text.slice(0, room),
        truncated: base.truncated || event.truncated || event.text.length > room,
      };
    }
    case "closed":
      return {
        ...base,
        phase: "done",
        statusCode: event.statusCode || base.statusCode,
        totalMs: event.totalMs,
        bytesReceived: event.bytesReceived,
        truncated: base.truncated || event.bodyTruncated,
        insecureTls: base.insecureTls || event.insecureTls,
      };
    case "error":
      return failed(base, failureOfCode(event.code));
    case "warning":
      return base;
    case "warning_required":
      return { ...base, phase: "needs_confirmation", prompt: event.prompt };
  }
}

export function isFailure(error: unknown): error is ApiFailure {
  return error instanceof ApiFailure;
}
