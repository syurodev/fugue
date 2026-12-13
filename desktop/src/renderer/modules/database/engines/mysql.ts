import type { DbEngineSpec } from "./types";

const quote = (name: string) => `\`${name.replaceAll("`", "``")}\``;
const literal = (text: string, noBackslashEscapes = false) =>
  noBackslashEscapes
    ? `'${text.replaceAll("'", "''")}'`
    : `'${text.replaceAll("\\", "\\\\").replaceAll("'", "''").replaceAll("\0", "\\0").replaceAll("\x1a", "\\Z")}'`;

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
  workbench: {
    sql: {
      quoteIdentifier: quote,
      stringLiteral: literal,
      boolLiteral: (value) => (value ? "1" : "0"),
      binaryLiteral: (hex) => `X'${hex}'`,
    },
    filterPlaceholder: "`status` = 'open' AND created_at > NOW() - INTERVAL 7 DAY",
    rowEstimateNote: "From the storage engine's statistics (TABLE_ROWS). For InnoDB it is a sample that can be off by tens of percent.",
  },
};
