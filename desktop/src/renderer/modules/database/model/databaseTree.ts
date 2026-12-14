// The Database sidebar tree as data (FUG-291, database.mdx §8): connection, database, schema, object group, object. It
// loads one level at a time: a node is read only once it is open. This file turns what was read into the rows the sidebar
// draws, so lazy loading, partial-permission warnings and truncated lists are testable without a screen.
//
// A PostgreSQL connection saved with a database has one database child, its own. One saved without a database lists every database the
// server offers, sorted by name (FUG-316), and each opens its own pool when first expanded; when that list fails or is empty the
// connection falls back to one child that stands for the database the server opened, read with database "" (FUG-315). MySQL has no
// schema level of its own: its schemas are its databases, so the connection holds them directly.

import type {
  DbConnectionVM,
  DbDatabaseListVM,
  DbFailure,
  DbIdentVM,
  DbObjectKindVM,
  DbObjectListVM,
  DbObjectVM,
  DbSchemaListVM,
  DbSchemaVM,
  DbScopeVM,
  DbWarningVM,
} from "../../../data";
import { ENGINES } from "../engines/registry";
import type { DbEngineRegistry } from "../engines/types";

export type LoadState<T> =
  | { readonly status: "loading" }
  | { readonly status: "error"; readonly failure: DbFailure }
  | { readonly status: "ready"; readonly data: T };

export type CatalogData = DbSchemaListVM | DbObjectListVM | DbDatabaseListVM;

export interface DbGroup {
  readonly scope: DbScopeVM;
  readonly label: string;
  readonly connections: readonly DbConnectionVM[];
}

/** One host read a node needs once it is open. */
export type CatalogRequest =
  | { readonly key: string; readonly kind: "databases"; readonly conn: DbConnectionVM }
  | { readonly key: string; readonly kind: "schemas"; readonly conn: DbConnectionVM; readonly database: string }
  | { readonly key: string; readonly kind: "objects"; readonly conn: DbConnectionVM; readonly database: string; readonly schema: string };

export const connKey = (id: string) => `c:${id}`;
// Names come from the server and may hold ":", so each is escaped: two different (database, schema) pairs never share a key.
const part = encodeURIComponent;
export const databaseKey = (id: string, database: string) => `d:${id}:${part(database)}`;
export const schemaKey = (id: string, database: string, schema: string) => `s:${id}:${part(database)}:${part(schema)}`;
export const folderKey = (parent: string, kind: DbObjectKindVM) => `f:${parent}:${kind}`;
export const FOLDER_LABEL: Readonly<Record<DbObjectKindVM, string>> = {
  table: "Tables",
  view: "Views",
  materialized_view: "Materialized views",
  sequence: "Sequences",
  function: "Functions",
  procedure: "Procedures",
};
const FOLDER_ORDER: readonly DbObjectKindVM[] = ["table", "view", "materialized_view", "sequence", "function", "procedure"];

export const CATALOG_WARNING_TEXT: Readonly<Record<string, string>> = {
  permission_denied: "Some entries need a permission this user does not have.",
  not_visible: "Some entries are not visible to this user.",
  truncated: "More entries exist than are shown.",
  skipped_name: "An entry with a name that cannot be shown was left out.",
  ddl_unsupported: "The definition of this entry cannot be shown.",
};

export const catalogWarningText = (w: DbWarningVM): string => CATALOG_WARNING_TEXT[w.code] ?? "The list is incomplete.";

export type DbTreeRow =
  | { readonly kind: "group"; readonly key: string; readonly depth: 0; readonly label: string; readonly count: number }
  | {
      readonly kind: "connection";
      readonly key: string;
      readonly depth: 0 | 1;
      readonly conn: DbConnectionVM;
      readonly expandable: boolean;
      readonly expanded: boolean;
    }
  | {
      readonly kind: "database";
      readonly key: string;
      readonly depth: number;
      readonly conn: DbConnectionVM;
      readonly database: string;
      /** What the node reads: the database name, or for a connection with none the name the server reported, "Default database" until then. */
      readonly label: string;
      readonly expanded: boolean;
    }
  | {
      readonly kind: "schema";
      readonly key: string;
      readonly depth: number;
      readonly conn: DbConnectionVM;
      readonly database: string;
      readonly schema: DbSchemaVM;
      readonly expanded: boolean;
      readonly warnings: readonly DbWarningVM[];
    }
  | {
      readonly kind: "folder";
      readonly key: string;
      readonly depth: number;
      readonly folder: DbObjectKindVM;
      readonly count: number;
      readonly expanded: boolean;
    }
  | {
      readonly kind: "object";
      readonly key: string;
      readonly depth: number;
      readonly object: DbObjectVM;
      readonly conn: DbConnectionVM;
      /** The database node it is under, for what acts on it: "" is the connection's own. */
      readonly database: string;
      /** Where the object lives, for what acts on it (the workbench, the table export). */
      readonly schema: DbIdentVM;
      readonly warnings: readonly DbWarningVM[];
    }
  | {
      readonly kind: "status";
      readonly key: string;
      readonly depth: number;
      readonly status: "loading" | "error" | "empty" | "more" | "note";
      readonly text: string;
      readonly failure?: DbFailure;
      readonly retryKey?: string;
    };

export interface TreeInput {
  readonly groups: readonly DbGroup[];
  readonly expanded: ReadonlySet<string>;
  readonly loads: ReadonlyMap<string, LoadState<CatalogData>>;
  /** True while the vault is locked: connections are names only and cannot be opened. */
  readonly withheld: boolean;
  /** The engines whose spec shapes the tree under each connection; the shipped ones when absent. */
  readonly engines?: DbEngineRegistry;
  /** Reported default-database names by connection id, kept while the node is closed. */
  readonly defaultNames?: ReadonlyMap<string, string>;
}

/** Splits the connections by scope, each sorted by name. Empty groups are left out. */
export function groupConnections(connections: readonly DbConnectionVM[], workspaceName: string): DbGroup[] {
  const sorted = [...connections].sort((a, b) => a.name.localeCompare(b.name));
  const groups: DbGroup[] = [
    { scope: "global", label: "Global", connections: sorted.filter((c) => c.scope === "global") },
    {
      scope: "workspace",
      label: workspaceName === "" ? "Workspace" : `Workspace · ${workspaceName}`,
      connections: sorted.filter((c) => c.scope === "workspace"),
    },
  ];
  return groups.filter((g) => g.connections.length > 0);
}

export const DEFAULT_DATABASE_LABEL = "Default database";

const shapeOf = (c: DbConnectionVM, engines: DbEngineRegistry) => engines.byWire(c.engine).treeShape;

/** Whether the connection lists the server's databases: its engine reads one catalog per database and none is pinned. */
const listsDatabases = (c: DbConnectionVM, engines: DbEngineRegistry): boolean => c.database === "" && shapeOf(c, engines) === "database-schema";

export const databasesKey = (id: string) => `D:${id}`;

/** The listed names, sorted; null while the list loads, and an empty one when it failed or shows nothing (the fallback). */
function listedDatabases(c: DbConnectionVM, loads: ReadonlyMap<string, LoadState<CatalogData>>): readonly string[] | null {
  const state = loads.get(databasesKey(c.id));
  if (!state || state.status === "loading") return null;
  if (state.status === "error" || !("databases" in state.data)) return [];
  return [...state.data.databases].sort((a, b) => a.localeCompare(b));
}

/**
 * The database nodes a connection has, by its engine's tree shape: its own database where the engine reads one catalog, every listed
 * database for one saved with none (the single default node when the list is not there), none where schemas are listed directly.
 * Null while the list is still loading.
 */
function databasesOf(c: DbConnectionVM, engines: DbEngineRegistry, loads: ReadonlyMap<string, LoadState<CatalogData>>): readonly string[] | null {
  if (shapeOf(c, engines) !== "database-schema") return [];
  if (!listsDatabases(c, engines)) return [c.database];
  const listed = listedDatabases(c, loads);
  if (listed === null) return null;
  return listed.length > 0 ? listed : [""];
}

const reportedName = (c: DbConnectionVM, loads: ReadonlyMap<string, LoadState<CatalogData>>): string => {
  const state = loads.get(schemaListKey(c.id, ""));
  return state?.status === "ready" && "schemas" in state.data ? state.data.databaseName : "";
};

function databaseLabel(c: DbConnectionVM, db: string, input: TreeInput): string {
  if (db !== "") return db;
  return reportedName(c, input.loads) || input.defaultNames?.get(c.id) || DEFAULT_DATABASE_LABEL;
}

/**
 * The names the host reported for connections saved with no database, kept while their node is closed (a closed node reads nothing,
 * so its load is gone). A name is dropped when its connection is edited (its update time changes) or removed.
 */
export function rememberDefaultNames(
  previous: ReadonlyMap<string, { readonly rev: number; readonly name: string }>,
  groups: readonly DbGroup[],
  loads: ReadonlyMap<string, LoadState<CatalogData>>,
): Map<string, { readonly rev: number; readonly name: string }> {
  const next = new Map<string, { readonly rev: number; readonly name: string }>();
  for (const g of groups) {
    for (const c of g.connections) {
      const name = reportedName(c, loads);
      const kept = previous.get(c.id);
      if (name !== "") next.set(c.id, { rev: c.updatedAtMs, name });
      else if (kept && kept.rev === c.updatedAtMs) next.set(c.id, kept);
    }
  }
  return next;
}

/** The reads the open nodes need now, so the sidebar can start them. A node that is closed reads nothing. */
export function requestsFor(
  groups: readonly DbGroup[],
  expanded: ReadonlySet<string>,
  withheld: boolean,
  engines: DbEngineRegistry = ENGINES,
): CatalogRequest[] {
  if (withheld) return [];
  const out: CatalogRequest[] = [];
  for (const g of groups) {
    for (const c of g.connections) {
      if (!expanded.has(connKey(c.id))) continue;
      if (shapeOf(c, engines) === "schemas") out.push({ key: schemaListKey(c.id, ""), kind: "schemas", conn: c, database: "" });
      else if (listsDatabases(c, engines)) {
        // The default database's own read names it, so a node of that name is served by the connection's own pool (FUG-316).
        out.push({ key: databasesKey(c.id), kind: "databases", conn: c }, { key: schemaListKey(c.id, ""), kind: "schemas", conn: c, database: "" });
      } else if (shapeOf(c, engines) === "database-schema" && expanded.has(databaseKey(c.id, c.database))) {
        out.push({ key: schemaListKey(c.id, c.database), kind: "schemas", conn: c, database: c.database });
      }
    }
  }
  return out;
}

/** The schema reads of the open database nodes of connections that list their databases, once the list has arrived (or failed). */
export function databaseRequests(
  groups: readonly DbGroup[],
  expanded: ReadonlySet<string>,
  loads: ReadonlyMap<string, LoadState<CatalogData>>,
  engines: DbEngineRegistry = ENGINES,
): CatalogRequest[] {
  const out: CatalogRequest[] = [];
  for (const g of groups) {
    for (const c of g.connections) {
      if (!expanded.has(connKey(c.id)) || !listsDatabases(c, engines)) continue;
      // The own database ("") is read with the connection's first phase already.
      for (const db of (databasesOf(c, engines, loads) ?? []).filter((d) => d !== "")) {
        if (expanded.has(databaseKey(c.id, db))) out.push({ key: schemaListKey(c.id, db), kind: "schemas", conn: c, database: db });
      }
    }
  }
  return out;
}

export const schemaListKey = (id: string, database: string) => `L:${id}:${part(database)}`;
export const objectListKey = (id: string, database: string, schema: string) => `O:${id}:${part(database)}:${part(schema)}`;

/** Object reads for the schema nodes that are open and whose schema list has arrived. */
export function objectRequests(
  groups: readonly DbGroup[],
  expanded: ReadonlySet<string>,
  loads: ReadonlyMap<string, LoadState<CatalogData>>,
  engines: DbEngineRegistry = ENGINES,
): CatalogRequest[] {
  const out: CatalogRequest[] = [];
  for (const g of groups) {
    for (const c of g.connections) {
      const lists = shapeOf(c, engines) === "schemas" ? [""] : (databasesOf(c, engines, loads) ?? []);
      for (const db of lists) {
        const state = loads.get(schemaListKey(c.id, db));
        if (state?.status !== "ready" || !("schemas" in state.data)) continue;
        for (const s of state.data.schemas) {
          if (s.accessible && expanded.has(schemaKey(c.id, db, s.name.name))) {
            out.push({ key: objectListKey(c.id, db, s.name.name), kind: "objects", conn: c, database: db, schema: s.name.name });
          }
        }
      }
    }
  }
  return out;
}

const forSchema = (warnings: readonly DbWarningVM[], display: string) => warnings.filter((w) => w.schema === display && w.object === "");

function statusRows(state: LoadState<CatalogData> | undefined, depth: number, key: string): DbTreeRow[] | null {
  if (!state || state.status === "loading") return [{ kind: "status", key: `${key}:loading`, depth, status: "loading", text: "Loading…" }];
  if (state.status === "error") return [{ kind: "status", key: `${key}:error`, depth, status: "error", text: "", failure: state.failure, retryKey: key }];
  return null;
}

/** The warnings of a list that belong to no entry of it: shown as one note, plus a "more not shown" row for a cut list. */
function listNotes(warnings: readonly DbWarningVM[], depth: number, key: string, own: (w: DbWarningVM) => boolean): DbTreeRow[] {
  const rows: DbTreeRow[] = [];
  for (const w of warnings.filter(own)) {
    if (w.code === "truncated") rows.push({ kind: "status", key: `${key}:more`, depth, status: "more", text: "More not shown" });
    else rows.push({ kind: "status", key: `${key}:note:${w.code}`, depth, status: "note", text: catalogWarningText(w) });
  }
  return rows;
}

/** The database an object acts on: the node of the name the server opens by default is the connection's own database. */
const objectDatabase = (c: DbConnectionVM, db: string, input: TreeInput): string => {
  const own = reportedName(c, input.loads) || input.defaultNames?.get(c.id) || "";
  return db !== "" && db === own ? "" : db;
};

function objectRows(c: DbConnectionVM, db: string, schema: DbSchemaVM, depth: number, input: TreeInput): DbTreeRow[] {
  const sKey = schemaKey(c.id, db, schema.name.name);
  const listKey = objectListKey(c.id, db, schema.name.name);
  const state = input.loads.get(listKey);
  const pending = statusRows(state, depth, listKey);
  if (pending) return pending;
  if (state?.status !== "ready" || !("objects" in state.data)) return [];
  const { objects, warnings } = state.data;
  const rows: DbTreeRow[] = [];
  for (const kind of FOLDER_ORDER) {
    const inKind = objects.filter((o) => o.kind === kind);
    if (inKind.length === 0) continue;
    const fKey = folderKey(sKey, kind);
    const open = input.expanded.has(fKey);
    rows.push({ kind: "folder", key: fKey, depth, folder: kind, count: inKind.length, expanded: open });
    if (!open) continue;
    for (const o of inKind) {
      const own = warnings.filter((w) => w.object === o.name.display && w.schema === schema.name.display && w.code !== "truncated");
      rows.push({
        kind: "object",
        key: `o:${sKey}:${kind}:${part(o.name.name)}`,
        depth: depth + 1,
        conn: c,
        database: objectDatabase(c, db, input),
        schema: schema.name,
        object: o,
        warnings: own,
      });
    }
  }
  if (objects.length === 0) rows.push({ kind: "status", key: `${listKey}:empty`, depth, status: "empty", text: "No objects" });
  // A warning with no object is about the schema as a whole: a cut list, or objects this user cannot see.
  rows.push(...listNotes(warnings, depth, listKey, (w) => w.object === "" && (w.schema === "" || w.schema === schema.name.display)));
  return rows;
}

function schemaRows(c: DbConnectionVM, db: string, depth: number, input: TreeInput): DbTreeRow[] {
  const listKey = schemaListKey(c.id, db);
  const state = input.loads.get(listKey);
  const pending = statusRows(state, depth, listKey);
  if (pending) return pending;
  if (state?.status !== "ready" || !("schemas" in state.data)) return [];
  const { schemas, warnings } = state.data;
  const rows: DbTreeRow[] = [];
  for (const s of schemas) {
    const key = schemaKey(c.id, db, s.name.name);
    const open = s.accessible && input.expanded.has(key);
    rows.push({ kind: "schema", key, depth, conn: c, database: db, schema: s, expanded: open, warnings: forSchema(warnings, s.name.display) });
    if (open) rows.push(...objectRows(c, db, s, depth + 1, input));
  }
  if (schemas.length === 0) rows.push({ kind: "status", key: `${listKey}:empty`, depth, status: "empty", text: "No schemas shown" });
  rows.push(...listNotes(warnings, depth, listKey, (w) => w.schema === "" && w.object === ""));
  return rows;
}

/** The visible rows, top to bottom. */
export function buildRows(input: TreeInput): DbTreeRow[] {
  const engines = input.engines ?? ENGINES;
  const rows: DbTreeRow[] = [];
  for (const g of input.groups) {
    rows.push({ kind: "group", key: `g:${g.scope}`, depth: 0, label: g.label, count: g.connections.length });
    for (const c of g.connections) {
      const key = connKey(c.id);
      const expandable = !input.withheld && shapeOf(c, engines) !== "none";
      const open = expandable && input.expanded.has(key);
      rows.push({ kind: "connection", key, depth: 0, conn: c, expandable, expanded: open });
      if (!open) continue;
      const shape = shapeOf(c, engines);
      if (shape === "none") continue;
      if (shape === "schemas") {
        rows.push(...schemaRows(c, "", 1, input));
        continue;
      }
      const dbs = databasesOf(c, engines, input.loads);
      if (dbs === null) {
        rows.push({ kind: "status", key: `${databasesKey(c.id)}:loading`, depth: 1, status: "loading", text: "Loading…" });
        continue;
      }
      for (const db of dbs) {
        const dKey = databaseKey(c.id, db);
        const dOpen = input.expanded.has(dKey);
        rows.push({ kind: "database", key: dKey, depth: 1, conn: c, database: db, label: databaseLabel(c, db, input), expanded: dOpen });
        if (dOpen) rows.push(...schemaRows(c, db, 2, input));
      }
    }
  }
  return rows;
}

/** An item's place among its siblings, for the tree's `aria-posinset` and `aria-setsize`: a virtualized list shows only some rows, so the screen reader cannot count them. */
export function ariaPositions(rows: readonly DbTreeRow[]): ReadonlyMap<string, { readonly pos: number; readonly size: number }> {
  const parentAt: string[] = [];
  const siblings = new Map<string, string[]>();
  const owner = new Map<string, string>();
  for (const row of rows) {
    if (row.kind === "status") continue;
    if (row.kind === "group") {
      parentAt.length = 0;
      parentAt[0] = row.key;
      continue;
    }
    const parent = parentAt[row.depth] ?? "";
    siblings.set(parent, [...(siblings.get(parent) ?? []), row.key]);
    owner.set(row.key, parent);
    parentAt.length = row.depth + 1;
    parentAt[row.depth + 1] = row.key;
  }
  const out = new Map<string, { pos: number; size: number }>();
  for (const [key, parent] of owner) {
    const list = siblings.get(parent) ?? [];
    out.set(key, { pos: list.indexOf(key) + 1, size: list.length });
  }
  return out;
}
