// Query keys for the unary reads. A page key carries the store generation, so
// a read started before a resync is never shared with one started after it.

export const queryKeys = {
  accounts: ["accounts", "list"] as const,
  pendingInteractions: ["interactions", "pending"] as const,
  transcriptPage: (session: string, before: number, limit: number, generation: number) => ["transcript", "page", session, before, limit, generation] as const,
  transcriptDetail: (session: string, itemId: string, revision: number) => ["transcript", "detail", session, itemId, revision] as const,
  vendorProbes: ["vendors", "probes"] as const,
  vendorSessions: ["vendors", "sessions"] as const,
  /** One session's command list. Marked stale (not refetched) when the session list changes. */
  /** The prefix of every session command list. */
  sessionCommandsAll: ["vendors", "commands"] as const,
  sessionCommands: (session: string) => ["vendors", "commands", session] as const,
  /** The prefix of every remembered list. */
  seenCommandsAll: ["vendors", "commands-seen"] as const,
  /** The last list seen for a (vendor, workspace, root); written by the session reads, read by the draft. */
  seenCommands: (vendor: string, workspace: string, root: string) => ["vendors", "commands-seen", vendor, workspace, root] as const,
  vendorModels: (vendor: string, account: string) => ["vendors", "models", vendor, account] as const,
  contextUsage: (session: string) => ["vendors", "context-usage", session] as const,
  sessionMcpStatus: (session: string) => ["vendors", "mcp-status", session] as const,
  /** Every SSH configuration read (FUG-287); the vault state and every SSH write mark it stale. */
  sshAll: ["ssh"] as const,
  sshConfigs: (workspaceId: string) => ["ssh", "list", workspaceId] as const,
  sshImport: ["ssh", "import"] as const,
  /** Every API client read (FUG-351): the tree, the environments and the active one. Every API client write marks it stale. */
  apiAll: ["api"] as const,
  apiCollections: (workspaceId: string, rootName: string) => ["api", "collections", workspaceId, rootName] as const,
  apiEnvironments: (workspaceId: string, rootName: string) => ["api", "environments", workspaceId, rootName] as const,
  apiRequestUrl: (workspaceId: string, rootName: string, path: string, version: string) =>
    ["api", "request-url", workspaceId, rootName, path, version] as const,
  apiActiveEnvironment: (workspaceId: string) => ["api", "active-environment", workspaceId] as const,
  /** Every database read (FUG-291): connections, databases and every catalog node. A database write marks it stale. */
  databaseAll: ["database"] as const,
  databaseConnections: (workspaceId: string) => ["database", "list", workspaceId] as const,
  databaseDatabases: (id: string) => ["database", "databases", id] as const,
  /** One catalog level: schemas of a database, or objects of a schema (schema is "" for the former). */
  databaseCatalog: (id: string, database: string, schema: string) => ["database", "catalog", id, database, schema] as const,
  /** The databases of a connection saved with none, read for the tree. Under the connection's catalog prefix, so a retry covers it. */
  databaseCatalogDatabases: (id: string) => ["database", "catalog", id, "databases"] as const,
  /** Every catalog node of one connection. */
  databaseCatalogOf: (id: string) => ["database", "catalog", id] as const,
  /** The Schemas tab's list of every schema of one connection, filter ignored. */
  databaseSchemaTab: (id: string, database: string) => ["database", "schema-tab", id, database] as const,
  /** Every Schemas tab list of one connection. */
  databaseSchemaTabOf: (id: string) => ["database", "schema-tab", id] as const,
  /** The structure of one table (FUG-292): its description and its DDL. A database write or a refresh marks both stale. */
  databaseTable: (id: string, database: string, schema: string, table: string, part: "description" | "ddl") =>
    ["database", "table", id, database, schema, table, part] as const,
  /** The names a SQL file completes with (FUG-293): the tables and columns of the schemas, from the host's catalog cache. */
  databaseCompletion: (id: string, schemas: string) => ["database", "completion", id, schemas] as const,
  /** The history of a connection under a search; `revision` moves when a run added an entry. */
  databaseHistory: (id: string, search: string, revision: number) => ["database", "history", id, search, revision] as const,
  databaseConnectionsAll: ["database", "list"] as const,
  vaultStatus: ["vault", "status"] as const,
  secrets: ["secrets", "list"] as const,
  // The inbox reads the same two things in its own view-model shape, so it keeps its own entries.
  inboxVaultStatus: ["inbox", "vault-status"] as const,
  inboxSecrets: ["inbox", "secrets"] as const,
  workspaces: ["workspaces", "list"] as const,
  workspace: (id: string) => ["workspaces", "one", id] as const,
  workspaceDir: (workspaceId: string, rootName: string, path: string) => ["workspaces", "dir", workspaceId, rootName, path] as const,
  workspaceFiles: (workspaceId: string, query: string) => ["workspaces", "find", workspaceId, query] as const,
  /** The prefix of every workspace read, composer and settings alike. */
  workspacesAll: ["workspaces"] as const,
  workspaceDetail: (id: string) => ["workspaces", "detail", id] as const,
  effectiveConfig: (id: string) => ["workspaces", "effective", id] as const,
  preferences: ["appstate", "preferences"] as const,
  unknownTasks: ["tasks", "unknown"] as const,
  teams: ["teams", "list"] as const,
  team: (id: string) => ["teams", "one", id] as const,
  teamDiff: (id: string, task: string) => ["teams", "diff", id, task] as const,
  /** The prefix of every team read. */
  teamsAll: ["teams"] as const,
  workitems: ["workitems", "list"] as const,
  workitem: (id: string) => ["workitems", "one", id] as const,
  /** The prefix of every work item read. */
  workitemsAll: ["workitems"] as const,
  /** The prefix of every memory read. */
  memoryAll: ["memory"] as const,
  /** The prefix of every read of one workspace's memory: entries, searches, history and the unverified count. */
  memoryWorkspace: (workspaceId: string) => ["memory", workspaceId] as const,
  memoryEntries: (workspaceId: string) => ["memory", workspaceId, "entries"] as const,
  memoryUnverified: (workspaceId: string) => ["memory", workspaceId, "unverified"] as const,
  memorySearch: (workspaceId: string, query: string, filter: string) => ["memory", workspaceId, "search", query, filter] as const,
  memoryHistory: (workspaceId: string, entryId: string) => ["memory", workspaceId, "history", entryId] as const,
};
