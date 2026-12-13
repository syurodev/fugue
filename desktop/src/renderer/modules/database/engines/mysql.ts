import type { DbEngineSpec } from "./types";

const quote = (name: string) => `\`${name.replaceAll("`", "``")}\``;
const hexOf = (text: string) => Array.from(new TextEncoder().encode(text), (b) => b.toString(16).padStart(2, "0")).join("");

// A string with a backslash or a NUL means different things with and without NO_BACKSLASH_ESCAPES, and a copied INSERT is pasted into some
// other session. Such a value is written as hex, which reads the same in both modes; every other string has only quotes to double, which is
// the same in both too.
const literal = (text: string) => (text.includes("\\") || text.includes("\0") ? `_utf8mb4 X'${hexOf(text)}'` : `'${text.replaceAll("'", "''")}'`);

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
  sqlFile: {
    lexer: "mysql",
    editorDialect: "mysql",
    schemaLabel: "Database",
    schemaStatement: (name) => `USE ${quote(name)}`,
    defaultSchema: (database) => database,
  },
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
