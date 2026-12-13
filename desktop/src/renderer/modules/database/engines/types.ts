// What a database engine is to the Database screens (FUG-291): one typed spec per engine, and the registry the screens read. Every
// difference between engines lives in a spec; the components and the draft model ask the spec and never compare an engine's name. A new engine is a
// new spec in the registry (a document store has no schemas, another default port, no client certificate), and the form follows it.

import type { SqlEditorDialect } from "../../../../kit";
import type { DbAuthVM, DbEngineVM, DbSslModeVM, SqlDialect } from "../../../data";

/** The tabs of the connection form. A spec lists the ones its engine has. */
export type DbTabId = "general" | "ssh" | "schemas" | "advanced";

/**
 * How the sidebar tree is shaped under a connection:
 * - `database-schema`: the connection's own database, then its schemas (PostgreSQL reads the catalog of that one database).
 * - `schemas`: the schemas directly (MySQL's schemas are its databases).
 * - `none`: the engine has nothing to list.
 */
export type DbTreeShape = "database-schema" | "schemas" | "none";

/** The fields of a draft an engine's validation looks at. */
export interface DbEngineDraftView {
  readonly host: string;
  readonly port: string;
  readonly database: string;
  readonly user: string;
  readonly auth: DbAuthVM;
}

/**
 * What the table workbench needs to know about an engine's SQL (FUG-292). The text it builds with these (a copied INSERT) is for the clipboard
 * and for the user to run themselves; nothing here is sent to a host as SQL, because the host quotes every name it runs.
 */
export interface DbSqlDialect {
  quoteIdentifier(name: string): string;
  /** `noBackslashEscapes`: the session runs with NO_BACKSLASH_ESCAPES, so a backslash is an ordinary character (MySQL; the others ignore it). */
  stringLiteral(text: string, noBackslashEscapes?: boolean): string;
  boolLiteral(value: boolean): string;
  /** `hex` is the hex digits of the bytes, upper or lower case. */
  binaryLiteral(hex: string): string;
}

/** What the Data tab says about an engine: the filter's hint and how the row estimate is described. */
export interface DbWorkbenchSpec {
  readonly sql: DbSqlDialect;
  /** The placeholder of the WHERE bar: one condition, written in this engine's own SQL. */
  readonly filterPlaceholder: string;
  /** What the row estimate is, for its tooltip: where the server takes it from and how far it can be off. */
  readonly rowEstimateNote: string;
}

/**
 * What a `.sql` file needs to know about an engine (FUG-293). The editor, the runner and the bar read this and never compare an engine's
 * name: another engine is another spec.
 */
export interface DbSqlFileSpec {
  /** The tokenizer rules of the host's classifier for this engine: how the client finds the statement at the caret. */
  readonly lexer: SqlDialect;
  /** The dialect the editor highlights and completes keywords with. */
  readonly editorDialect: SqlEditorDialect;
  /** What the bar's schema choice is called, as the engine calls it. */
  readonly schemaLabel: string;
  /** The session-scoped statement that makes `name` the default schema or database; the host runs it as typed. */
  readonly schemaStatement: (name: string) => string;
  /** The schema an unqualified name means before the user chooses one: PostgreSQL's `public`, MySQL's own database. `database` is the connection's. */
  readonly defaultSchema: (database: string) => string;
}

export interface DbEngineSpec {
  /** The key of the registry and of the draft. */
  readonly id: string;
  /** The value the host's engine enum takes for this engine (`DB_ENGINE_*`); the host and the proto stay as they are. */
  readonly wire: DbEngineVM;
  /** The name in the driver dropdown. */
  readonly label: string;
  /** Two or three letters for the tree's tile. */
  readonly tag: string;
  readonly defaultPort: number;
  /** The scheme a URL for this engine is shown with, and the schemes (with `jdbc:` forms) the URL field takes over on a paste. Empty: no URL form. */
  readonly urlScheme: string;
  readonly urlSchemes: readonly string[];
  readonly urlPlaceholder: string;
  /** The query parameter that carries the SSL mode in the URL shown, or null when the URL has none. */
  readonly urlSslParam: string | null;
  readonly authKinds: readonly DbAuthVM[];
  /** Empty: the engine has no SSL section. */
  readonly sslModes: readonly DbSslModeVM[];
  /** Whether the SSL section offers a client certificate, key and key password. */
  readonly sslClientCert: boolean;
  readonly tabs: readonly DbTabId[];
  /** The name of the field that picks what to open: "Database" or "Schema". */
  readonly databaseLabel: string;
  /** Whether the server can list the databases a user may open (the dropdown of the General tab). */
  readonly listsDatabases: boolean;
  readonly hasUser: boolean;
  readonly treeShape: DbTreeShape;
  /** Whether the Schemas tab filters schemas; false hides the tab and drops a filter. */
  readonly supportsSchemas: boolean;
  /** The sentence at the top of the Schemas tab. */
  readonly schemasHint: string;
  /** Whether the Advanced tab holds sensitive column patterns. */
  readonly sensitiveColumns: boolean;
  /** The table workbench's SQL dialect and wording. */
  readonly workbench: DbWorkbenchSpec;
  /** How a `.sql` file runs and completes on this engine. */
  readonly sqlFile: DbSqlFileSpec;
  /** Extra rules of this engine, as errors by field; the common rules (name, host, port, label) are checked first. */
  readonly validate?: (draft: DbEngineDraftView) => Partial<Record<"user" | "database", string>>;
}

export interface DbEngineRegistry {
  readonly list: readonly DbEngineSpec[];
  /** The spec of an id; an id the registry does not know gives the first spec, so a screen never breaks on a draft from older data. */
  get(id: string): DbEngineSpec;
  /** The spec whose wire value a host connection carries. */
  byWire(wire: DbEngineVM): DbEngineSpec;
  /** True when some spec takes this text as the start of a connection URL (the URL field then reads the paste). */
  isUrl(text: string): boolean;
}

export function createEngineRegistry(specs: readonly DbEngineSpec[]): DbEngineRegistry {
  const first = specs[0];
  if (!first) throw new Error("an engine registry needs at least one engine");
  const byId = new Map(specs.map((s) => [s.id, s]));
  const schemes = specs.flatMap((s) => s.urlSchemes);
  const urlStart =
    schemes.length === 0 ? null : new RegExp(`^\\s*(?:jdbc:)?(?:${schemes.map((s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|")})://`, "i");
  return {
    list: specs,
    get: (id) => byId.get(id) ?? first,
    byWire: (wire) => specs.find((s) => s.wire === wire) ?? first,
    isUrl: (text) => urlStart?.test(text) ?? false,
  };
}
