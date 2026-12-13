// @vitest-environment happy-dom
import { create } from "@bufbuild/protobuf";
import { createRouterTransport } from "@connectrpc/connect";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it } from "vitest";
import { DatabaseService, ListSchemasResponseSchema } from "../gen/fugue/database/v1/database_pb";
import { createHostData, HostDataProvider } from "./data";
import { EnginesProvider } from "./modules/database/engines/EnginesContext";
import { postgres } from "./modules/database/engines/postgres";
import { createEngineRegistry, type DbEngineSpec } from "./modules/database/engines/types";
import { emptyDbDraft, patchDraft } from "./modules/database/model/databaseModel";
import { SchemasTab } from "./modules/database/SchemasTab";
import { HostConnectionManager } from "./rpc/hostConnection";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// Two engines the app does not ship, one of each tree shape that has a Schemas tab. What the tab asks the host for follows the shape and
// nothing else: no component, hook or data layer file compares an engine's name.
const catalogs: DbEngineSpec = { ...postgres, id: "catalogs", wire: "postgres", label: "Catalogs", treeShape: "database-schema" };
const flat: DbEngineSpec = { ...postgres, id: "flat", wire: "postgres", label: "Flat", treeShape: "schemas" };
const engines = createEngineRegistry([catalogs, flat]);

const roots: Array<() => void> = [];
afterEach(() => {
  for (const stop of roots.splice(0)) stop();
});

/** Mounts the Schemas tab of a saved draft of `engine` and returns what the host was asked to list. */
async function requestedBy(engine: string) {
  const asked: { database: string; ignoreFilter: boolean }[] = [];
  const transport = createRouterTransport(({ service }) => {
    service(DatabaseService, {
      listSchemas: (req) => {
        asked.push({ database: req.database, ignoreFilter: req.ignoreFilter });
        return create(ListSchemasResponseSchema, { schemas: [{ name: { name: "public", display: "public" }, accessible: true }] });
      },
    });
  });
  const data = createHostData({ transport, manager: new HostConnectionManager({ transport }) });
  const draft = patchDraft({ ...emptyDbDraft("ws", engines), id: "c1" }, { engine, database: "orders" }, engines);
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  roots.push(() => {
    act(() => root.unmount());
    host.remove();
  });
  await act(async () => {
    root.render(
      createElement(
        HostDataProvider,
        { data },
        createElement(EnginesProvider, { engines }, createElement(SchemasTab, { draft, patch: () => undefined, disabled: false })),
      ),
    );
  });
  // The read answers and the list draws: let the query settle in as many turns as it takes.
  for (let i = 0; i < 20 && !(host.textContent ?? "").includes("public"); i++) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 25));
    });
  }
  return { asked, text: host.textContent ?? "" };
}

describe("the Schemas tab follows the engine's tree shape (FUG-291)", () => {
  it("lists the connection's own database for an engine that reads one catalog, with the filter ignored", async () => {
    const { asked, text } = await requestedBy("catalogs");
    expect(asked).toEqual([{ database: "orders", ignoreFilter: true }]);
    expect(text).toContain("public");
  });

  it("lists with no database for an engine whose schemas are listed directly", async () => {
    const { asked } = await requestedBy("flat");
    expect(asked).toEqual([{ database: "", ignoreFilter: true }]);
  });
});
