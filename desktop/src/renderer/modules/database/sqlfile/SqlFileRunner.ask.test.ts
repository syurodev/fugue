import { describe, expect, it } from "vitest";
import { DbFailure, type RunRequest } from "../../../data";
import { cell, context, item, NONE, ok, result, type Script, setup } from "./runnerFake";

describe("the prod warning", () => {
  const guard: Script = (request) => {
    if (!request.acknowledged && /^(UPDATE|DELETE)/.test(request.sql))
      throw new DbFailure("warning_required", "database.warning_required", ["write", "no_where"]);
    return ok(result({ kind: "write", columns: [], rows: [], rowsAffected: 1 }));
  };

  it("stops at the host's refusal, shows the statement and why, and runs nothing until the user confirms", async () => {
    const { fake, runner } = setup(guard);
    await runner.run(item("UPDATE t SET a = 1", 10));
    const snap = runner.getSnapshot();
    expect(snap.ask).toEqual({ sql: "UPDATE t SET a = 1", offset: 10, reasons: ["write", "no_where"], connection: "Orders (RDS)", label: "prod" });
    expect(fake.runs).toHaveLength(1);
    expect(fake.runs[0]?.acknowledged).toBe(false);
    expect(snap.phase).toBe("idle");
    // Nothing else runs while the dialog waits.
    await runner.run(item("SELECT 1"));
    expect(fake.runs).toHaveLength(1);
  });

  it("Run anyway sends the same statement again with the acknowledgment, for that send only", async () => {
    const { fake, runner } = setup(guard);
    await runner.run(item("UPDATE t SET a = 1"));
    await runner.acknowledge();
    expect(fake.runs.map((r) => [r.sql, r.acknowledged])).toEqual([
      ["UPDATE t SET a = 1", false],
      ["UPDATE t SET a = 1", true],
    ]);
    expect(runner.getSnapshot().ask).toBeNull();
    expect(runner.getSnapshot().tabs.tabs).toHaveLength(1);
    // The next write asks again: the acknowledgment was never kept.
    await runner.run(item("DELETE FROM t"));
    expect(fake.runs.at(-1)).toMatchObject({ sql: "DELETE FROM t", acknowledged: false });
    expect(runner.getSnapshot().ask?.sql).toBe("DELETE FROM t");
  });

  it("never auto-acknowledges: not on a repeat of the same statement, not on Run All, not after a cancel", async () => {
    const { fake, runner } = setup(guard);
    await runner.run(item("UPDATE t SET a = 1"));
    runner.dismissAsk();
    await runner.run(item("UPDATE t SET a = 1"));
    await runner.runAll([item("SELECT 1"), item("UPDATE t SET a = 1", 9)]);
    expect(fake.runs.every((r) => r.acknowledged === false)).toBe(true);
    expect(runner.getSnapshot().ask).not.toBeNull();
  });

  it("closing the dialog sends nothing and frees Run", async () => {
    const { fake, runner } = setup(guard);
    await runner.run(item("UPDATE t SET a = 1"));
    runner.dismissAsk();
    expect(runner.getSnapshot().ask).toBeNull();
    expect(fake.runs).toHaveLength(1);
    await runner.run(item("SELECT 1"));
    expect(fake.runs).toHaveLength(2);
  });

  it("acknowledge without a warning does nothing", async () => {
    const { fake, runner } = setup(guard);
    await runner.acknowledge();
    await runner.run(item("SELECT 1"));
    await runner.acknowledge();
    expect(fake.runs).toHaveLength(1);
    expect(fake.runs[0]?.acknowledged).toBe(false);
  });

  it("reasons the app does not know fall back to unknown, so the dialog always has one", async () => {
    const { runner } = setup(() => {
      throw new DbFailure("warning_required", "database.warning_required", ["something new"]);
    });
    await runner.run(item("EXEC x"));
    expect(runner.getSnapshot().ask?.reasons).toEqual(["unknown"]);
  });

  it("a refusal in the middle of a run (an earlier statement made the session untrusted) asks about the statement it stopped at, and resumes from it", async () => {
    const sent: RunRequest[] = [];
    const { runner } = setup((request) => {
      sent.push(request);
      if (!request.acknowledged && request.sql.includes("UPDATE")) {
        // Statement 1 ran; statement 2 was refused by the host: offsets are those of the text sent.
        return ok(
          result({ index: 0, start: 0, end: 8 }),
          result({
            index: 1,
            start: 10,
            end: 28,
            kind: "unknown",
            columns: [],
            rows: [],
            error: { code: "database.warning_required", sqlState: "", message: "", position: 0 },
          }),
        );
      }
      return ok(result({ kind: "write", columns: [], rows: [] }));
    });
    await runner.run(item("SELECT 1; UPDATE t SET a = 1", 100));
    const ask = runner.getSnapshot().ask;
    expect(ask?.sql).toBe("UPDATE t SET a = 1");
    expect(ask?.offset).toBe(110);
    expect(ask?.reasons).toEqual(["unknown"]);
    // The first statement's tab is on screen; the refused one has none.
    expect(runner.getSnapshot().tabs.tabs).toHaveLength(1);
    await runner.acknowledge();
    expect(sent.at(-1)).toMatchObject({ sql: "UPDATE t SET a = 1", acknowledged: true });
    expect(runner.getSnapshot().tabs.tabs).toHaveLength(2);
  });
});

describe("the acknowledgment stays with the statement and the connection the dialog named", () => {
  const guard: Script = (request) => {
    if (!request.acknowledged && /^(UPDATE|DELETE)/.test(request.sql)) throw new DbFailure("warning_required", "database.warning_required", ["write"]);
    return ok(result({ kind: "write", columns: [], rows: [], rowsAffected: 1 }));
  };

  it("Run All asks again for the next statement: the acknowledgment is reset inside the batch", async () => {
    const { fake, runner } = setup(guard);
    await runner.runAll([item("UPDATE t SET a = 1"), item("UPDATE t SET b = 2", 20)]);
    expect(runner.getSnapshot().ask?.sql).toBe("UPDATE t SET a = 1");
    await runner.acknowledge();
    expect(fake.runs.map((r) => [r.sql, r.acknowledged])).toEqual([
      ["UPDATE t SET a = 1", false],
      ["UPDATE t SET a = 1", true],
      ["UPDATE t SET b = 2", false],
    ]);
    expect(runner.getSnapshot().ask?.sql).toBe("UPDATE t SET b = 2");
  });

  it("a switch of connection drops the warning: the acknowledgment never travels to a connection the dialog did not name", async () => {
    const { fake, runner } = setup(guard);
    await runner.run(item("UPDATE t SET a = 1"));
    expect(runner.getSnapshot().ask?.connection).toBe("Orders (RDS)");
    runner.setContext(context({ connectionId: "db-other", connection: "Other", label: "prod" }));
    expect(runner.getSnapshot().ask).toBeNull();
    await runner.acknowledge();
    expect(fake.runs).toHaveLength(1);
    expect(fake.runs.every((r) => !r.acknowledged)).toBe(true);
  });

  it("a switch of schema drops the warning too", async () => {
    const { fake, runner } = setup(guard);
    await runner.run(item("UPDATE t SET a = 1"));
    runner.setContext(context({ schema: "audit" }));
    expect(runner.getSnapshot().ask).toBeNull();
    await runner.acknowledge();
    expect(fake.runs).toHaveLength(1);
  });

  it("the same context again keeps the warning", async () => {
    const { runner } = setup(guard);
    await runner.run(item("UPDATE t SET a = 1"));
    runner.setContext(context());
    expect(runner.getSnapshot().ask).not.toBeNull();
  });
});

describe("a busy host", () => {
  it("is a state with Run off, not an error: no failure, and Run is back when the host says it is free", async () => {
    let busy = true;
    const { fake, runner } = setup(() => {
      if (busy) throw new DbFailure("busy", "database.session_busy");
      return ok(result());
    });
    await runner.run(item("SELECT 1"));
    expect(runner.getSnapshot().busy).toBe(true);
    expect(runner.getSnapshot().failure).toBeNull();
    expect(runner.getSnapshot().phase).toBe("idle");
    // Run does nothing while the host is busy.
    await runner.run(item("SELECT 2"));
    expect(fake.runs).toHaveLength(1);
    // The host still runs something: it keeps asking.
    fake.tx = { open: false, failed: false, running: true };
    await fake.tick();
    expect(runner.getSnapshot().busy).toBe(true);
    // It is free now.
    busy = false;
    fake.tx = NONE;
    await fake.tick();
    expect(runner.getSnapshot().busy).toBe(false);
    await runner.run(item("SELECT 2"));
    expect(fake.runs).toHaveLength(2);
    expect(runner.getSnapshot().tabs.tabs).toHaveLength(1);
  });

  it("stops asking when the file is closed", async () => {
    const { fake, runner } = setup(() => {
      throw new DbFailure("busy");
    });
    await runner.run(item("SELECT 1"));
    expect(fake.timers).toHaveLength(1);
    await runner.dispose();
    expect(fake.timers).toHaveLength(0);
  });

  it("paging a result into a busy host makes the file busy and keeps the rows it has", async () => {
    const { fake, runner } = setup(() => ok(result({ hasMore: true })));
    await runner.run(item("SELECT * FROM big"));
    const id = runner.getSnapshot().tabs.tabs[0]?.id ?? "";
    expect(runner.getSnapshot().tabs.tabs[0]?.pageable).toBe(true);
    fake.fetchPage = () => Promise.reject(new DbFailure("busy"));
    await runner.loadMore(id);
    expect(runner.getSnapshot().busy).toBe(true);
    expect(runner.getSnapshot().failure).toBeNull();
  });
});

describe("paging", () => {
  it("reads the next page of the last result and appends it; an expired cursor ends paging for the tab", async () => {
    const { fake, runner } = setup(() => ok(result({ hasMore: true })));
    await runner.run(item("SELECT * FROM big"));
    const id = runner.getSnapshot().tabs.tabs[0]?.id ?? "";
    fake.pages = [{ columns: [], rows: [[cell], [cell]], hasMore: true, durationMs: 1, error: null }];
    await runner.loadMore(id);
    expect(runner.getSnapshot().tabs.tabs[0]?.grid.rows).toHaveLength(3);
    await runner.loadMore(id);
    expect(runner.getSnapshot().tabs.tabs[0]?.pageable).toBe(false);
    expect(runner.getSnapshot().failure).toBeNull();
    expect(fake.fetches).toHaveLength(2);
  });

  it("only the last statement of a run keeps a cursor", async () => {
    const { runner } = setup(() => ok(result({ hasMore: true })));
    await runner.runAll([item("SELECT 1"), item("SELECT 2", 9)]);
    expect(runner.getSnapshot().tabs.tabs.map((t) => t.pageable)).toEqual([false, true]);
  });
});
