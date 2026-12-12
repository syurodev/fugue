-- FUG-285: reusable SSH configurations (ssh.mdx §3).
-- Only identity, scope and the jump reference are unsealed: they are what List
-- shows while the vault is locked and what the one-level ProxyJump rule needs
-- to query. Every other field sits in sealed_body, sealed via vault.SealRecord
-- bound to ("ssh_config:<scope_kind>:<scope_id>:<name>", config_id, key_id).
-- A passphrase or password is never in this table: secret_ref inside the sealed
-- body points to the secret store.

CREATE TABLE ssh_configs (
    config_id TEXT NOT NULL PRIMARY KEY,
    scope_kind TEXT NOT NULL CHECK (scope_kind IN ('global', 'workspace')),
    scope_id TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL,
    proxy_jump_id TEXT NOT NULL DEFAULT '',
    key_id TEXT NOT NULL,
    sealed_body BLOB NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (scope_kind, scope_id, name)
);

CREATE INDEX ssh_configs_proxy_jump ON ssh_configs (proxy_jump_id) WHERE proxy_jump_id <> '';
