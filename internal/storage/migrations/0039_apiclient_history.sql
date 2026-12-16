-- FUG-350: sealed exchange history of the API client module (api-client.mdx AC-13).
-- Plain columns hold non-secret metadata so ListHistory works while the vault is
-- locked and retention can prune without opening sealed_body. The un-substituted
-- request, masked headers, masked response body (up to 1 MiB), timings and
-- redirect chain are sealed in sealed_body via vault.SealRecord bound to
-- ("apiclient_history:<len>:<workspace_id>", history_id, key_id).

CREATE TABLE apiclient_history (
    history_id TEXT NOT NULL PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    request_id TEXT NOT NULL DEFAULT '',
    request_name TEXT NOT NULL DEFAULT '',
    protocol TEXT NOT NULL DEFAULT 'http',
    method TEXT NOT NULL DEFAULT '',
    display_url TEXT NOT NULL DEFAULT '',
    env_name TEXT NOT NULL DEFAULT '',
    env_label TEXT NOT NULL DEFAULT '',
    status_code INTEGER NOT NULL DEFAULT 0,
    outcome TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    bytes_sent INTEGER NOT NULL DEFAULT 0,
    bytes_received INTEGER NOT NULL DEFAULT 0,
    key_id TEXT NOT NULL,
    sealed_body BLOB NOT NULL
);

CREATE INDEX apiclient_history_by_workspace ON apiclient_history (workspace_id, started_at DESC, history_id DESC);
