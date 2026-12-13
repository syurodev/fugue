import { describe, expect, it } from "vitest";
import { DbFailure, type RunOutcomeVM } from "../../../data";
import { cell, context, failed, flush, item, OPEN, ok, result, type Script, setup } from "./runnerFake";

describe("running a file's SQL", () => {
  it("opens the session on the first run, once, and shows the result as a tab", async () => {
    const { fake, runner } = setup(() => ok(result()));
    await runner.run(item("SELECT 1"));
    await runner.run(item("SELECT 2"));
    expect(fake.opened).toEqual(["s-1:db-prod"]);
    expect(fake.runs.map((r) => r.sql)).toEqual(["SELECT 1", "SELECT 2"]);
    const snap = runner.getSnapshot();
    expect(snap.tabs.tabs).toHaveLength(1);
    expect(snap.tabs.tabs[0]?.title).toBe("Result 1");
    expect(snap.phase).toBe("idle");
    expect(snap.runs).toBe(2);
  });

  it("sends a result's offsets as places in the file, not in the statement", async () => {
    const { runner } = setup(() => ok(result({ start: 0, end: 8 })));
    await runner.run(item("SELECT 1", 42));
    const tab = runner.getSnapshot().tabs.tabs[0];
    expect([tab?.result.start, tab?.result.end]).toEqual([42, 50]);
  });

  it("names each result set of a statement as a tab, and a failed one Error", async () => {
    const { runner } = setup(() => ok(result({ index: 0 }), result({ index: 1 }), failed("boom", 3, { index: 2 })));
    await runner.run(item("CALL p()"));
    expect(runner.getSnapshot().tabs.tabs.map((t) => t.title)).toEqual(["Result 1", "Result 2", "Error"]);
  });

  it("closes the session when the file is disposed, and a second dispose does nothing more", async () => {
    const { fake, runner } = setup(() => ok(result()));
    await runner.run(item("SELECT 1"));
    await runner.dispose();
    await runner.dispose();
    expect(fake.closed).toEqual([{ sessionId: "s-1", workspaceId: "ws" }]);
    await runner.run(item("SELECT 1"));
    expect(fake.runs).toHaveLength(1);
  });

  it("only one run at a time: a second Run while one is in flight does nothing", async () => {
    let release: (o: RunOutcomeVM) => void = () => undefined;
    const { fake, runner } = setup(() => new Promise<RunOutcomeVM>((resolve) => (release = resolve)));
    const first = runner.run(item("SELECT 1"));
    await flush();
    expect(runner.getSnapshot().phase).toBe("running");
    await runner.run(item("SELECT 2"));
    expect(fake.runs).toHaveLength(1);
    release(ok(result()));
    await first;
    expect(runner.getSnapshot().phase).toBe("idle");
  });

  it("selects the chosen schema once per session with the engine's own statement, and says when that failed", async () => {
    const { fake, runner } = setup((r) => (r.sql.startsWith("SET") ? ok(failed("no such schema")) : ok(result())), { schema: "audit" });
    await runner.run(item("SELECT 1"));
    expect(fake.runs.map((r) => r.sql)).toEqual(['SET search_path TO "audit"', "SELECT 1"]);
    expect(fake.runs.every((r) => !r.acknowledged)).toBe(true);
    expect(runner.getSnapshot().schemaNotice).toBe("no such schema");
    await runner.run(item("SELECT 2"));
    expect(fake.runs.filter((r) => r.sql.startsWith("SET"))).toHaveLength(2);
  });

  it("a host refusal that no tab shows (the server is unreachable) is kept for the panel", async () => {
    const { fake, runner } = setup(() => ok(result()));
    fake.openError = new DbFailure("unreachable");
    await runner.run(item("SELECT 1"));
    expect(runner.getSnapshot().failure?.kind).toBe("unreachable");
    expect(runner.getSnapshot().phase).toBe("idle");
    fake.openError = null;
    await runner.run(item("SELECT 1"));
    expect(runner.getSnapshot().failure).toBeNull();
    expect(runner.getSnapshot().tabs.tabs).toHaveLength(1);
  });
});

describe("pinned tabs across runs", () => {
  it("a new run replaces the tabs that are not pinned and keeps the pinned one", async () => {
    const { runner } = setup(() => ok(result()));
    await runner.run(item("SELECT 1"));
    const first = runner.getSnapshot().tabs.tabs[0]?.id ?? "";
    runner.pin(first);
    await runner.run(item("SELECT 2"));
    const tabs = runner.getSnapshot().tabs.tabs;
    expect(tabs).toHaveLength(2);
    expect(tabs[0]).toMatchObject({ id: first, pinned: true, pageable: false });
    expect(tabs[1]?.pinned).toBe(false);
    await runner.run(item("SELECT 3"));
    expect(runner.getSnapshot().tabs.tabs.map((t) => t.id)).toHaveLength(2);
    expect(runner.getSnapshot().tabs.tabs[0]?.id).toBe(first);
  });

  it("Run All makes its tabs together: the first statement replaces, the others add", async () => {
    const { runner } = setup((r) => ok(result({ rows: [[{ ...cell, text: r.sql }]] })));
    await runner.run(item("SELECT 0"));
    await runner.runAll([item("SELECT 1"), item("SELECT 2", 9), item("SELECT 3", 18)]);
    expect(runner.getSnapshot().tabs.tabs.map((t) => t.sql)).toEqual(["SELECT 1", "SELECT 2", "SELECT 3"]);
  });
});

describe("the statement of each result", () => {
  it("is the statement that made it, not the whole selection, so Export reads exactly that one", async () => {
    const { runner } = setup(() => ok(result({ index: 0, start: 0, end: 8 }), result({ index: 1, start: 10, end: 18 })));
    await runner.run(item("SELECT 1; SELECT 2", 40));
    expect(runner.getSnapshot().tabs.tabs.map((t) => t.sql)).toEqual(["SELECT 1", "SELECT 2"]);
  });

  it("is empty when the host's offsets do not say where it is, so Export is off", async () => {
    const { runner } = setup(() => ok(result({ start: 5, end: 5 }), result({ index: 1, start: 0, end: 999 })));
    await runner.run(item("SELECT 1"));
    expect(runner.getSnapshot().tabs.tabs.map((t) => t.sql)).toEqual(["", ""]);
  });
});

describe("an error and the jump to it", () => {
  it("shows the server's error as a tab and asks the editor to jump to the reported position, inside the statement", async () => {
    const { runner } = setup(() => ok(failed("syntax error", 9, { start: 0, end: 20 })), { docText: () => "-- c\nSELECT * FROM missing_table" });
    await runner.run(item("SELECT * FROM missing_table", 5));
    const snap = runner.getSnapshot();
    expect(snap.tabs.tabs[0]?.result.error?.message).toBe("syntax error");
    expect(snap.jump).toEqual({ offset: 5 + 8, nonce: 1 });
  });

  it("clamps a position that is past the statement and never jumps outside the file", async () => {
    const { runner } = setup(() => ok(failed("x", 9999, { start: 0, end: 5 })), { docText: () => "short" });
    await runner.run(item("short"));
    expect(runner.getSnapshot().jump?.offset).toBe(5);
  });

  it("does not jump when the server gave no position, and jumps again for the same place on a later run", async () => {
    let position = 0;
    const { runner } = setup(() => ok(failed("x", position, { start: 0, end: 8 })), { docText: () => "SELECT 1" });
    await runner.run(item("SELECT 1"));
    expect(runner.getSnapshot().jump).toBeNull();
    position = 3;
    await runner.run(item("SELECT 1"));
    await runner.run(item("SELECT 1"));
    expect(runner.getSnapshot().jump).toEqual({ offset: 2, nonce: 2 });
  });
});

describe("Run All and its Continue or Stop", () => {
  const failing: Script = (r) => ok(r.sql === "BAD" ? failed("it failed", 0) : result());

  it("runs the statements one by one, in order, as separate requests", async () => {
    const { fake, runner } = setup(failing);
    await runner.runAll([item("SELECT 1"), item("SELECT 2", 9)]);
    expect(fake.runs.map((r) => r.sql)).toEqual(["SELECT 1", "SELECT 2"]);
    expect(runner.getSnapshot().stop).toBeNull();
  });

  it("asks Continue or Stop after an error, and Continue runs the rest", async () => {
    const { fake, runner } = setup(failing);
    const done = runner.runAll([item("SELECT 1"), item("BAD", 9), item("SELECT 3", 13)]);
    await flush();
    expect(runner.getSnapshot().stop).toEqual({ message: "it failed", remaining: 1 });
    expect(runner.getSnapshot().phase).toBe("idle");
    runner.answerStop(true);
    await done;
    expect(fake.runs.map((r) => r.sql)).toEqual(["SELECT 1", "BAD", "SELECT 3"]);
    expect(runner.getSnapshot().tabs.tabs.map((t) => t.title)).toEqual(["Result 1", "Error", "Result 1"]);
  });

  it("Stop ends the run at the error", async () => {
    const { fake, runner } = setup(failing);
    const done = runner.runAll([item("BAD"), item("SELECT 2", 4)]);
    await flush();
    runner.answerStop(false);
    await done;
    expect(fake.runs.map((r) => r.sql)).toEqual(["BAD"]);
    expect(runner.getSnapshot().stop).toBeNull();
  });

  it("an error in the last statement ends the run without a question", async () => {
    const { runner } = setup(failing);
    await runner.runAll([item("SELECT 1"), item("BAD", 9)]);
    expect(runner.getSnapshot().stop).toBeNull();
    expect(runner.getSnapshot().phase).toBe("idle");
  });

  it("Run is off while the question waits, and Stop answers it", async () => {
    const { fake, runner } = setup(failing);
    const done = runner.runAll([item("BAD"), item("SELECT 2", 4)]);
    await flush();
    await runner.run(item("SELECT 9"));
    expect(fake.runs).toHaveLength(1);
    await runner.stop();
    await done;
    expect(runner.getSnapshot().stop).toBeNull();
  });

  it("Stop cancels the statement that runs on the host", async () => {
    let release: (o: RunOutcomeVM) => void = () => undefined;
    const { fake, runner } = setup(() => new Promise<RunOutcomeVM>((resolve) => (release = resolve)));
    const done = runner.run(item("SELECT pg_sleep(60)"));
    await flush();
    await runner.stop();
    expect(fake.cancels).toBe(1);
    release(ok(failed("canceling statement due to user request", 0)));
    await done;
  });
});

describe("the transaction across runs", () => {
  it("BEGIN leaves a transaction open across runs; Commit and Rollback end it by the host's word", async () => {
    const { fake, runner } = setup((r) => {
      if (r.sql === "BEGIN") fake.tx = OPEN;
      return ok(result({ kind: "unknown", columns: [], rows: [] }));
    });
    await runner.run(item("BEGIN"));
    expect(runner.getSnapshot().tx.state.open).toBe(true);
    expect(runner.holdsTransaction).toBe(true);
    await runner.run(item("INSERT INTO t VALUES (1)"));
    expect(runner.getSnapshot().tx.state.open).toBe(true);
    await runner.commit();
    expect(fake.commits).toBe(1);
    expect(runner.getSnapshot().tx.state.open).toBe(false);
    expect(runner.holdsTransaction).toBe(false);
    fake.tx = OPEN;
    await runner.run(item("SELECT 1"));
    await runner.rollback();
    expect(fake.rollbacks).toBe(1);
    expect(runner.holdsTransaction).toBe(false);
  });

  it("a failed transaction is held until it is rolled back", async () => {
    const { fake, runner } = setup(() => {
      fake.tx = { open: true, failed: true, running: false };
      return ok(failed("current transaction is aborted", 0));
    });
    await runner.run(item("SELECT 1"));
    expect(runner.getSnapshot().tx.state.failed).toBe(true);
    expect(runner.holdsTransaction).toBe(true);
    await runner.rollback();
    expect(runner.holdsTransaction).toBe(false);
  });

  it("closing the file ends the session, which the host rolls back, and a lost session is said once", async () => {
    const { fake, runner } = setup(() => ok(result()));
    fake.tx = OPEN;
    await runner.run(item("SELECT 1"));
    fake.txError = new DbFailure("session_gone");
    await runner.run(item("SELECT 1"));
    expect(runner.getSnapshot().tx.lost).toBe(true);
    expect(runner.getSnapshot().tx.state.open).toBe(false);
    expect(runner.getSnapshot().sessionId).toBe("");
    runner.seenLost();
    expect(runner.getSnapshot().tx.lost).toBe(false);
  });

  it("another connection ends the session; the next run opens a new one", async () => {
    const { fake, runner } = setup(() => ok(result()));
    await runner.run(item("SELECT 1"));
    runner.setContext(context({ connectionId: "db-dev", connection: "Local", label: "dev" }));
    await flush();
    expect(fake.closed).toHaveLength(1);
    await runner.run(item("SELECT 1"));
    expect(fake.opened).toEqual(["s-1:db-prod", "s-2:db-dev"]);
  });

  it("Commit and Rollback do nothing while a statement runs or before a session exists", async () => {
    let release: (o: RunOutcomeVM) => void = () => undefined;
    const { fake, runner } = setup(() => new Promise<RunOutcomeVM>((resolve) => (release = resolve)));
    await runner.commit();
    const run = runner.run(item("SELECT 1"));
    await flush();
    await runner.commit();
    await runner.rollback();
    expect(fake.commits + fake.rollbacks).toBe(0);
    release(ok(result()));
    await run;
  });
});
