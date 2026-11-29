-- FUG-116: work items owner tables (task-hub.mdx §4 + work_item_boards).
-- Sealed content (title, snapshot payload, step content, note markdown) is
-- encrypted via vault.SealRecord; unsealed metadata remains readable while locked.

CREATE TABLE work_items (
    item_id TEXT NOT NULL PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('jira', 'local')),
    external_key TEXT NOT NULL DEFAULT '',
    external_site TEXT NOT NULL DEFAULT '',
    board_key TEXT NOT NULL DEFAULT '',
    workspace_id TEXT NOT NULL,
    status_category TEXT NOT NULL CHECK (status_category IN ('todo', 'in_progress', 'done')),
    archived_at INTEGER,
    revision INTEGER NOT NULL CHECK (revision >= 1),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    sealed BLOB NOT NULL DEFAULT x''
);

CREATE UNIQUE INDEX idx_work_items_jira_site_key
    ON work_items (external_site, external_key)
    WHERE kind = 'jira';

CREATE UNIQUE INDEX idx_work_items_local_board_key
    ON work_items (workspace_id, board_key)
    WHERE kind = 'local';

CREATE INDEX idx_work_items_workspace_updated
    ON work_items (workspace_id, archived_at, updated_at DESC);

CREATE TABLE work_item_roots (
    item_id TEXT NOT NULL,
    root_name TEXT NOT NULL,
    PRIMARY KEY (item_id, root_name),
    FOREIGN KEY (item_id) REFERENCES work_items (item_id) ON DELETE CASCADE
);

CREATE TABLE work_item_snapshots (
    item_id TEXT NOT NULL PRIMARY KEY,
    source TEXT NOT NULL CHECK (source IN ('oauth', 'transcript')),
    status_name TEXT NOT NULL,
    status_category TEXT NOT NULL CHECK (status_category IN ('todo', 'in_progress', 'done')),
    fetched_at INTEGER NOT NULL,
    sealed BLOB NOT NULL,
    FOREIGN KEY (item_id) REFERENCES work_items (item_id) ON DELETE CASCADE
);

CREATE TABLE work_item_links (
    link_id TEXT NOT NULL PRIMARY KEY,
    item_id TEXT NOT NULL,
    target_kind TEXT NOT NULL CHECK (target_kind IN ('session', 'team', 'branch', 'pr')),
    target_ref TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN (
        'prompt', 'mcp_read', 'branch', 'pr', 'mention', 'manual', 'team_proposal', 'team_task'
    )),
    state TEXT NOT NULL CHECK (state IN ('linked', 'suggested', 'dismissed')),
    first_at INTEGER NOT NULL,
    last_at INTEGER NOT NULL,
    UNIQUE (item_id, target_kind, target_ref),
    FOREIGN KEY (item_id) REFERENCES work_items (item_id) ON DELETE CASCADE
);

CREATE INDEX idx_work_item_links_target
    ON work_item_links (target_kind, target_ref);

CREATE TABLE work_item_steps (
    step_id TEXT NOT NULL PRIMARY KEY,
    item_id TEXT NOT NULL,
    position INTEGER NOT NULL CHECK (position >= 0),
    done INTEGER NOT NULL CHECK (done IN (0, 1)),
    sealed BLOB NOT NULL,
    FOREIGN KEY (item_id) REFERENCES work_items (item_id) ON DELETE CASCADE
);

CREATE INDEX idx_work_item_steps_item_pos
    ON work_item_steps (item_id, position);

CREATE TABLE work_item_notes (
    item_id TEXT NOT NULL PRIMARY KEY,
    revision INTEGER NOT NULL CHECK (revision >= 1),
    sealed BLOB NOT NULL,
    FOREIGN KEY (item_id) REFERENCES work_items (item_id) ON DELETE CASCADE
);

CREATE TABLE work_item_boards (
    workspace_id TEXT NOT NULL PRIMARY KEY,
    key_prefix TEXT NOT NULL,
    next_number INTEGER NOT NULL CHECK (next_number >= 1),
    revision INTEGER NOT NULL CHECK (revision >= 1)
);
