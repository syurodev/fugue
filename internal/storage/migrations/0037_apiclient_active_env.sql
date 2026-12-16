-- FUG-348: active API client environment per workspace (api-client.mdx §4.3).
-- Kept in app state rather than in workspace files, mirroring DB-07.

CREATE TABLE apiclient_active_environments (
    workspace_id TEXT NOT NULL PRIMARY KEY,
    environment_name TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
