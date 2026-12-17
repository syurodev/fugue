import { describe, expect, it } from "vitest";
import { ApiFailure, type ExchangeEnvelopeVM } from "../../../../data";
import { failed, IDLE, isRunning, RAW_TEXT_LIMIT, reduceRun, STARTING } from "./sendModel";

const at = (event: ExchangeEnvelopeVM["event"], exchangeId = "ex-1"): ExchangeEnvelopeVM => ({ exchangeId, event });

describe("folding the events of one exchange", () => {
  it("runs from started to closed and keeps the status, the text and the environment it started with", () => {
    let state = reduceRun(STARTING, at({ kind: "started", method: "GET", displayUrl: "https://x/y", envName: "dev", envLabel: "dev" }));
    expect(isRunning(state)).toBe(true);
    state = reduceRun(state, at({ kind: "received", isHead: true, statusCode: 200, statusText: "OK", headers: [], text: "hel", truncated: false }));
    state = reduceRun(state, at({ kind: "received", isHead: false, statusCode: 0, statusText: "", headers: [], text: "lo", truncated: false }));
    state = reduceRun(
      state,
      at({ kind: "closed", statusCode: 200, totalMs: 12, bytesReceived: 5, bodyTruncated: false, insecureTls: false, metadataAddress: false }),
    );
    expect(state).toMatchObject({ phase: "done", exchangeId: "ex-1", envName: "dev", statusCode: 200, statusText: "OK", text: "hello", totalMs: 12 });
    expect(isRunning(state)).toBe(false);
  });

  it("keeps no more text than the bound and says so", () => {
    const big = "x".repeat(RAW_TEXT_LIMIT + 10);
    const state = reduceRun(STARTING, at({ kind: "received", isHead: true, statusCode: 200, statusText: "", headers: [], text: big, truncated: false }));
    expect(state.text).toHaveLength(RAW_TEXT_LIMIT);
    expect(state.truncated).toBe(true);
  });

  it("turns an error event into a failure by its public code, and a canceled one into canceled", () => {
    const timeout = reduceRun(STARTING, at({ kind: "error", code: "apiclient.timeout", phase: "receive" }));
    expect(timeout.phase).toBe("failed");
    expect(timeout.failure?.kind).toBe("timeout");
    const canceled = reduceRun(STARTING, at({ kind: "error", code: "apiclient.canceled", phase: "receive" }));
    expect(canceled.phase).toBe("canceled");
  });

  it("waits for the user on a warning and holds the host's token", () => {
    const prompt = {
      method: "POST",
      displayUrl: "https://x",
      envName: "prod",
      envLabel: "prod",
      warnings: [{ code: "prod_write", canDisable: true }],
      token: "t",
    };
    const state = reduceRun(STARTING, at({ kind: "warning_required", prompt }));
    expect(state.phase).toBe("needs_confirmation");
    expect(state.prompt).toEqual(prompt);
  });

  it("is idle before anything is sent and keeps a failure's kind", () => {
    expect(IDLE.phase).toBe("idle");
    expect(failed(IDLE, new ApiFailure("vault_locked")).failure?.kind).toBe("vault_locked");
  });
});
