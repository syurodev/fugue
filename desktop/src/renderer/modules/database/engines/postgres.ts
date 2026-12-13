import type { DbEngineSpec } from "./types";

const quote = (name: string) => `"${name.replaceAll('"', '""')}"`;
// A backslash makes an escape string (E'..'), so the text means the same whatever standard_conforming_strings is.
const literal = (text: string) => (text.includes("\\") ? `E'${text.replaceAll("\\", "\\\\").replaceAll("'", "''")}'` : `'${text.replaceAll("'", "''")}'`);

export const postgres: DbEngineSpec = {
  id: "postgres",
  wire: "postgres",
  label: "PostgreSQL",
  tag: "PG",
  defaultPort: 5432,
  urlScheme: "postgresql",
  urlSchemes: ["postgres", "postgresql"],
  urlPlaceholder: "postgres://user:password@host:5432/database?sslmode=require",
  urlSslParam: "sslmode",
  authKinds: ["user_password", "none"],
  sslModes: ["disable", "require", "verify_ca", "verify_full"],
  sslClientCert: true,
  tabs: ["general", "ssh", "schemas", "advanced"],
  databaseLabel: "Database",
  listsDatabases: true,
  hasUser: true,
  // The catalog of the connection's own database is read: connection, database, schema, objects.
  treeShape: "database-schema",
  supportsSchemas: true,
  schemasHint: "Choose the schemas the tree shows. With none unchecked, every schema shows.",
  sensitiveColumns: true,
  sqlFile: {
    lexer: "postgres",
    editorDialect: "postgresql",
    schemaLabel: "Schema",
    schemaStatement: (name) => `SET search_path TO ${quote(name)}`,
    defaultSchema: () => "public",
  },
  workbench: {
    sql: {
      quoteIdentifier: quote,
      stringLiteral: literal,
      boolLiteral: (value) => (value ? "TRUE" : "FALSE"),
      binaryLiteral: (hex) => `decode('${hex}', 'hex')`,
    },
    filterPlaceholder: "status = 'open' AND created_at > now() - interval '7 days'",
    rowEstimateNote: "From the table statistics (pg_class.reltuples). It is refreshed by VACUUM and ANALYZE and can be far off for a table that changed a lot.",
  },
};
