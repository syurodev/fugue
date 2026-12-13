-- FUG-289: query history of the Database module (database.mdx DB-16).
-- The statement, its duration, row count, error code and source are sealed in
-- sealed_body via vault.SealRecord bound to
-- ("database_history:<connection_id>", history_id, key_id). Only the owner and the
-- start time, which retention needs, are plain. A deleted connection takes its
-- history with it.

CREATE TABLE database_history (
    history_id TEXT NOT NULL PRIMARY KEY,
    connection_id TEXT NOT NULL REFERENCES database_connections (connection_id) ON DELETE CASCADE,
    started_at INTEGER NOT NULL,
    key_id TEXT NOT NULL,
    sealed_body BLOB NOT NULL
);

CREATE INDEX database_history_by_connection ON database_history (connection_id, started_at DESC, history_id DESC);
