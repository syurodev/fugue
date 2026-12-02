-- FUG-164: the team events feed. team_channel_messages gains the kinds
-- 'retry', 'rate_limit', 'error' and 'tool_call', projected as extra lines beside the
-- existing 'task' attempt-open and 'failed' lines. SQLite cannot alter a CHECK
-- constraint, so the table is rebuilt with its rows, indexes and triggers.
-- Rows written before this migration keep their numbering; only new events
-- project the extra lines.

DROP TRIGGER team_channel_require_contiguous_seq;
DROP TRIGGER team_channel_append_only_update;
DROP TRIGGER team_channel_append_only_delete;
DROP INDEX idx_team_channel_thread;
DROP INDEX idx_team_channel_source;

ALTER TABLE team_channel_messages RENAME TO team_channel_messages_old;

CREATE TABLE team_channel_messages (
    team_id TEXT NOT NULL REFERENCES team_records(team_id) ON DELETE CASCADE,
    channel_seq INTEGER NOT NULL CHECK (channel_seq >= 1),
    kind TEXT NOT NULL CHECK (kind IN (
        'plan', 'decision', 'task', 'question', 'answer',
        'send', 'note', 'result', 'failed', 'stall', 'approval',
        'retry', 'rate_limit', 'error', 'tool_call')),
    thread_root_task_id TEXT NOT NULL DEFAULT '',
    sender_kind TEXT NOT NULL CHECK (sender_kind IN ('agent', 'user', 'fugue', 'watchdog')),
    sender_task_id TEXT NOT NULL DEFAULT '',
    recipient_task_id TEXT NOT NULL DEFAULT '',
    source_seq INTEGER NOT NULL CHECK (source_seq >= 1),
    bytes INTEGER NOT NULL CHECK (bytes >= 0),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (team_id, channel_seq)
);

INSERT INTO team_channel_messages
    SELECT team_id, channel_seq, kind, thread_root_task_id, sender_kind,
           sender_task_id, recipient_task_id, source_seq, bytes, created_at
    FROM team_channel_messages_old;

DROP TABLE team_channel_messages_old;

CREATE INDEX idx_team_channel_thread
    ON team_channel_messages (team_id, thread_root_task_id, channel_seq);

CREATE INDEX idx_team_channel_source
    ON team_channel_messages (team_id, source_seq);

CREATE TRIGGER team_channel_require_contiguous_seq
BEFORE INSERT ON team_channel_messages
BEGIN
    SELECT CASE
        WHEN NEW.channel_seq != COALESCE((
            SELECT MAX(channel_seq) FROM team_channel_messages WHERE team_id = NEW.team_id
        ), 0) + 1
        THEN RAISE(ABORT, 'non-contiguous team_channel_messages sequence')
    END;
END;

CREATE TRIGGER team_channel_append_only_update
BEFORE UPDATE ON team_channel_messages
BEGIN
    SELECT RAISE(ABORT, 'team_channel_messages is append-only');
END;

CREATE TRIGGER team_channel_append_only_delete
BEFORE DELETE ON team_channel_messages
BEGIN
    SELECT RAISE(ABORT, 'team_channel_messages is append-only');
END;
