import { describe, expect, it } from "vitest";
import { context, Fake, flush, item, NONE, OPEN, ok, result } from "./runnerFake";
import { SqlRunners } from "./sqlRunners";

describe("the runners of the open files", () => {
  const make = (fake: Fake) => () => ({ ports: fake, context: context() });

  it("one runner per file, made once", () => {
    const registry = new SqlRunners();
    const fake = new Fake(() => ok(result()));
    expect(registry.obtain("slot", "a.sql", make(fake))).toBe(registry.obtain("slot", "a.sql", make(fake)));
    expect(registry.obtain("slot", "b.sql", make(fake))).not.toBe(registry.obtain("slot", "a.sql", make(fake)));
  });

  it("closing the tab ends the session, which the host rolls back", async () => {
    const registry = new SqlRunners();
    const fake = new Fake(() => ok(result()));
    const runner = registry.obtain("slot", "a.sql", make(fake));
    fake.tx = OPEN;
    await runner.run(item("BEGIN"));
    expect(registry.holds("slot", "a.sql")).toBe(true);
    registry.release("slot", "a.sql");
    await flush();
    expect(fake.closed).toEqual([{ sessionId: "s-1", workspaceId: "ws" }]);
    expect(registry.holds("slot", "a.sql")).toBe(false);
    // A file opened again under the same name starts with a runner of its own.
    expect(registry.obtain("slot", "a.sql", make(fake))).not.toBe(runner);
  });

  it("ending what a file holds rolls the transaction back, and a file that holds nothing has nothing to end", async () => {
    const registry = new SqlRunners();
    const fake = new Fake(() => ok(result()));
    const runner = registry.obtain("slot", "a.sql", make(fake));
    expect(await registry.endHeld("slot", "a.sql")).toBe(true);
    fake.tx = OPEN;
    await runner.run(item("BEGIN"));
    expect(await registry.endHeld("slot", "a.sql")).toBe(true);
    expect(fake.rollbacks).toBe(1);
    expect(fake.tx).toBe(NONE);
  });
});
