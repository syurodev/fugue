-- FUG-349: approved API client secret variable bindings (api-client.mdx AC-21).
-- Kept in app state so approvals persist across restarts and never live in workspace files.
-- Scoped per workspace root because environments are loaded per root.

CREATE TABLE apiclient_secret_bindings (
    workspace_id TEXT NOT NULL,
    root_name TEXT NOT NULL,
    environment_name TEXT NOT NULL,
    variable_name TEXT NOT NULL,
    secret_ref TEXT NOT NULL,
    secret_scope TEXT NOT NULL,
    approved_at INTEGER NOT NULL,
    PRIMARY KEY (workspace_id, root_name, environment_name, variable_name)
);
