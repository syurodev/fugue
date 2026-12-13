-- FUG-288: database connections (database.mdx §4).
-- Only identity, scope and the SSH configuration reference are unsealed: they are
-- what ListConnections shows while the vault is locked and what the SSH usage
-- query needs. Every other field sits in sealed_body, sealed via
-- vault.SealRecord bound to
-- ("database_connection:<scope_kind>:<scope_id>:<name>", connection_id, key_id).
-- A password is never in this table: the secret refs inside the sealed body
-- point to the secret store.

CREATE TABLE database_connections (
    connection_id TEXT NOT NULL PRIMARY KEY,
    scope_kind TEXT NOT NULL CHECK (scope_kind IN ('global', 'workspace')),
    scope_id TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL,
    ssh_config_id TEXT NOT NULL DEFAULT '',
    key_id TEXT NOT NULL,
    sealed_body BLOB NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (scope_kind, scope_id, name)
);

CREATE INDEX database_connections_ssh_config ON database_connections (ssh_config_id) WHERE ssh_config_id <> '';
