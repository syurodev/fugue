import type { DbEngineSpec } from "./types";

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
};
