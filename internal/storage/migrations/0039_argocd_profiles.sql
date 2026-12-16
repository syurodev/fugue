-- FUG-366: ArgoCD profiles (argocd.mdx §5.1) and the secret owner 'argocd'.
-- Only identity and scope are unsealed: they are what ListProfiles shows while the
-- vault is locked. Every other field sits in sealed_body, sealed via
-- vault.SealRecord bound to
-- ("argocd_profile:<scope_kind>:<scope_id>:<name>", profile_id, key_id). A password
-- or API token is never in this table: secret_ref inside the sealed body points to
-- the secret store.

CREATE TABLE argocd_profiles (
    profile_id TEXT NOT NULL PRIMARY KEY,
    scope_kind TEXT NOT NULL CHECK (scope_kind IN ('global', 'workspace')),
    scope_id TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL,
    env_label TEXT NOT NULL,
    profile_group TEXT NOT NULL DEFAULT '',
    key_id TEXT NOT NULL,
    sealed_body BLOB NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (scope_kind, scope_id, name)
);

-- The owner CHECK of secret_records names every owner, and SQLite cannot alter a
-- CHECK in place, so the table is rebuilt with 'argocd' added. Nothing references
-- secret_records by foreign key. The old table is renamed aside, copied and
-- dropped; the new one keeps the name and the columns.
ALTER TABLE secret_records RENAME TO secret_records_previous;

CREATE TABLE secret_records (
    secret_id TEXT NOT NULL PRIMARY KEY,
    scope_kind TEXT NOT NULL CHECK (scope_kind IN ('global', 'workspace')),
    scope_id TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    key_id TEXT NOT NULL,
    sealed_value BLOB NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    owner TEXT NOT NULL DEFAULT '' CHECK (owner IN ('', 'sshconn', 'database', 'argocd')),
    UNIQUE (scope_kind, scope_id, name)
);

INSERT INTO secret_records (secret_id, scope_kind, scope_id, name, description, key_id, sealed_value, created_at, updated_at, owner)
SELECT secret_id, scope_kind, scope_id, name, description, key_id, sealed_value, created_at, updated_at, owner FROM secret_records_previous;

DROP TABLE secret_records_previous;
