-- FUG-350: sealed exchange history of the API client module (api-client.mdx AC-13).
-- Plain columns hold only retention/sort/table metadata (time, outcome, method,
-- status, duration, sizes) so ListHistory works while the vault is locked and
-- retention can prune without opening sealed blobs. Sensitive metadata
-- (display_url, request_name, request_path, env_name, env_label, request_id,
-- error_code) is sealed in sealed_summary, and the un-substituted request,
-- masked headers, masked response body, timings and redirect chain are sealed
-- in sealed_body via vault.SealRecord.

CREATE TABLE apiclient_history (
    history_id TEXT NOT NULL PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    outcome TEXT NOT NULL,
    method TEXT NOT NULL DEFAULT '',
    status_code INTEGER NOT NULL DEFAULT 0,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    bytes_sent INTEGER NOT NULL DEFAULT 0,
    bytes_received INTEGER NOT NULL DEFAULT 0,
    key_id TEXT NOT NULL,
    sealed_summary BLOB NOT NULL,
    sealed_body BLOB NOT NULL
);

CREATE INDEX apiclient_history_by_workspace ON apiclient_history (workspace_id, started_at DESC, history_id DESC);
