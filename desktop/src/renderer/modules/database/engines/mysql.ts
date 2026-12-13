import type { DbEngineSpec } from "./types";

export const mysql: DbEngineSpec = {
  id: "mysql",
  wire: "mysql",
  label: "MySQL",
  tag: "MY",
  defaultPort: 3306,
  urlScheme: "mysql",
  urlSchemes: ["mysql"],
  urlPlaceholder: "mysql://user:password@host:3306/database",
  urlSslParam: null,
  authKinds: ["user_password", "none"],
  sslModes: ["disable", "require", "verify_ca", "verify_full"],
  sslClientCert: true,
  tabs: ["general", "ssh", "schemas", "advanced"],
  databaseLabel: "Database",
  listsDatabases: true,
  hasUser: true,
  // MySQL has no schema level of its own: its schemas are its databases, listed directly under the connection.
  treeShape: "schemas",
  supportsSchemas: true,
  schemasHint: "Choose the databases the tree shows (MySQL calls them schemas). With none unchecked, every database shows.",
  sensitiveColumns: true,
};
