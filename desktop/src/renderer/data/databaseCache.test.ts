import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";
import type { DbActions } from "./databaseActions";
import { withDatabaseInvalidation } from "./databaseCache";
import { queryKeys } from "./queryKeys";

const noop = async () => undefined;
const actions = {
  save: async () => ({ id: "a" }),
  remove: noop,
  duplicate: async () => ({ id: "copy" }),
  refreshSchema: noop,
  providePassword: noop,
} as unknown as DbActions;

/** A client holding one query of every kind for connections a and b; `stale` lists the ones an action marked stale. */
function setup() {
  const qc = new QueryClient();
  const keys = {
    list: queryKeys.databaseConnections("ws"),
    aTree: queryKeys.databaseCatalog("a", "orders", ""),
    aDatabases: queryKeys.databaseDatabases("a"),
    aTab: queryKeys.databaseSchemaTab("a", "orders"),
    bTree: queryKeys.databaseCatalog("b", "shop", ""),
    bDatabases: queryKeys.databaseDatabases("b"),
  };
  for (const key of Object.values(keys)) qc.setQueryData(key, 1);
  const stale = () =>
    Object.entries(keys)
      .filter(([, key]) => qc.getQueryState(key)?.isInvalidated)
      .map(([name]) => name);
  return { qc, stale };
}

describe("database cache invalidation (FUG-291)", () => {
  it("a refresh re-reads that connection's tree, databases and schema list, and nothing of another connection or the list", async () => {
    const { qc, stale } = setup();
    await withDatabaseInvalidation(actions, qc).refreshSchema("a", "ws", "", "");
    expect(stale().sort()).toEqual(["aDatabases", "aTab", "aTree"]);
  });

  it("a save re-reads the list and the saved connection only, by the id the host answered", async () => {
    const { qc, stale } = setup();
    await withDatabaseInvalidation(actions, qc).save({ connection: { id: "" } } as never);
    expect(stale().sort()).toEqual(["aDatabases", "aTab", "aTree", "list"]);
  });

  it("a duplicate re-reads only the list, and a failed write still marks what the host may have changed", async () => {
    const { qc, stale } = setup();
    await withDatabaseInvalidation(actions, qc).duplicate("a", "ws");
    expect(stale()).toEqual(["list"]);
    const failing = withDatabaseInvalidation({ ...actions, remove: async () => Promise.reject(new Error("no")) }, qc);
    await expect(failing.remove("b", "ws")).rejects.toThrow();
    expect(stale().sort()).toEqual(["bDatabases", "bTree", "list"]);
  });
});
