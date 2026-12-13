import { describe, expect, it } from "vitest";
import { canCommit, canRollback, holdsTransaction, NO_TX, txIndicator, txReduce } from "./txMachine";

const open = { open: true, failed: false, running: false };

describe("the transaction state machine", () => {
  it("starts with no transaction, nothing to commit and nothing to hold", () => {
    expect(txIndicator(NO_TX)).toBe("none");
    expect(canCommit(NO_TX)).toBe(false);
    expect(canRollback(NO_TX)).toBe(false);
    expect(holdsTransaction(NO_TX)).toBe(false);
  });

  it("follows what the host says: open after BEGIN, closed after a commit or a rollback", () => {
    let v = txReduce(NO_TX, { type: "synced", state: open });
    expect(txIndicator(v)).toBe("open");
    expect(canCommit(v)).toBe(true);
    expect(canRollback(v)).toBe(true);
    expect(holdsTransaction(v)).toBe(true);
    v = txReduce(v, { type: "synced", state: { open: false, failed: false, running: false } });
    expect(txIndicator(v)).toBe("none");
    expect(holdsTransaction(v)).toBe(false);
  });

  it("offers neither Commit nor Rollback while a statement runs, but still holds the transaction", () => {
    const running = txReduce(txReduce(NO_TX, { type: "synced", state: open }), { type: "run_started" });
    expect(running.state.running).toBe(true);
    expect(canCommit(running)).toBe(false);
    expect(canRollback(running)).toBe(false);
    expect(holdsTransaction(running)).toBe(true);
    expect(txIndicator(running)).toBe("open");
  });

  it("a failed transaction can be rolled back and never committed", () => {
    const failed = txReduce(NO_TX, { type: "synced", state: { open: true, failed: true, running: false } });
    expect(txIndicator(failed)).toBe("failed");
    expect(canCommit(failed)).toBe(false);
    expect(canRollback(failed)).toBe(true);
    expect(holdsTransaction(failed)).toBe(true);
  });

  it("losing the session with a transaction open says so, once, and clears the indicator", () => {
    const lost = txReduce(txReduce(NO_TX, { type: "synced", state: open }), { type: "session_gone" });
    expect(lost.lost).toBe(true);
    expect(txIndicator(lost)).toBe("none");
    expect(txReduce(lost, { type: "lost_seen" }).lost).toBe(false);
    expect(txReduce(txReduce(lost, { type: "lost_seen" }), { type: "session_gone" }).lost).toBe(false);
  });

  it("losing a session that held no transaction loses nothing", () => {
    expect(txReduce(NO_TX, { type: "session_gone" }).lost).toBe(false);
  });

  it("a fresh answer from the host clears an old loss", () => {
    const lost = txReduce(txReduce(NO_TX, { type: "synced", state: open }), { type: "session_gone" });
    expect(txReduce(lost, { type: "synced", state: open }).lost).toBe(false);
  });
});
